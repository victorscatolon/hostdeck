//! A control connection and the data channels it opens.
use super::parse;
use super::tls::Tls;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use std::collections::HashSet;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout};
use zeroize::Zeroizing;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(60);
/// Limits against a hostile server or one that does not speak FTP.
const MAX_LINE: usize = 64 * 1024;
const MAX_REPLY: usize = 1024 * 1024;

pub type Stream = hostdeck_core::ssh::BoxStream;

#[derive(Debug)]
pub struct Reply {
    pub code: u16,
    /// Lines without the code, separated by `\n`.
    pub text: String,
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.code)
    }
    pub fn error(&self, path: &str) -> Error {
        let text = self.text.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
        let code = match self.code {
            421 | 425 | 426 | 522 => ErrorCode::Network,
            530 | 532 => ErrorCode::AuthFailed,
            500..=504 => ErrorCode::Unsupported,
            450 | 550 | 553 if has(&["denied", "not permitted", "not allowed"]) => {
                ErrorCode::PermissionDenied
            }
            450 | 550 | 553 if has(&["no such", "not found", "doesn't exist", "cannot find"]) => {
                ErrorCode::NotFound
            }
            450 | 550 | 553 if has(&["exists"]) => ErrorCode::AlreadyExists,
            553 => ErrorCode::PermissionDenied,
            // Many servers only say "failed"; the caller finds out why.
            _ => ErrorCode::Io,
        };
        let line = self.text.lines().last().unwrap_or_default().trim();
        Error::new(code, format!("{} {line}: {path}", self.code))
    }
}

/// What the server announces in `FEAT`.
#[derive(Debug, Clone, Default)]
pub struct Features(HashSet<String>);

impl Features {
    fn parse(text: &str) -> Self {
        let words = text.lines().map(|l| {
            let l = l.trim().to_ascii_uppercase();
            match l.starts_with("REST") {
                true => l,
                false => l.split(' ').next().unwrap_or_default().to_owned(),
            }
        });
        Self(words.collect())
    }
    pub fn has(&self, name: &str) -> bool {
        self.0.contains(name)
    }
}

pub struct Conn {
    stream: Stream,
    peer: SocketAddr,
    buffer: Vec<u8>,
    at: usize,
    tls: Option<Tls>,
    pub features: Features,
    pub home: String,
    /// A reply is pending: if the caller gives up now, the connection loses sync.
    pending: bool,
    pub used: Instant,
}

fn network(what: &str) -> impl Fn(std::io::Error) -> Error + '_ {
    move |e| Error::new(ErrorCode::Network, format!("{what}: {e}"))
}

pub fn timed_out() -> Error {
    Error::new(ErrorCode::Timeout, "server did not answer in time")
}

async fn dial(what: &str, address: impl tokio::net::ToSocketAddrs) -> Result<TcpStream> {
    let tcp = timeout(CONNECT_TIMEOUT, TcpStream::connect(address))
        .await
        .map_err(|_| Error::new(ErrorCode::Timeout, format!("{what} timed out")))?
        .map_err(network(what))?;
    let _ = tcp.set_nodelay(true);
    Ok(tcp)
}

impl Conn {
    /// Connects and, in implicit mode, already encrypts. No credentials yet.
    pub async fn open(address: &str, port: u16, tls: Option<Tls>, implicit: bool) -> Result<Self> {
        let tcp = dial("connection", (address, port)).await?;
        let peer = tcp.peer_addr().map_err(network("connection failed"))?;
        let mut conn = Self {
            stream: Box::new(tcp),
            peer,
            buffer: Vec::new(),
            at: 0,
            tls,
            features: Features::default(),
            home: "/".into(),
            pending: true,
            used: Instant::now(),
        };
        if implicit {
            conn.secure().await?;
        }
        let hello = conn.reply().await?;
        if hello.code != 220 {
            return Err(refused(&hello));
        }
        if !implicit && conn.tls.is_some() {
            let reply = conn.command("AUTH", Some(b"TLS")).await?;
            // Never continues unencrypted: whoever chose FTPS must not have the password exposed.
            if reply.code != 234 {
                return Err(Error::new(
                    ErrorCode::Unsupported,
                    format!("the server does not offer TLS ({})", reply.code),
                ));
            }
            // Bytes sent before encryption could have been injected along the way.
            if conn.at < conn.buffer.len() {
                return Err(Error::new(ErrorCode::Network, "unexpected data before TLS"));
            }
            conn.secure().await?;
        }
        Ok(conn)
    }

    async fn secure(&mut self) -> Result<()> {
        if let Some(tls) = &self.tls {
            let plain = std::mem::replace(&mut self.stream, Box::new(tokio::io::empty()));
            self.stream = timeout(CONNECT_TIMEOUT, tls.wrap(plain))
                .await
                .map_err(|_| timed_out())??;
        }
        Ok(())
    }

    pub async fn login(&mut self, user: &str, password: &Secret) -> Result<()> {
        let mut reply = self.command("USER", Some(user.as_bytes())).await?;
        if reply.code == 331 {
            reply = self
                .command("PASS", Some(password.expose().as_bytes()))
                .await?;
        }
        if !matches!(reply.code, 230 | 202) {
            return Err(refused(&reply));
        }
        if self.tls.is_some() {
            self.expect("PBSZ", "0").await?;
            self.expect("PROT", "P").await?;
        }
        let features = self.command("FEAT", None).await?;
        if features.ok() {
            self.features = Features::parse(&features.text);
        }
        if self.features.has("UTF8") {
            self.command("OPTS", Some(b"UTF8 ON")).await?;
        }
        self.expect("TYPE", "I").await?;
        let home = self.command("PWD", None).await?;
        if let Some(home) = parse::quoted(&home.text).filter(|h| home.ok() && h.starts_with('/')) {
            self.home = home;
        }
        Ok(())
    }

    async fn expect(&mut self, verb: &str, arg: &str) -> Result<()> {
        let reply = self.command(verb, Some(arg.as_bytes())).await?;
        if reply.ok() {
            return Ok(());
        }
        Err(Error::new(
            ErrorCode::Unsupported,
            format!("the server refused {verb} {arg} ({})", reply.code),
        ))
    }

    /// No pending reply and therefore ready for another use.
    pub fn is_clean(&self) -> bool {
        !self.pending
    }

    pub async fn command(&mut self, verb: &str, arg: Option<&[u8]>) -> Result<Reply> {
        self.send(verb, arg).await?;
        self.reply().await
    }

    async fn send(&mut self, verb: &str, arg: Option<&[u8]>) -> Result<()> {
        let arg = arg.unwrap_or_default();
        // A line break in the name would become another command.
        if arg.iter().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
            return Err(Error::invalid("name not allowed in FTP: line break or NUL"));
        }
        let mut line = Zeroizing::new(Vec::with_capacity(verb.len() + arg.len() + 3));
        line.extend_from_slice(verb.as_bytes());
        if !arg.is_empty() {
            line.push(b' ');
            line.extend_from_slice(arg);
        }
        line.extend_from_slice(b"\r\n");
        self.pending = true;
        let write = async {
            self.stream.write_all(&line).await?;
            self.stream.flush().await
        };
        timeout(REPLY_TIMEOUT, write)
            .await
            .map_err(|_| timed_out())?
            .map_err(network("connection lost"))
    }

    pub async fn reply(&mut self) -> Result<Reply> {
        let reply = timeout(REPLY_TIMEOUT, self.read_reply())
            .await
            .map_err(|_| timed_out())??;
        // 1xx announces another reply; 421 is the server's farewell.
        self.pending = reply.code < 200 || reply.code == 421;
        self.used = Instant::now();
        Ok(reply)
    }

    async fn read_reply(&mut self) -> Result<Reply> {
        let bad = || Error::new(ErrorCode::Network, "the server is not speaking FTP");
        let first = self.line().await?;
        let digits = first.get(..3).ok_or_else(bad)?;
        let code: u16 = digits.parse().map_err(|_| bad())?;
        let mut text = first.get(4..).unwrap_or_default().to_owned();
        if first.as_bytes().get(3) == Some(&b'-') {
            let end = format!("{digits} ");
            loop {
                let line = self.line().await?;
                text.push('\n');
                if let Some(last) = line.strip_prefix(&end) {
                    text.push_str(last);
                    break;
                }
                text.push_str(&line);
                if text.len() > MAX_REPLY {
                    return Err(bad());
                }
            }
        }
        Ok(Reply { code, text })
    }

    async fn line(&mut self) -> Result<String> {
        loop {
            let rest = &self.buffer[self.at..];
            if let Some(end) = rest.iter().position(|b| *b == b'\n') {
                let line = crate::names::decode(rest[..end].trim_ascii_end());
                self.at += end + 1;
                return Ok(line);
            }
            if rest.len() > MAX_LINE {
                return Err(Error::new(ErrorCode::Network, "FTP reply line too long"));
            }
            self.buffer.drain(..self.at);
            self.at = 0;
            let read = self.stream.read_buf(&mut self.buffer).await;
            if read.map_err(network("connection lost"))? == 0 {
                return Err(Error::new(
                    ErrorCode::Network,
                    "connection closed by server",
                ));
            }
        }
    }

    /// Opens the data channel and sends the command that uses it. After everything is read or
    /// written, `reply` brings the final result.
    pub async fn data(
        &mut self,
        verb: &str,
        arg: Option<&[u8]>,
        offset: u64,
        path: &str,
    ) -> Result<Stream> {
        let port = self.passive().await?;
        if offset > 0 {
            let at = offset.to_string();
            let reply = self.command("REST", Some(at.as_bytes())).await?;
            if reply.code != 350 {
                return Err(reply.error(path));
            }
        }
        // Only the server of the control connection, never the address it suggests.
        let tcp = dial("data connection", SocketAddr::new(self.peer.ip(), port)).await?;
        let reply = self.command(verb, arg).await?;
        if !(100..200).contains(&reply.code) {
            return Err(reply.error(path));
        }
        match &self.tls {
            None => Ok(Box::new(tcp)),
            Some(tls) => timeout(CONNECT_TIMEOUT, tls.wrap(Box::new(tcp)))
                .await
                .map_err(|_| timed_out())?,
        }
    }

    async fn passive(&mut self) -> Result<u16> {
        let extended = self.command("EPSV", None).await?;
        let port = if extended.code == 229 {
            parse::epsv_port(&extended.text)
        } else {
            let classic = self.command("PASV", None).await?;
            if classic.code != 227 {
                return Err(classic.error("PASV"));
            }
            parse::pasv_port(&classic.text)
        };
        port.ok_or_else(|| Error::new(ErrorCode::Network, "invalid passive mode reply"))
    }

    pub fn peer_certificate(&self) -> Option<super::tls::PeerCertificate> {
        self.tls.as_ref().and_then(Tls::peer)
    }
}

/// Refusal before or during login. Too many connections is not a wrong password.
fn refused(reply: &Reply) -> Error {
    let text = reply.text.to_ascii_lowercase();
    let full = ["too many", "maximum", "limit"]
        .iter()
        .any(|w| text.contains(w));
    let last = reply.text.lines().last().unwrap_or_default().trim();
    let error = |code| Error::new(code, format!("{} {last}", reply.code));
    match reply.code {
        421 => error(ErrorCode::Network).with_detail(BUSY),
        _ if full => error(ErrorCode::Network).with_detail(BUSY),
        530 | 430 | 332 | 532 => error(ErrorCode::AuthFailed),
        _ => error(ErrorCode::Network),
    }
}

/// Marks, in `detail`, a refusal due to too many connections.
pub const BUSY: &str = "tooManyConnections";
