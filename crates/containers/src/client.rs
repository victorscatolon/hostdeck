//! HTTP/1.1 over whatever a `Dial` opens, with a few idle connections kept for the next request.
use crate::dial::Dial;
use bytes::Bytes;
use hostdeck_core::{Error, ErrorCode, Result};
use http_body_util::{BodyExt, Empty, Limited};
use hyper::body::Incoming;
use hyper::client::conn::http1::{Builder, SendRequest};
use hyper::{HeaderMap, Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Opening one costs hundreds of milliseconds through WSL or SSH.
const IDLE: Duration = Duration::from_secs(30);
const MAX_IDLE: usize = 3;
/// A server allows about 10 sessions per SSH connection, shared with terminals and files. The
/// events and each log on screen use one more.
const QUICK: usize = 2;
const SLOW: usize = 3;
const MAX_BODY: usize = 32 * 1024 * 1024;
const MAX_BUFFER: usize = 256 * 1024;

type Sender = SendRequest<Empty<Bytes>>;

struct Conn {
    sender: Sender,
    driver: JoinHandle<Option<Error>>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

impl Conn {
    async fn open(dial: &dyn Dial) -> Result<Self> {
        let stream = dial.dial().await?;
        let (sender, connection) = Builder::new()
            .max_buf_size(MAX_BUFFER)
            .handshake(TokioIo::new(stream))
            .await
            .map_err(|e| failed(&e))?;
        let driver = tokio::spawn(async move { connection.await.err().and_then(|e| told(&e)) });
        Ok(Self { sender, driver })
    }

    /// The connection may have failed before the request reached it, and only it knows why.
    async fn reason(mut self, e: &hyper::Error) -> Error {
        if let Some(error) = told(e) {
            return error;
        }
        let driver = tokio::time::timeout(Duration::from_secs(1), &mut self.driver).await;
        match driver {
            Ok(Ok(Some(error))) => error,
            _ => failed(e),
        }
    }
}

/// The explanation that `ProcessStream` puts inside the reading error.
fn told(e: &hyper::Error) -> Option<Error> {
    let mut cause: Option<&dyn std::error::Error> = Some(e);
    while let Some(e) = cause {
        if let Some(io) = e.downcast_ref::<std::io::Error>() {
            return io.get_ref()?.downcast_ref::<Error>().cloned();
        }
        cause = e.source();
    }
    None
}

fn failed(e: &hyper::Error) -> Error {
    let mut cause: &dyn std::error::Error = e;
    while let Some(next) = cause.source() {
        cause = next;
    }
    Error::new(
        ErrorCode::Network,
        format!("the connection to the engine failed: {cause}"),
    )
}

pub(crate) fn dropped() -> Error {
    Error::new(ErrorCode::Network, "the connection to the engine was lost")
}

#[derive(Default)]
struct Idle {
    conns: Vec<(Conn, Instant)>,
    /// Someone is already waiting to close the expired ones.
    watched: bool,
}

pub(crate) struct Client {
    dial: Arc<dyn Dial>,
    idle: Mutex<Idle>,
    quick: Semaphore,
    slow: Semaphore,
}

#[derive(Debug, Clone)]
pub(crate) struct Call {
    pub method: Method,
    pub path: String,
    /// From the moment the request gets its turn until the end of the answer.
    pub timeout: Duration,
    /// Does not hold back the others while it waits, such as stopping a container.
    pub slow: bool,
}

pub(crate) struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

/// Answer that is still arriving. It owns its connection, which is closed with it.
pub(crate) struct Reply {
    response: Response<Incoming>,
    conn: Conn,
}

impl Reply {
    pub fn status(&self) -> StatusCode {
        self.response.status()
    }

    /// `None` at the end. Can be abandoned without losing data.
    pub async fn chunk(&mut self) -> Result<Option<Bytes>> {
        while let Some(frame) = self.response.body_mut().frame().await {
            let frame = frame.map_err(|e| told(&e).unwrap_or_else(dropped))?;
            if let Ok(data) = frame.into_data() {
                return Ok(Some(data));
            }
        }
        Ok(None)
    }
}

impl Client {
    pub fn new(dial: Arc<dyn Dial>) -> Self {
        Self {
            dial,
            idle: Mutex::default(),
            quick: Semaphore::new(QUICK),
            slow: Semaphore::new(SLOW),
        }
    }

    fn idle(&self) -> MutexGuard<'_, Idle> {
        self.idle.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self) -> Option<Conn> {
        let mut idle = self.idle();
        idle.conns
            .retain(|(conn, since)| since.elapsed() < IDLE && !conn.sender.is_closed());
        idle.conns.pop().map(|(conn, _)| conn)
    }

    fn put(self: &Arc<Self>, conn: Conn) {
        let mut idle = self.idle();
        if conn.sender.is_closed() || idle.conns.len() >= MAX_IDLE {
            return;
        }
        idle.conns.push((conn, Instant::now()));
        if !std::mem::replace(&mut idle.watched, true) {
            tokio::spawn(expire(Arc::downgrade(self)));
        }
    }

    async fn open(&self, method: &Method, path: &str) -> Result<Reply> {
        loop {
            let (mut conn, reused) = match self.take() {
                Some(conn) => (conn, true),
                None => (Conn::open(self.dial.as_ref()).await?, false),
            };
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("host", "docker")
                .header("user-agent", "Hostdeck")
                .body(Empty::new())
                .map_err(|_| Error::invalid("invalid address"))?;
            let (error, unsent) = match conn.sender.ready().await {
                Err(e) => (e, true),
                Ok(()) => match conn.sender.try_send_request(request).await {
                    Ok(response) => return Ok(Reply { response, conn }),
                    Err(mut e) => {
                        let unsent = e.take_message().is_some();
                        (e.into_error(), unsent)
                    }
                },
            };
            // The other side closes idle connections whenever it wants. What may have been
            // received is only asked again if asking twice changes nothing.
            if !(reused && (unsent || method == Method::GET)) {
                return Err(conn.reason(&error).await);
            }
        }
    }

    async fn collect(self: &Arc<Self>, reply: Reply) -> Result<Answer> {
        let Reply { response, conn } = reply;
        let (parts, body) = response.into_parts();
        let body = Limited::new(body, MAX_BODY)
            .collect()
            .await
            .map_err(|e| {
                if e.is::<http_body_util::LengthLimitError>() {
                    Error::new(
                        ErrorCode::Unsupported,
                        "the answer of the engine is too big",
                    )
                } else {
                    dropped()
                }
            })?
            .to_bytes();
        self.put(conn);
        Ok(Answer {
            status: parts.status,
            headers: parts.headers,
            body,
        })
    }

    pub async fn send(self: &Arc<Self>, call: &Call, cancel: &CancellationToken) -> Result<Answer> {
        let turn = if call.slow { &self.slow } else { &self.quick };
        let work = async {
            let _turn = turn
                .acquire()
                .await
                .map_err(|_| Error::internal("closed queue"))?;
            within(call.timeout, async {
                self.collect(self.open(&call.method, &call.path).await?)
                    .await
            })
            .await
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(Error::cancelled()),
            r = work => r,
        }
    }

    /// `Err` holds a whole answer when the status is not a success.
    pub async fn stream(
        self: &Arc<Self>,
        path: &str,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Result<Reply, Answer>> {
        let work = within(timeout, async {
            let reply = self.open(&Method::GET, path).await?;
            if reply.status().is_success() {
                Ok(Ok(reply))
            } else {
                Ok(Err(self.collect(reply).await?))
            }
        });
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(Error::cancelled()),
            r = work => r,
        }
    }
}

async fn within<T>(limit: Duration, work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(limit, work)
        .await
        .map_err(|_| Error::new(ErrorCode::Timeout, "the engine took too long to answer"))?
}

/// An idle connection is also a process running in WSL or on the host.
async fn expire(client: Weak<Client>) {
    loop {
        tokio::time::sleep(IDLE / 3).await;
        let Some(client) = client.upgrade() else {
            return;
        };
        let mut idle = client.idle();
        idle.conns.retain(|(_, since)| since.elapsed() < IDLE);
        if idle.conns.is_empty() {
            idle.watched = false;
            return;
        }
    }
}
