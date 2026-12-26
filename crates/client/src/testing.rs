//! HTTP server with recorded answers and SSH channels without SSH.
#![allow(clippy::unwrap_used)]
use async_trait::async_trait;
use hostdeck_core::ssh::{BoxStream, RemoteProcess, SshChannels};
use hostdeck_core::{Error, Result};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    /// Path and query, as sent.
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// What an answer has besides status and body.
type Extra = Vec<(String, String)>;
type Route = (String, u16, Extra, String);
/// Route, status, headers and body.
pub type Recorded<'a> = (&'a str, u16, &'a [(&'a str, &'a str)], &'a str);

/// Answers the first route whose "METHOD /path" is a prefix of the request, or whose
/// "METHOD /path | text" also has the text in the body. Each answer closes the connection.
pub struct Server {
    port: u16,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    pub async fn start<const N: usize>(routes: [(&str, u16, &str); N]) -> Self {
        Self::with_headers(routes.map(|(m, s, b)| (m, s, &[][..], b))).await
    }

    /// The headers replace the ones a status has by default.
    pub async fn with_headers<const N: usize>(routes: [Recorded<'_>; N]) -> Self {
        let owned = |h: &[(&str, &str)]| {
            h.iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        let routes: Arc<Vec<Route>> = Arc::new(
            routes
                .iter()
                .map(|(m, s, h, b)| ((*m).to_owned(), *s, owned(h), (*b).to_owned()))
                .collect(),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, routes.clone(), seen.clone()));
            }
        });
        Self { port, requests }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

async fn serve(mut stream: TcpStream, routes: Arc<Vec<Route>>, seen: Arc<Mutex<Vec<Request>>>) {
    let mut data = Vec::new();
    let mut buffer = [0; 8192];
    let head = loop {
        let n = stream.read(&mut buffer).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        data.extend_from_slice(&buffer[..n]);
        if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
    };
    let text = String::from_utf8_lossy(&data[..head]).into_owned();
    let mut lines = text.lines();
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (
        first.next().unwrap_or_default().to_owned(),
        first.next().unwrap_or_default().to_owned(),
    );
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.to_owned(), v.trim().to_owned()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    while data.len() < head + 4 + length {
        let n = stream.read(&mut buffer).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..n]);
    }
    let body = String::from_utf8_lossy(&data[head + 4..]).into_owned();
    let line = format!("{method} {target}");
    let (status, given, answer) = routes
        .iter()
        .find(|(route, _, _, _)| match route.split_once(" | ") {
            Some((start, text)) => line.starts_with(start) && body.contains(text),
            None => line.starts_with(route.as_str()),
        })
        .map_or((404, &[][..], "{}"), |(_, s, h, b)| {
            (*s, h.as_slice(), b.as_str())
        });
    seen.lock().unwrap().push(Request {
        method,
        target,
        headers,
        body,
    });
    let extra: String = match status {
        _ if !given.is_empty() => given.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect(),
        429 => "retry-after: 7\r\n".into(),
        302 => "location: https://elsewhere.example/\r\n".into(),
        _ => String::new(),
    };
    let response = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{extra}connection: close\r\n\r\n{answer}",
        answer.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// TCP goes straight to the address; commands answer what was recorded, by exact text or prefix.
#[derive(Default)]
pub struct DirectChannels {
    opened: Mutex<Vec<String>>,
    commands: Vec<(String, u32, String)>,
    ran: Mutex<Vec<String>>,
}

impl DirectChannels {
    /// (start of the command, exit code, stdout; with a code other than 0, stderr).
    pub fn with_commands<const N: usize>(commands: [(&str, u32, &str); N]) -> Self {
        Self {
            commands: commands
                .iter()
                .map(|(c, code, out)| ((*c).to_owned(), *code, (*out).to_owned()))
                .collect(),
            ..Self::default()
        }
    }
    pub fn opened(&self) -> Vec<String> {
        self.opened.lock().unwrap().clone()
    }
    pub fn ran(&self) -> Vec<String> {
        self.ran.lock().unwrap().clone()
    }
}

#[async_trait]
impl SshChannels for DirectChannels {
    async fn open_subsystem(&self, _name: &str) -> Result<BoxStream> {
        Err(Error::internal("no subsystem in this test"))
    }
    async fn open_tcp(&self, address: &str, port: u16) -> Result<BoxStream> {
        self.opened
            .lock()
            .unwrap()
            .push(format!("{address}:{port}"));
        Ok(Box::new(TcpStream::connect((address, port)).await?))
    }
    async fn exec(&self, command: &str) -> Result<RemoteProcess> {
        self.ran.lock().unwrap().push(command.to_owned());
        let (code, text) = self
            .commands
            .iter()
            .find(|(start, _, _)| command.starts_with(start.as_str()))
            .map_or((127, "command not found".to_owned()), |(_, code, out)| {
                (*code, out.clone())
            });
        let (tx, exit) = tokio::sync::oneshot::channel();
        let _ = tx.send(Some(code));
        let (out, err) = if code == 0 {
            (text, String::new())
        } else {
            (String::new(), text)
        };
        Ok(RemoteProcess {
            stdin: Box::new(tokio::io::sink()),
            stdout: Box::new(std::io::Cursor::new(out.into_bytes())),
            stderr: Box::new(std::io::Cursor::new(err.into_bytes())),
            exit,
        })
    }
}
