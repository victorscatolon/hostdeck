//! Connections in HTTP/1.1 and HTTP/2, and the ones kept to be used again.
use crate::address::Target;
use crate::dial::{Dialed, Peer};
use crate::wire::{Wire, text};
use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue, Method, Version};
use http_body_util::combinators::UnsyncBoxBody;
use hyper::body::Incoming;
use hyper::client::conn::{http1, http2};
use hyper::upgrade::OnUpgrade;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use portopus_core::api::ApiHeader;
use portopus_core::{Error, ErrorCode, Result};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub(crate) type SendBody = UnsyncBoxBody<Bytes, std::io::Error>;

const IDLE: Duration = Duration::from_secs(60);
const IDLE_PER_SERVER: usize = 8;
const MAX_HEADERS: usize = 1000;
/// Large enough for a fast download over a slow round trip.
const H2_WINDOW: u32 = 8 << 20;

enum Sender {
    Http1(http1::SendRequest<SendBody>, Wire),
    Http2(http2::SendRequest<SendBody>),
}

pub(crate) struct Connection {
    sender: Sender,
    pub peer: Arc<Peer>,
    pub reused: bool,
}

/// Request ready for the wire, headers in order.
pub(crate) struct Head<'a> {
    pub method: &'a str,
    pub target: &'a Target,
    pub headers: &'a [(String, String)],
    /// Address in full in the request line, for a proxy.
    pub absolute: bool,
}

pub(crate) struct Answer {
    pub status: u16,
    pub status_text: String,
    pub version: Version,
    pub headers: Vec<ApiHeader>,
    pub body: Incoming,
    /// Of a 101: the stream, once the head is over.
    pub upgrade: Option<OnUpgrade>,
}

pub(crate) struct SendError {
    pub error: Error,
    /// The server did not receive the request.
    pub unsent: bool,
}

impl Connection {
    pub async fn new(dialed: Dialed) -> Result<Self> {
        let sender = if dialed.h2 {
            let (sender, connection) = http2::Builder::new(TokioExecutor::new())
                .timer(TokioTimer::new())
                .initial_stream_window_size(H2_WINDOW)
                .initial_connection_window_size(H2_WINDOW * 2)
                .max_header_list_size(1 << 20)
                .handshake(TokioIo::new(dialed.stream))
                .await
                .map_err(|e| network(&e))?;
            tokio::spawn(connection);
            Sender::Http2(sender)
        } else {
            let wire = Wire::default();
            let (sender, connection) = http1::Builder::new()
                .max_headers(MAX_HEADERS)
                .max_buf_size(1 << 20)
                .handshake(TokioIo::new(wire.wrap(dialed.stream)))
                .await
                .map_err(|e| network(&e))?;
            tokio::spawn(connection.with_upgrades());
            Sender::Http1(sender, wire)
        };
        Ok(Self {
            sender,
            peer: Arc::new(dialed.peer),
            reused: false,
        })
    }

    fn is_open(&self) -> bool {
        match &self.sender {
            Sender::Http1(sender, _) => sender.is_ready(),
            Sender::Http2(sender) => !sender.is_closed(),
        }
    }

    pub fn is_h2(&self) -> bool {
        matches!(self.sender, Sender::Http2(_))
    }

    /// Only for the next request of the same exchange.
    pub async fn ready(&mut self) -> bool {
        match &mut self.sender {
            Sender::Http1(sender, _) => {
                tokio::time::timeout(Duration::from_millis(200), sender.ready())
                    .await
                    .is_ok_and(|r| r.is_ok())
            }
            Sender::Http2(sender) => !sender.is_closed(),
        }
    }

    pub async fn send(
        &mut self,
        head: &Head<'_>,
        body: SendBody,
        informed: impl Fn(u16) + Send + Sync + 'static,
    ) -> Result<Answer, SendError> {
        let unsent = |error| SendError {
            error,
            unsent: true,
        };
        let mut request = self.request(head, body).map_err(unsent)?;
        hyper::ext::on_informational(&mut request, move |r| informed(r.status().as_u16()));
        let result = match &mut self.sender {
            Sender::Http1(sender, wire) => {
                sender.ready().await.map_err(|e| unsent(network(&e)))?;
                wire.next(raw_head(head));
                sender.try_send_request(request).await
            }
            Sender::Http2(sender) => {
                sender.ready().await.map_err(|e| unsent(network(&e)))?;
                sender.try_send_request(request).await
            }
        };
        let response = result.map_err(|mut e| SendError {
            unsent: e.take_message().is_some(),
            error: network(e.error()),
        })?;
        let mut response = response;
        let upgrade = (response.status() == http::StatusCode::SWITCHING_PROTOCOLS)
            .then(|| hyper::upgrade::on(&mut response));
        let (parts, body) = response.into_parts();
        let raw = match &self.sender {
            Sender::Http1(_, wire) => wire.take_head(),
            Sender::Http2(_) => None,
        };
        let raw = raw.unwrap_or_else(|| crate::wire::RawHead {
            status_text: parts.status.canonical_reason().unwrap_or_default().into(),
            headers: header_list(&parts.headers),
        });
        Ok(Answer {
            status: parts.status.as_u16(),
            status_text: raw.status_text,
            headers: raw.headers,
            version: parts.version,
            body,
            upgrade,
        })
    }

    fn request(&self, head: &Head<'_>, body: SendBody) -> Result<http::Request<SendBody>> {
        let invalid = |_| Error::invalid("the address has characters that are not valid");
        let method = Method::from_bytes(head.method.as_bytes())
            .map_err(|_| Error::invalid("invalid method"))?;
        let mut headers = HeaderMap::with_capacity(head.headers.len());
        let mut authority = None;
        for (name, value) in head.headers {
            let lower = name.to_ascii_lowercase();
            if self.is_h2() {
                match lower.as_str() {
                    // Not valid in HTTP/2, which has its own way of doing the same.
                    "connection" | "keep-alive" | "proxy-connection" | "transfer-encoding"
                    | "upgrade" => continue,
                    "te" if !value.eq_ignore_ascii_case("trailers") => continue,
                    "host" => {
                        authority = Some(value.as_str());
                        continue;
                    }
                    _ => {}
                }
            }
            headers.append(header_name(&lower)?, header_value(name, value)?);
        }
        let uri = if self.is_h2() {
            let authority = authority.map_or_else(|| head.target.authority(), str::to_owned);
            let scheme = if head.target.tls { "https" } else { "http" };
            format!("{scheme}://{authority}{}", head.target.path)
                .parse()
                .map_err(invalid)?
        } else {
            // The one that goes on the wire is in `raw_head`.
            http::Uri::from_static("/")
        };
        let mut request = http::Request::new(body);
        *request.method_mut() = method;
        *request.uri_mut() = uri;
        *request.headers_mut() = headers;
        Ok(request)
    }
}

pub(crate) fn header_name(name: &str) -> Result<HeaderName> {
    HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| Error::invalid("invalid name of a header").with_detail(name))
}

pub(crate) fn header_value(name: &str, value: &str) -> Result<HeaderValue> {
    HeaderValue::from_bytes(value.as_bytes())
        .map_err(|_| Error::invalid(format!("the header {name} has invalid characters")))
}

pub(crate) fn header_list(map: &HeaderMap) -> Vec<ApiHeader> {
    map.iter()
        .map(|(name, value)| ApiHeader {
            name: name.as_str().to_owned(),
            value: text(value.as_bytes()),
        })
        .collect()
}

/// Names and values were checked when building the request of `hyper`.
fn raw_head(head: &Head<'_>) -> Vec<u8> {
    let mut out = format!("{} ", head.method);
    if head.absolute {
        out.push_str(&head.target.origin());
    }
    out.push_str(&head.target.path);
    out.push_str(" HTTP/1.1\r\n");
    for (name, value) in head.headers {
        out.push_str(name);
        out.push_str(": ");
        out.push_str(value);
        out.push_str("\r\n");
    }
    out.push_str("\r\n");
    out.into_bytes()
}

/// `hyper` errors have no data of the request.
pub(crate) fn network(error: &hyper::Error) -> Error {
    let mut code = ErrorCode::Network;
    let mut text = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        if let Some(io) = cause.downcast_ref::<std::io::Error>()
            && error.is_user()
        {
            // The body, read from a file.
            code = Error::from(std::io::Error::from(io.kind())).code;
        }
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text = format!("{text}: {cause_text}");
        }
        source = cause.source();
    }
    if error.is_incomplete_message() {
        text = "the server closed the connection before answering".into();
    }
    Error::new(code, text)
}

#[derive(Default)]
pub(crate) struct Pool {
    idle: Mutex<HashMap<String, Vec<(Instant, Connection)>>>,
}

impl Pool {
    pub fn take(&self, key: &str) -> Option<Connection> {
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        idle.retain(|_, list| {
            list.retain(|(since, c)| since.elapsed() < IDLE && c.is_open());
            !list.is_empty()
        });
        let list = idle.get_mut(key)?;
        if let Some((since, shared)) = list.iter_mut().rev().find(|(_, c)| c.is_h2()) {
            *since = Instant::now();
            return shared.share();
        }
        let (_, mut connection) = list.pop()?;
        connection.reused = true;
        Some(connection)
    }

    pub fn put(&self, key: &str, connection: Connection) {
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        let list = idle.entry(key.to_owned()).or_default();
        if list.len() >= IDLE_PER_SERVER {
            list.remove(0);
        }
        list.push((Instant::now(), connection));
    }

    pub fn clear(&self) {
        self.idle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

impl Connection {
    /// HTTP/2 carries several requests at the same time.
    pub fn share(&self) -> Option<Self> {
        match &self.sender {
            Sender::Http1(..) => None,
            Sender::Http2(sender) => Some(Self {
                sender: Sender::Http2(sender.clone()),
                peer: self.peer.clone(),
                reused: true,
            }),
        }
    }
}
