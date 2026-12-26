#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::certs::{Authority, server};
use common::proxy::proxy;
use common::*;
use futures::{SinkExt, StreamExt};
use portopus_core::api::{ApiAuthKind, ApiDirection, ApiPhase, ApiStreamEvent};
use portopus_core::ssh::BoxStream;
use portopus_core::{ErrorCode, Secret};
use portopus_http::stream::{Outgoing, websocket};
use portopus_http::{Engine, Proxy, Request};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{
    ErrorResponse, Request as Asked, Response,
};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_util::sync::CancellationToken;

/// Repeats everything. "bye" closes with 4001, "drop" cuts, "big" sends a frame of 65 MB.
async fn echo(tls: Option<ServerConfig>) -> (u16, Arc<Mutex<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let tls = tls.map(|c| TlsAcceptor::from(Arc::new(c)));
    let asked = Arc::<Mutex<String>>::default();
    let seen = asked.clone();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (tls, seen) = (tls.clone(), seen.clone());
            tokio::spawn(async move {
                let stream: BoxStream = match tls {
                    Some(tls) => Box::new(tls.accept(stream).await.unwrap()),
                    None => Box::new(stream),
                };
                #[allow(clippy::result_large_err)]
                let check = |asked: &Asked, mut answer: Response| {
                    *seen.lock().unwrap() = format!("{} {:?}", asked.uri(), asked.headers());
                    if asked.uri().path() == "/private" {
                        let mut no = ErrorResponse::new(Some("not today".into()));
                        *no.status_mut() = http::StatusCode::FORBIDDEN;
                        no.headers_mut()
                            .insert("content-length", "9".parse().unwrap());
                        return Err(no);
                    }
                    answer
                        .headers_mut()
                        .insert("sec-websocket-protocol", "chat".parse().unwrap());
                    Ok(answer)
                };
                let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(stream, check).await
                else {
                    return;
                };
                socket.send(Message::Ping("p".into())).await.unwrap();
                while let Some(Ok(message)) = socket.next().await {
                    match &message {
                        Message::Text(t) if t.as_str() == "bye" => {
                            let frame = CloseFrame {
                                code: 4001.into(),
                                reason: "enough".into(),
                            };
                            socket.close(Some(frame)).await.unwrap();
                        }
                        Message::Text(t) if t.as_str() == "drop" => return,
                        Message::Text(t) if t.as_str() == "big" => {
                            let raw = socket.get_mut();
                            raw.write_all(&[0x82, 127, 0, 0, 0, 0, 5, 0, 0, 0])
                                .await
                                .unwrap();
                        }
                        Message::Text(_) | Message::Binary(_) => {
                            socket.send(message).await.unwrap()
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    (port, asked)
}

/// Sends the next message only after the answer to the one before.
async fn talk(request: Request, script: Vec<Outgoing>) -> Vec<ApiStreamEvent> {
    let engine = Engine::new().unwrap();
    let (tx, rx) = mpsc::channel(1);
    let events = Mutex::new(Vec::new());
    let script = Mutex::new(script.into_iter());
    let next = || {
        if let Some(out) = script.lock().unwrap().next() {
            tx.try_send(out).unwrap();
        }
    };
    let on_event = |event: ApiStreamEvent| {
        match &event {
            ApiStreamEvent::Open { .. } => next(),
            ApiStreamEvent::Message { message } if message.direction == ApiDirection::Received => {
                next()
            }
            _ => {}
        }
        events.lock().unwrap().push(event);
    };
    let cancel = CancellationToken::new();
    tokio::time::timeout(
        Duration::from_secs(20),
        websocket(&engine, request, rx, &on_event, &cancel),
    )
    .await
    .unwrap();
    events.into_inner().unwrap()
}
fn short(events: &[ApiStreamEvent]) -> Vec<String> {
    events
        .iter()
        .map(|e| match e {
            ApiStreamEvent::Open { response } => format!("open {}", response.status),
            ApiStreamEvent::Message { message: m } => {
                let way = if m.direction == ApiDirection::Sent {
                    ">"
                } else {
                    "<"
                };
                format!("{way} {} {} {}", m.data, m.binary, m.size)
            }
            ApiStreamEvent::Closed { code, reason, .. } => format!("closed {code} {reason}"),
            ApiStreamEvent::Failed { failure } => format!(
                "failed {:?} {:?}",
                failure.phase,
                failure.error.as_ref().unwrap().code
            ),
        })
        .collect()
}

#[tokio::test]
async fn conversation() {
    let (port, asked) = echo(None).await;
    let mut r = get(format!("ws://127.0.0.1:{port}/chat?a=1"));
    r.headers = vec![
        header("Sec-WebSocket-Protocol", "chat"),
        header("Connection", "close"),
        header("X-Mine", "1"),
    ];
    r.auth = auth(ApiAuthKind::Bearer, &[("token", "tok")]);
    let script = vec![
        Outgoing::Text("olá".into()),
        Outgoing::Binary(vec![1, 2, 3]),
        Outgoing::Finish,
        Outgoing::Close,
    ];
    // `Finish` means nothing here, and nothing answers it.
    let script = script
        .into_iter()
        .filter(|o| !matches!(o, Outgoing::Finish))
        .collect();
    let events = talk(r, script).await;
    assert_eq!(
        short(&events),
        [
            "open 101",
            "> olá false 4",
            "< olá false 4",
            "> AQID true 3",
            "< AQID true 3",
            "closed 1000 "
        ]
    );
    let ApiStreamEvent::Open { response } = &events[0] else {
        panic!()
    };
    assert!(
        response
            .headers
            .iter()
            .any(|h| h.name == "sec-websocket-protocol" && h.value == "chat")
    );
    let asked = asked.lock().unwrap().clone();
    assert!(
        asked.contains("/chat?a=1") && asked.contains("Bearer tok") && asked.contains("x-mine"),
        "{asked}"
    );
}

#[tokio::test]
async fn endings() {
    let (port, _) = echo(None).await;
    let url = format!("ws://127.0.0.1:{port}/");
    let say = |text: &str| vec![Outgoing::Text(text.into())];
    assert_eq!(
        short(&talk(get(&url), say("bye")).await).last().unwrap(),
        "closed 4001 enough"
    );
    assert!(
        short(&talk(get(&url), say("drop")).await)
            .last()
            .unwrap()
            .starts_with("closed 1006")
    );
    assert_eq!(
        short(&talk(get(&url), say("big")).await).last().unwrap(),
        "failed Download Unsupported"
    );

    let events = talk(get(format!("{url}private")), vec![]).await;
    let [ApiStreamEvent::Failed { failure }] = &events[..] else {
        panic!("{events:?}")
    };
    let error = failure.error.as_ref().unwrap();
    assert_eq!(
        (failure.phase, error.code, error.detail.as_deref()),
        (ApiPhase::Waiting, ErrorCode::AuthFailed, Some("not today"))
    );

    let plain = serve(|_| ok("a page")).await;
    assert_eq!(
        short(&talk(get(plain.url("/")), vec![]).await),
        ["failed Waiting Network"]
    );
    let wrong = serve(|_| Reply::Send(b"HTTP/1.1 101 S\r\nConnection: upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: no\r\n\r\n".to_vec())).await;
    assert_eq!(
        short(&talk(get(wrong.url("/")), vec![]).await),
        ["failed Waiting Network"]
    );
}

#[tokio::test]
async fn cancelling_says_goodbye() {
    let (port, _) = echo(None).await;
    let engine = Engine::new().unwrap();
    let cancel = CancellationToken::new();
    let events = Mutex::new(Vec::new());
    let (_tx, rx) = mpsc::channel(1);
    let on_event = |e| {
        events.lock().unwrap().push(e);
        cancel.cancel();
    };
    websocket(
        &engine,
        get(format!("ws://127.0.0.1:{port}/")),
        rx,
        &on_event,
        &cancel,
    )
    .await;
    assert_eq!(
        short(&events.into_inner().unwrap()),
        ["open 101", "closed 1000 "]
    );
}

#[tokio::test]
async fn through_tls_hosts_and_proxies() {
    let ca = Authority::new("Test CA");
    let (plain, _) = echo(None).await;
    // Offers HTTP/2, that cannot be chosen.
    let (secure, _) = echo(Some(server(
        &ca.sign("inside.test"),
        &[b"h2", b"http/1.1"],
        None,
    )))
    .await;
    let (port, log) = proxy(None).await;
    let host = Arc::new(FakeHost::default());
    for url in [
        format!("ws://inside.test:{plain}/"),
        format!("wss://inside.test:{secure}/"),
    ] {
        for by_host in [true, false] {
            let mut r = get(&url);
            r.options.ca_pem = ca.pem.clone();
            if by_host {
                r.options.route = through(&host);
            } else {
                r.options.proxy = Proxy::Url(Secret::new(format!("http://u:pw@127.0.0.1:{port}")));
            }
            let events = talk(r, vec![Outgoing::Text("hi".into()), Outgoing::Close]).await;
            assert_eq!(
                short(&events),
                ["open 101", "> hi false 2", "< hi false 2", "closed 1000 "],
                "{url}"
            );
        }
    }
    assert_eq!(host.opened.lock().unwrap().len(), 2);
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with(&format!("CONNECT inside.test:{plain} ")))
    );
}

#[tokio::test]
async fn failures_do_not_show_secrets() {
    // The page of the error repeats what was sent.
    let s = serve(|r| answer("403 No", &[], r.header("authorization").unwrap_or_default())).await;
    let mut r = get(s.url("/"));
    r.auth = auth(ApiAuthKind::Bearer, &[("token", "s3cr3t-value")]);
    let events = talk(r, vec![]).await;
    assert!(matches!(events[..], [ApiStreamEvent::Failed { .. }]));
    assert!(!format!("{events:?}").contains("s3cr3t"), "{events:?}");
}
