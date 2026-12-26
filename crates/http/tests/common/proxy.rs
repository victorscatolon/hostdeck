#![allow(dead_code)]
use super::read_head;
use portopus_core::ssh::BoxStream;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;

/// Accepts CONNECT, a whole request in absolute form, and SOCKS5, with "u" and "pw".
pub async fn proxy(tls: Option<ServerConfig>) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = log.clone();
    let tls = tls.map(|c| TlsAcceptor::from(Arc::new(c)));
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (seen, tls) = (seen.clone(), tls.clone());
            tokio::spawn(async move {
                let mut stream: BoxStream = match tls {
                    Some(tls) => match tls.accept(stream).await {
                        Ok(s) => Box::new(s),
                        Err(_) => return Ok(()),
                    },
                    None => Box::new(stream),
                };
                let first = stream.read_u8().await?;
                let target = if first == 5 {
                    let mut methods = vec![0; stream.read_u8().await? as usize];
                    stream.read_exact(&mut methods).await?;
                    if !methods.contains(&2) {
                        return stream.write_all(&[5, 255]).await;
                    }
                    stream.write_all(&[5, 2]).await?;
                    let mut login = [0; 6];
                    stream.read_exact(&mut login).await?;
                    let good = login == *b"\x01\x01u\x02pw";
                    stream.write_all(&[1, u8::from(!good)]).await?;
                    let mut head = [0; 5];
                    stream.read_exact(&mut head).await?;
                    assert_eq!(head[..4], [5, 1, 0, 3], "the name goes to the proxy");
                    let mut name = vec![0; head[4] as usize];
                    stream.read_exact(&mut name).await?;
                    let port = stream.read_u16().await?;
                    stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
                    format!("{}:{port}", String::from_utf8(name).unwrap())
                } else {
                    let mut buffer = vec![first];
                    let head = read_head(&mut stream, &mut buffer).await?;
                    seen.lock().unwrap().push(head.clone());
                    if !head.contains("Proxy-Authorization: Basic dTpwdw==") {
                        return stream
                            .write_all(b"HTTP/1.1 407 No\r\nContent-Length: 0\r\n\r\n")
                            .await;
                    }
                    let Some(rest) = head.strip_prefix("CONNECT ") else {
                        return stream
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nproxied")
                            .await;
                    };
                    stream.write_all(b"HTTP/1.1 200 Yes\r\n\r\n").await?;
                    rest.split(' ').next().unwrap().to_owned()
                };
                seen.lock().unwrap().push(target.clone());
                let mut far =
                    TcpStream::connect(target.replace("inside.test", "127.0.0.1")).await?;
                tokio::io::copy_bidirectional(&mut stream, &mut far)
                    .await
                    .map(|_| ())
            });
        }
    });
    (port, log)
}
