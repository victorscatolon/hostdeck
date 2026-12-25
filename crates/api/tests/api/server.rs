//! Server for the tests: one answer per connection.
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone, Default)]
pub struct Got {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Got {
    pub fn header(&self, name: &str) -> Option<&str> {
        let found = self
            .headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name));
        found.map(|(_, v)| v.as_str())
    }
}

pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn json(body: &str) -> Self {
        Self::of("application/json", body)
    }
    pub fn of(kind: &str, body: &str) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".into(), kind.into())],
            body: body.into(),
        }
    }
    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
    pub fn status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }
}

#[derive(Clone)]
pub struct Server {
    pub url: String,
    got: Arc<Mutex<Vec<Got>>>,
}

async fn read(stream: &mut TcpStream) -> Option<Got> {
    let mut data = Vec::new();
    let mut chunk = [0; 4096];
    let head = loop {
        if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = stream.read(&mut chunk).await.ok().filter(|n| *n > 0)?;
        data.extend_from_slice(&chunk[..n]);
    };
    let text = String::from_utf8_lossy(&data[..head]).into_owned();
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let mut got = Got {
        method: first.next()?.into(),
        path: first.next()?.into(),
        ..Got::default()
    };
    for line in lines {
        let (name, value) = line.split_once(':')?;
        got.headers.push((name.into(), value.trim().into()));
    }
    let length: usize = got
        .header("content-length")
        .and_then(|l| l.parse().ok())
        .unwrap_or(0);
    let mut body = data[head + 4..].to_vec();
    let chunked = got.header("transfer-encoding").is_some();
    while body.len() < length || (chunked && !body.ends_with(b"0\r\n\r\n")) {
        let n = stream.read(&mut chunk).await.ok().filter(|n| *n > 0)?;
        body.extend_from_slice(&chunk[..n]);
    }
    got.body = String::from_utf8_lossy(&body).into_owned();
    Some(got)
}

impl Server {
    pub async fn start(answer: impl Fn(&Got) -> Answer + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let got = Arc::new(Mutex::new(Vec::new()));
        let (all, answer) = (got.clone(), Arc::new(answer));
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (all, answer) = (all.clone(), answer.clone());
                tokio::spawn(async move {
                    let Some(got) = read(&mut stream).await else {
                        return;
                    };
                    all.lock().unwrap().push(got.clone());
                    let answer = answer(&got);
                    let mut out = format!("HTTP/1.1 {} X\r\nConnection: close\r\n", answer.status);
                    for (name, value) in &answer.headers {
                        out.push_str(&format!("{name}: {value}\r\n"));
                    }
                    out.push_str(&format!("Content-Length: {}\r\n\r\n", answer.body.len()));
                    let _ = stream.write_all(out.as_bytes()).await;
                    let _ = stream.write_all(&answer.body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self { url, got }
    }

    /// Tells what it received: method, path, headers in lower case and body.
    pub async fn echo() -> Self {
        Self::start(|got| {
            let headers: serde_json::Map<_, _> = got
                .headers
                .iter()
                .map(|(n, v)| (n.to_lowercase(), v.as_str().into()))
                .collect();
            Answer::json(
                &serde_json::json!({
                    "method": got.method, "path": got.path, "headers": headers, "body": got.body,
                })
                .to_string(),
            )
        })
        .await
    }

    pub fn got(&self) -> Vec<Got> {
        self.got.lock().unwrap().clone()
    }
    pub fn last(&self) -> Got {
        self.got().pop().expect("nothing was received")
    }
    pub fn at(&self, path: &str) -> String {
        format!("{}{path}", self.url)
    }
}
