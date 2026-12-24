use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub(crate) const OK: u8 = 0;
pub(crate) const FAILURE: u8 = 1;
pub(crate) const NOT_ALLOWED: u8 = 2;
pub(crate) const HOST_UNREACHABLE: u8 = 4;
const BAD_COMMAND: u8 = 7;
const BAD_ADDRESS: u8 = 8;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Reads the SOCKS5 greeting and request (RFC 1928). Only CONNECT without authentication. The
/// domain is not resolved here: it goes to the SSH server, so as not to leak DNS and to reach
/// internal names.
pub(crate) async fn accept<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
) -> io::Result<(String, u16)> {
    let [version, count] = read(s).await?;
    if version != 5 {
        return Err(invalid("not SOCKS5"));
    }
    let mut methods = vec![0; count.into()];
    s.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        s.write_all(&[5, 0xff]).await?;
        return Err(invalid("the client requires SOCKS authentication"));
    }
    s.write_all(&[5, 0]).await?;
    let [version, command, _, kind] = read(s).await?;
    if version != 5 {
        return Err(invalid("not SOCKS5"));
    }
    let host = match kind {
        1 => Ipv4Addr::from(read::<4, _>(s).await?).to_string(),
        4 => Ipv6Addr::from(read::<16, _>(s).await?).to_string(),
        3 => {
            let [len] = read(s).await?;
            let mut name = vec![0; len.into()];
            s.read_exact(&mut name).await?;
            match String::from_utf8(name) {
                Ok(name) if !name.is_empty() && !name.contains('\0') => name,
                _ => {
                    reply(s, FAILURE).await?;
                    return Err(invalid("invalid domain name"));
                }
            }
        }
        _ => {
            reply(s, BAD_ADDRESS).await?;
            return Err(invalid("unsupported SOCKS address type"));
        }
    };
    let port = u16::from_be_bytes(read(s).await?);
    if command != 1 {
        reply(s, BAD_COMMAND).await?;
        return Err(invalid("unsupported SOCKS command"));
    }
    Ok((host, port))
}

pub(crate) async fn reply<S: AsyncWrite + Unpin>(s: &mut S, code: u8) -> io::Result<()> {
    s.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    s.flush().await
}

async fn read<const N: usize, S: AsyncRead + Unpin>(s: &mut S) -> io::Result<[u8; N]> {
    let mut buf = [0; N];
    s.read_exact(&mut buf).await?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn run(input: &[u8]) -> (io::Result<(String, u16)>, Vec<u8>) {
        let (mut client, mut server) = tokio::io::duplex(1024);
        client.write_all(input).await.unwrap();
        client.shutdown().await.unwrap();
        let result = accept(&mut server).await;
        drop(server);
        let mut out = Vec::new();
        client.read_to_end(&mut out).await.unwrap();
        (result, out)
    }

    #[tokio::test]
    async fn connect_with_each_address_type() {
        let (r, out) = run(&[5, 1, 0, 5, 1, 0, 1, 10, 0, 0, 7, 0x0c, 0xea]).await;
        assert_eq!(r.unwrap(), ("10.0.0.7".into(), 3306));
        assert_eq!(out, [5, 0]);

        let mut v6 = vec![5, 2, 2, 0, 5, 1, 0, 4];
        v6.extend("::1".parse::<Ipv6Addr>().unwrap().octets());
        v6.extend([0, 80]);
        assert_eq!(run(&v6).await.0.unwrap(), ("::1".into(), 80));

        let mut name = vec![5, 1, 0, 5, 1, 0, 3, 9];
        name.extend(b"ssh-inner");
        name.extend([0, 22]);
        assert_eq!(run(&name).await.0.unwrap(), ("ssh-inner".into(), 22));
    }

    #[tokio::test]
    async fn refusals() {
        assert!(run(&[4, 1, 0, 80]).await.0.is_err());
        let (r, out) = run(&[5, 1, 2]).await;
        assert!(r.is_err());
        assert_eq!(out, [5, 0xff]);
        // BIND.
        let (r, out) = run(&[5, 1, 0, 5, 2, 0, 1, 1, 2, 3, 4, 0, 80]).await;
        assert!(r.is_err());
        assert_eq!(out[..4], [5, 0, 5, BAD_COMMAND]);
        let (r, out) = run(&[5, 1, 0, 5, 1, 0, 9]).await;
        assert!(r.is_err());
        assert_eq!(out[3], BAD_ADDRESS);
        // Interrupted halfway.
        assert!(run(&[5, 1, 0, 5, 1, 0, 3, 20, b'a']).await.0.is_err());
    }
}
