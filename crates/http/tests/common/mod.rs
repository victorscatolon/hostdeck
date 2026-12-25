//! Servers of the tests, in this process.
#![allow(dead_code)]
pub mod certs;
pub mod h2;
pub mod proxy;
use hostdeck_core::ssh::{BoxStream, RemoteProcess, SshChannels};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_http::{Engine, HostDialer, Options, Outcome, Proxy, Quiet, Request, Route};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Default)]
pub struct Req {
    /// Number of the connection, from 0.
    pub conn: usize,
    pub line: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}
impl Req {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    pub fn method(&self) -> &str {
        self.line.split(' ').next().unwrap()
    }
    pub fn path(&self) -> &str {
        self.line.split(' ').nth(1).unwrap()
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub enum Reply {
    Send(Vec<u8>),
    /// Then closes the connection.
    Last(Vec<u8>),
    /// Then keeps it open without a word.
    Hang(Vec<u8>),
}

pub fn answer(status: &str, headers: &[(&str, &str)], body: impl AsRef<[u8]>) -> Reply {
    let body = body.as_ref();
    let mut out = format!("HTTP/1.1 {status}\r\n");
    for (name, value) in headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    let mut out = out.into_bytes();
    out.extend(body);
    Reply::Send(out)
}
pub fn ok(body: &str) -> Reply {
    answer("200 OK", &[("Content-Type", "text/plain")], body)
}

#[derive(Clone)]
pub struct Server {
    pub port: u16,
    pub tls: bool,
    pub log: Arc<Mutex<Vec<Req>>>,
}
impl Server {
    pub fn url(&self, path: &str) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        format!("{scheme}://127.0.0.1:{}{path}", self.port)
    }
    pub fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
    pub fn requests(&self) -> Vec<Req> {
        self.log.lock().unwrap().clone()
    }
    pub fn last(&self) -> Req {
        self.requests().pop().expect("no request arrived")
    }
}

pub async fn serve(handler: impl Fn(&Req) -> Reply + Send + Sync + 'static) -> Server {
    serve_with(None, handler).await
}

pub async fn serve_with(
    tls: Option<ServerConfig>,
    handler: impl Fn(&Req) -> Reply + Send + Sync + 'static,
) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = Server {
        port: listener.local_addr().unwrap().port(),
        tls: tls.is_some(),
        log: Arc::default(),
    };
    let log = server.log.clone();
    let tls = tls.map(|c| TlsAcceptor::from(Arc::new(c)));
    let handler = Arc::new(handler);
    let count = AtomicUsize::new(0);
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let conn = count.fetch_add(1, Ordering::Relaxed);
            let (log, handler, tls) = (log.clone(), handler.clone(), tls.clone());
            tokio::spawn(async move {
                let stream: BoxStream = match tls {
                    Some(tls) => match tls.accept(stream).await {
                        Ok(stream) => Box::new(stream),
                        Err(_) => return,
                    },
                    None => Box::new(stream),
                };
                let _ = talk(stream, conn, &*handler, &log).await;
            });
        }
    });
    server
}

/// Reads up to the end of a head, and what came after it.
pub async fn read_head(stream: &mut BoxStream, buffer: &mut Vec<u8>) -> std::io::Result<String> {
    loop {
        if let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buffer[..end]).into_owned();
            buffer.drain(..end + 4);
            return Ok(head);
        }
        if stream.read_buf(buffer).await? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
    }
}

async fn talk(
    mut stream: BoxStream,
    conn: usize,
    handler: &(dyn Fn(&Req) -> Reply + Send + Sync),
    log: &Mutex<Vec<Req>>,
) -> std::io::Result<()> {
    let mut buffer = Vec::new();
    loop {
        let head = read_head(&mut stream, &mut buffer).await?;
        let mut lines = head.split("\r\n");
        let mut req = Req {
            conn,
            line: lines.next().unwrap().to_owned(),
            ..Req::default()
        };
        req.headers = lines
            .map(|l| {
                let (name, value) = l.split_once(": ").unwrap_or((l, ""));
                (name.to_owned(), value.to_owned())
            })
            .collect();
        if req.header("expect").is_some() {
            stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
        }
        if req.header("transfer-encoding").is_some() {
            loop {
                let end = loop {
                    if let Some(end) = buffer.windows(2).position(|w| w == b"\r\n") {
                        break end;
                    }
                    if stream.read_buf(&mut buffer).await? == 0 {
                        return Ok(());
                    }
                };
                let size = std::str::from_utf8(&buffer[..end]).unwrap();
                let size = usize::from_str_radix(size, 16).unwrap();
                while buffer.len() < end + 2 + size + 2 {
                    if stream.read_buf(&mut buffer).await? == 0 {
                        return Ok(());
                    }
                }
                req.body.extend(&buffer[end + 2..end + 2 + size]);
                buffer.drain(..end + 2 + size + 2);
                if size == 0 {
                    break;
                }
            }
        } else if let Some(size) = req.header("content-length") {
            let size: usize = size.parse().unwrap();
            while buffer.len() < size {
                if stream.read_buf(&mut buffer).await? == 0 {
                    return Ok(());
                }
            }
            req.body = buffer.drain(..size).collect();
        }
        let reply = handler(&req);
        log.lock().unwrap().push(req);
        match reply {
            Reply::Send(data) => {
                stream.write_all(&data).await?;
                stream.flush().await?;
            }
            Reply::Last(data) => {
                stream.write_all(&data).await?;
                return stream.shutdown().await;
            }
            Reply::Hang(data) => {
                stream.write_all(&data).await?;
                stream.flush().await?;
                std::future::pending::<()>().await;
            }
        }
    }
}

pub fn get(url: impl Into<String>) -> Request {
    request("GET", url)
}
pub fn request(method: &str, url: impl Into<String>) -> Request {
    Request {
        method: method.into(),
        url: url.into(),
        options: Options {
            proxy: Proxy::None,
            ..Options::default()
        },
        ..Request::default()
    }
}
pub fn header(name: &str, value: &str) -> (String, String) {
    (name.to_owned(), value.to_owned())
}
pub fn auth(kind: hostdeck_core::api::ApiAuthKind, params: &[(&str, &str)]) -> hostdeck_http::Auth {
    hostdeck_http::Auth {
        kind,
        params: params
            .iter()
            .map(|(k, v)| ((*k).to_owned(), Secret::new(*v)))
            .collect(),
    }
}

pub async fn send(engine: &Engine, request: Request) -> Outcome {
    engine
        .send(request, &Quiet, &CancellationToken::new())
        .await
}
/// With everything well.
pub async fn send_ok(engine: &Engine, request: Request) -> Outcome {
    let outcome = send(engine, request).await;
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    outcome
}
pub fn text(outcome: &Outcome) -> String {
    String::from_utf8_lossy(&outcome.body).into_owned()
}

/// "SSH host" that connects from this computer, and knows a name that only exists there.
#[derive(Default)]
pub struct FakeHost {
    pub opened: Mutex<Vec<String>>,
}
#[async_trait::async_trait]
impl SshChannels for FakeHost {
    async fn open_subsystem(&self, _: &str) -> Result<BoxStream> {
        Err(Error::internal("not used"))
    }
    async fn open_tcp(&self, address: &str, port: u16) -> Result<BoxStream> {
        self.opened
            .lock()
            .unwrap()
            .push(format!("{address}:{port}"));
        let address = if address == "inside.test" {
            "127.0.0.1"
        } else {
            address
        };
        let stream = TcpStream::connect((address, port))
            .await
            .map_err(|_| Error::new(ErrorCode::Network, "refused by the host"))?;
        Ok(Box::new(stream))
    }
    async fn exec(&self, _: &str) -> Result<RemoteProcess> {
        Err(Error::internal("not used"))
    }
}
pub struct FakeDialer(pub Arc<FakeHost>);
#[async_trait::async_trait]
impl HostDialer for FakeDialer {
    async fn channels(&self, _: &CancellationToken) -> Result<Arc<dyn SshChannels>> {
        Ok(self.0.clone())
    }
}
pub fn through(host: &Arc<FakeHost>) -> Route {
    Route::Host {
        id: "h1".into(),
        dialer: Arc::new(FakeDialer(host.clone())),
    }
}
