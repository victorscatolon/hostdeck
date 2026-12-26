//! Streamable HTTP on this computer, without sessions: one JSON answer for each request.
use crate::protocol::{self, Agent, Headers, PARSE_ERROR, Reply, Tools};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::header::{
    AUTHORIZATION, CONTENT_TYPE, HOST, HeaderMap, HeaderValue, ORIGIN, USER_AGENT,
};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use portopus_core::{Error, ErrorCode, Result};
use serde_json::Value;
use std::convert::Infallible;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio_util::sync::{CancellationToken, DropGuard};

pub(crate) const PATH: &str = "/mcp";
/// Session and name of the agent, sent by the bridge.
pub(crate) const AGENT: &str = "portopus-agent";
const MAX_BODY: usize = 8 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 64;
const HEADER_TIMEOUT: Duration = Duration::from_secs(15);

/// The one the user copies to an agent, and the one the bridge reads from the endpoint file.
#[derive(Clone)]
pub struct Tokens {
    pub user: String,
    pub bridge: String,
}

/// 256 random bits.
pub fn new_token() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::internal(format!("no random numbers: {e}")))?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes))
}

/// Dropping it closes the port and cancels what is running.
pub struct Server {
    port: u16,
    _stop: DropGuard,
}

struct Shared {
    port: u16,
    tokens: Tokens,
    tools: Arc<dyn Tools>,
}

impl Server {
    /// Port 0 picks a free one.
    pub async fn start(port: u16, tokens: Tokens, tools: Arc<dyn Tools>) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .await
            .map_err(|e| {
                Error::new(
                    ErrorCode::Conflict,
                    format!("could not use port {port}: {e}"),
                )
                .with_detail(port.to_string())
            })?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared {
            port,
            tokens,
            tools,
        });
        let stop = CancellationToken::new();
        tokio::spawn(accept(listener, shared, stop.clone()));
        Ok(Self {
            port,
            _stop: stop.drop_guard(),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

async fn accept(listener: TcpListener, shared: Arc<Shared>, stop: CancellationToken) {
    let room = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let Ok(place) = room.clone().acquire_owned().await else {
            return;
        };
        let stream = tokio::select! {
            () = stop.cancelled() => return,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(e) => {
                    tracing::warn!("mcp connection: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
        };
        let (shared, stop) = (shared.clone(), stop.clone());
        tokio::spawn(async move {
            let _place = place;
            tokio::select! {
                () = stop.cancelled() => {}
                () = serve(stream, shared) => {}
            }
        });
    }
}

async fn serve(stream: TcpStream, shared: Arc<Shared>) {
    let service = service_fn(move |request| {
        let shared = shared.clone();
        async move { Ok::<_, Infallible>(respond(request, &shared).await) }
    });
    // Hyper drops the answer being made when the other side closes, which cancels the tool.
    let connection = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_TIMEOUT)
        .serve_connection(TokioIo::new(stream), service);
    if let Err(e) = connection.await {
        tracing::debug!("mcp connection: {e}");
    }
}

fn plain(status: StatusCode, text: &'static str) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from_static(text.as_bytes())));
    *response.status_mut() = status;
    response
}

fn json(reply: Reply) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(reply.body.to_string().into()));
    *response.status_mut() = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::OK);
    let kind = HeaderValue::from_static("application/json");
    response.headers_mut().insert(CONTENT_TYPE, kind);
    response
}

/// Takes the same time whatever is different.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

async fn respond(request: Request<Incoming>, shared: &Shared) -> Response<Full<Bytes>> {
    let headers = request.headers();
    // A page in a browser, or a name that resolves to this computer (DNS rebinding).
    let host = header(headers, HOST.as_str()).unwrap_or("");
    let local = ["127.0.0.1", "localhost"]
        .iter()
        .any(|name| host == format!("{name}:{}", shared.port));
    if !local || headers.contains_key(ORIGIN) {
        return plain(StatusCode::FORBIDDEN, "only programs of this computer");
    }
    let token = header(headers, AUTHORIZATION.as_str())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map_or("", |(_, token)| token.trim());
    let bridge = same(token, &shared.tokens.bridge);
    if !bridge && !same(token, &shared.tokens.user) {
        return plain(StatusCode::UNAUTHORIZED, "wrong token");
    }
    if request.uri().path() != PATH {
        return plain(StatusCode::NOT_FOUND, "the address is /mcp");
    }
    if request.method() != Method::POST {
        return plain(StatusCode::METHOD_NOT_ALLOWED, "only POST");
    }
    let known = Headers {
        version: header(headers, "mcp-protocol-version").map(str::to_owned),
        method: header(headers, "mcp-method").map(str::to_owned),
        name: header(headers, "mcp-name").map(str::to_owned),
    };
    let mut agent = agent(headers, bridge);
    let Ok(body) = Limited::new(request.into_body(), MAX_BODY).collect().await else {
        return plain(StatusCode::PAYLOAD_TOO_LARGE, "the message is too big");
    };
    let Ok(message) = serde_json::from_slice::<Value>(&body.to_bytes()) else {
        return json(Reply {
            status: 400,
            body: protocol::error(&Value::Null, PARSE_ERROR, "invalid JSON"),
        });
    };
    if !bridge && let Some(name) = protocol::client_name(&message) {
        agent.name = name;
    }
    match protocol::answer(&message, Some(&known), &agent, shared.tools.as_ref()).await {
        Some(reply) => json(reply),
        None => plain(StatusCode::ACCEPTED, ""),
    }
}

fn agent(headers: &HeaderMap, bridge: bool) -> Agent {
    if bridge && let Some((session, name)) = header(headers, AGENT).and_then(|v| v.split_once(' '))
    {
        return Agent {
            name: name.into(),
            session: session.into(),
        };
    }
    // "claude-code/2.1.0 (cli)"
    let name = header(headers, USER_AGENT.as_str())
        .and_then(|v| v.split(['/', ' ']).next())
        .filter(|v| !v.is_empty())
        .unwrap_or("HTTP");
    Agent {
        name: name.chars().take(60).collect(),
        session: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::tests::Echo;
    use crate::protocol::{Answer, Tools};
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const LIST: &str =
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_access"}}"#;

    async fn start(tools: Arc<dyn Tools>) -> Server {
        let tokens = Tokens {
            user: "user-token".into(),
            bridge: "bridge-token".into(),
        };
        Server::start(0, tokens, tools).await.unwrap()
    }

    fn message(method: &str, headers: &str, body: &str) -> String {
        format!(
            "{method} /mcp HTTP/1.1\r\n{headers}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    async fn send(server: &Server, text: String) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", server.port()))
            .await
            .unwrap();
        stream.write_all(text.as_bytes()).await.unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).await.unwrap();
        out
    }

    #[tokio::test]
    async fn only_programs_of_this_computer_with_the_token() {
        let server = start(Arc::new(Echo)).await;
        let host = format!("Host: 127.0.0.1:{}\r\n", server.port());
        let good = format!("{host}Authorization: Bearer user-token\r\nUser-Agent: codex/1.0\r\n");
        let ok = send(&server, message("POST", &good, LIST)).await;
        assert!(
            ok.starts_with("HTTP/1.1 200") && ok.contains("codex|list_access|{}"),
            "{ok}"
        );
        for (headers, status) in [
            (host.clone(), "401"),
            (format!("{host}Authorization: Bearer user-tokem\r\n"), "401"),
            (format!("{host}Authorization: Basic user-token\r\n"), "401"),
            (format!("{good}Origin: http://localhost\r\n"), "403"),
            (
                "Host: evil.example\r\nAuthorization: Bearer user-token\r\n".into(),
                "403",
            ),
            (
                "Host: 127.0.0.1:1\r\nAuthorization: Bearer user-token\r\n".into(),
                "403",
            ),
        ] {
            let out = send(&server, message("POST", &headers, LIST)).await;
            assert!(
                out.starts_with(&format!("HTTP/1.1 {status}")),
                "{headers}\n{out}"
            );
        }
        let get = send(&server, message("GET", &good, "")).await;
        assert!(get.starts_with("HTTP/1.1 405"));
        let bad = send(&server, message("POST", &good, "{")).await;
        assert!(bad.starts_with("HTTP/1.1 400") && bad.contains("-32700"));
        let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert!(
            send(&server, message("POST", &good, note))
                .await
                .starts_with("HTTP/1.1 202")
        );
    }

    #[tokio::test]
    async fn the_new_version_checks_its_headers() {
        let server = start(Arc::new(Echo)).await;
        let base = format!(
            "Host: localhost:{}\r\nAuthorization: Bearer user-token\r\n",
            server.port()
        );
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}"#;
        let missing = send(&server, message("POST", &base, body)).await;
        assert!(missing.starts_with("HTTP/1.1 400") && missing.contains("-32020"));
        let all = format!("{base}MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/list\r\n");
        assert!(
            send(&server, message("POST", &all, body))
                .await
                .starts_with("HTTP/1.1 200")
        );
    }

    struct Slow(Arc<AtomicBool>);
    struct Gone(Arc<AtomicBool>);
    impl Drop for Gone {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    #[async_trait]
    impl Tools for Slow {
        async fn call(&self, _: &Agent, _: &str, _: Value) -> Answer {
            let _gone = Gone(self.0.clone());
            std::future::pending().await
        }
    }

    async fn wait_for(flag: &AtomicBool) -> bool {
        for _ in 0..100 {
            if flag.load(Ordering::SeqCst) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    #[tokio::test]
    async fn an_agent_that_leaves_or_a_stop_cancels_the_tool() {
        for leave in [true, false] {
            let gone = Arc::new(AtomicBool::new(false));
            let server = start(Arc::new(Slow(gone.clone()))).await;
            let port = server.port();
            let headers = format!(
                "Host: localhost:{port}\r\nAuthorization: Bearer bridge-token\r\nPortopus-Agent: s1 me\r\n"
            );
            let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            stream
                .write_all(message("POST", &headers, LIST).as_bytes())
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(!gone.load(Ordering::SeqCst));
            if leave {
                drop(stream);
            } else {
                drop(server);
            }
            assert!(wait_for(&gone).await, "leave: {leave}");
        }
    }
}
