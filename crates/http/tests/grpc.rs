#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use bytes::Bytes;
use common::certs::{Authority, server};
use common::proxy::proxy;
use common::*;
use hostdeck_core::api::{ApiAuthKind, ApiDirection, ApiGrpc, ApiPhase, ApiStreamEvent};
use hostdeck_core::{ErrorCode, Secret};
use hostdeck_http::stream::{GrpcCall, Outgoing, grpc, grpc_services};
use hostdeck_http::{Engine, Proxy};
use http_body_util::{BodyExt, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_util::sync::CancellationToken;

fn file(name: &str) -> String {
    format!("{}/tests/{name}", env!("CARGO_MANIFEST_DIR"))
}
fn call(port: u16, method: &str, message: &str) -> GrpcCall {
    GrpcCall {
        grpc: ApiGrpc {
            service: "test.echo.Echo".into(),
            method: method.into(),
            message: message.into(),
            proto_paths: vec![file("echo.proto")],
            ..ApiGrpc::default()
        },
        request: get(format!("127.0.0.1:{port}")),
    }
}

/// The service of `echo.proto`, that knows nothing about its messages.
async fn echo(tls: Option<ServerConfig>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let tls = tls.map(|c| TlsAcceptor::from(Arc::new(c)));
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = tls.clone();
            tokio::spawn(async move {
                let builder = hyper::server::conn::http2::Builder::new(TokioExecutor::new());
                match tls {
                    Some(tls) => {
                        let stream = tls.accept(stream).await.unwrap();
                        let _ = builder
                            .serve_connection(TokioIo::new(stream), service_fn(answer_echo))
                            .await;
                    }
                    None => {
                        let _ = builder
                            .serve_connection(TokioIo::new(stream), service_fn(answer_echo))
                            .await;
                    }
                }
            });
        }
    });
    port
}

type Out = StreamBody<futures::stream::BoxStream<'static, Result<Frame<Bytes>, Infallible>>>;
async fn answer_echo(request: http::Request<Incoming>) -> Result<http::Response<Out>, Infallible> {
    assert_eq!(request.headers()["content-type"], "application/grpc");
    assert_eq!(request.headers()["te"], "trailers");
    assert!(!request.headers().contains_key("content-length"));
    let known = request.uri().path().starts_with("/test.echo.Echo/");
    let method = request.uri().path().rsplit('/').next().unwrap().to_owned();
    let token = request.headers().get("authorization").cloned();
    let (tx, rx) = mpsc::channel(8);
    let mut body = request.into_body();
    tokio::spawn(async move {
        let send = |frame| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(Ok(frame)).await;
            }
        };
        let mut count = 0_u8;
        if method != "Fail" {
            while let Some(Ok(frame)) = body.frame().await {
                let Ok(data) = frame.into_data() else {
                    continue;
                };
                // The end of the stream.
                if data.is_empty() {
                    continue;
                }
                count += 1;
                match method.as_str() {
                    // In two pieces, the first without a whole prefix.
                    "One" | "Chat" => {
                        send(Frame::data(data.slice(..3))).await;
                        send(Frame::data(data.slice(3..))).await;
                    }
                    _ => {}
                }
            }
        }
        if method == "Hang" {
            std::future::pending::<()>().await;
        }
        if method == "Collect" {
            send(Frame::data(Bytes::copy_from_slice(&[
                0, 0, 0, 0, 2, 8, count,
            ])))
            .await;
        }
        let mut trailers = http::HeaderMap::new();
        trailers.insert(
            "grpc-status",
            if !known {
                "12"
            } else if method == "Fail" {
                "5"
            } else {
                "0"
            }
            .parse()
            .unwrap(),
        );
        if method == "Fail" {
            trailers.insert("grpc-message", "n%C3%A3o h%C3%A1".parse().unwrap());
        }
        if let Some(token) = token {
            trailers.insert("x-token", token);
        }
        send(Frame::trailers(trailers)).await;
    });
    let stream = futures::stream::unfold(rx, |mut rx| async { rx.recv().await.map(|f| (f, rx)) });
    let mut response = http::Response::new(StreamBody::new(Box::pin(stream) as _));
    response
        .headers_mut()
        .insert("content-type", "application/grpc".parse().unwrap());
    Ok(response)
}

async fn run(call: GrpcCall, script: Vec<Outgoing>) -> Vec<ApiStreamEvent> {
    let engine = Engine::new().unwrap();
    let (tx, rx) = mpsc::channel(16);
    for out in script {
        tx.try_send(out).unwrap();
    }
    let events = Mutex::new(Vec::new());
    let cancel = CancellationToken::new();
    let on_event = |e| events.lock().unwrap().push(e);
    tokio::time::timeout(
        Duration::from_secs(20),
        grpc(&engine, call, rx, &on_event, &cancel),
    )
    .await
    .unwrap();
    drop(tx);
    events.into_inner().unwrap()
}
fn received(events: &[ApiStreamEvent]) -> Vec<serde_json::Value> {
    events
        .iter()
        .filter_map(|e| match e {
            ApiStreamEvent::Message { message: m } if m.direction == ApiDirection::Received => {
                Some(serde_json::from_str(&m.data).unwrap())
            }
            _ => None,
        })
        .collect()
}
fn end(events: &[ApiStreamEvent]) -> (u32, String) {
    match events.last().unwrap() {
        ApiStreamEvent::Closed { code, reason, .. } => (*code, reason.clone()),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn unary_through_everything() {
    let ca = Authority::new("Test CA");
    let plain = echo(None).await;
    let secure = echo(Some(server(&ca.sign("127.0.0.1"), &[b"h2"], None))).await;
    let (proxy_port, _) = proxy(None).await;
    let host = Arc::new(FakeHost::default());
    let message = r#"{"text":"olá","big":"9007199254740993","list":[1,2],"inner":{"k":{"text":"in"}},"kind":"SOME","raw":"AQI=","at":"2024-01-02T03:04:05Z"}"#;
    for (port, tls) in [(plain, false), (secure, true)] {
        for way in 0..3 {
            let mut c = call(port, "One", message);
            c.grpc.tls = tls;
            c.request.options.ca_pem = ca.pem.clone();
            c.request.auth = auth(ApiAuthKind::Bearer, &[("token", "tok")]);
            match way {
                0 => {}
                1 => c.request.options.route = through(&host),
                _ => {
                    c.request.options.proxy =
                        Proxy::Url(Secret::new(format!("http://u:pw@127.0.0.1:{proxy_port}")))
                }
            }
            let events = run(c, vec![]).await;
            assert_eq!(end(&events), (0, String::new()), "{events:?}");
            let got = &received(&events)[0];
            for (name, value) in serde_json::from_str::<serde_json::Map<_, _>>(message).unwrap() {
                if name == "inner" {
                    assert_eq!(got["inner"]["k"]["text"], "in");
                } else {
                    assert_eq!(got[&name], value);
                }
            }
            let Some(ApiStreamEvent::Closed { headers, .. }) = events.last() else {
                panic!()
            };
            assert!(
                headers
                    .iter()
                    .any(|h| h.name == "x-token" && h.value == "Bearer tok")
            );
        }
    }
    assert_eq!(host.opened.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn streaming() {
    let port = echo(None).await;
    // Two at the start and one later.
    let two = r#"{"text":"a"} {"text":"b"}"#;
    let events = run(
        call(port, "Collect", two),
        vec![Outgoing::Text(r#"{"text":"c"}"#.into()), Outgoing::Finish],
    )
    .await;
    assert_eq!(end(&events).0, 0, "{events:?}");
    assert_eq!(received(&events), [serde_json::json!({"count": 3})]);
    let events = run(
        call(port, "Chat", two),
        vec![Outgoing::Text(r#"{"text":"c"}"#.into()), Outgoing::Finish],
    )
    .await;
    let texts: Vec<_> = received(&events)
        .iter()
        .map(|m| m["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!((texts.join(""), end(&events).0), ("abc".into(), 0));
    let sent = events.iter().filter(|e| matches!(e, ApiStreamEvent::Message { message } if message.direction == ApiDirection::Sent)).count();
    assert_eq!(sent, 3);
    let events = run(call(port, "Chat", ""), vec![Outgoing::Close]).await;
    assert_eq!(end(&events), (1, "cancelled".into()));
}

#[tokio::test]
async fn failures() {
    let port = echo(None).await;
    assert_eq!(
        end(&run(call(port, "Fail", "{}"), vec![]).await),
        (5, "não há".into())
    );
    let failure = |events: Vec<ApiStreamEvent>| match events.last() {
        Some(ApiStreamEvent::Failed { failure }) => {
            (failure.phase, failure.error.clone().unwrap().code)
        }
        other => panic!("{other:?}"),
    };
    for (method, message, code) in [
        ("One", r#"{"nope":1}"#, ErrorCode::InvalidInput),
        ("One", "{} {}", ErrorCode::InvalidInput),
        ("One", "{", ErrorCode::InvalidInput),
        ("Missing", "{}", ErrorCode::NotFound),
    ] {
        assert_eq!(
            failure(run(call(port, method, message), vec![]).await),
            (ApiPhase::Preparing, code),
            "{method} {message}"
        );
    }
    let mut c = call(port, "One", "{}");
    c.grpc.proto_paths = vec![file("nothing.proto")];
    assert_eq!(failure(run(c, vec![]).await).1, ErrorCode::NotFound);
    let mut c = call(port, "Hang", "{}");
    c.request.options.timeout = Some(Duration::from_millis(500));
    assert_eq!(failure(run(c, vec![]).await).1, ErrorCode::Timeout);
    // Not gRPC at all.
    let web = h2::serve(None).await;
    assert_eq!(end(&run(call(web, "One", "{}"), vec![]).await).0, 2);
}

#[tokio::test]
async fn templates_from_files() {
    let engine = Engine::new().unwrap();
    let list = grpc_services(&engine, call(1, "", ""), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(list.len(), 1);
    let ways: Vec<_> = list[0]
        .methods
        .iter()
        .map(|m| (m.name.as_str(), m.client_streaming, m.server_streaming))
        .collect();
    assert_eq!(
        ways[..3],
        [
            ("One", false, false),
            ("Collect", true, false),
            ("Chat", true, true)
        ]
    );
    let template = &list[0].methods[0].template;
    let value: serde_json::Value = serde_json::from_str(template).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"text": "", "big": 0, "list": [0], "inner": {"key": {}}, "kind": "NONE", "yes": false, "at": "1970-01-01T00:00:00Z", "maybe": 0})
    );
    // And it is a message that can be sent.
    let port = echo(None).await;
    assert_eq!(end(&run(call(port, "One", template), vec![]).await).0, 0);
}

/// Of `tonic`, that is not ours.
async fn tonic_server(old: bool) -> u16 {
    use tonic::codec::CompressionEncoding::Gzip;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (_, health) = tonic_health::server::health_reporter();
    let health = health.send_compressed(Gzip);
    let describe = || {
        tonic_reflection::server::Builder::configure()
            .register_encoded_file_descriptor_set(tonic_health::pb::FILE_DESCRIPTOR_SET)
    };
    let mut builder = tonic::transport::Server::builder();
    let router = if old {
        builder.add_service(describe().build_v1alpha().unwrap())
    } else {
        builder.add_service(describe().build_v1().unwrap())
    };
    let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
    tokio::spawn(router.add_service(health).serve_with_incoming(incoming));
    port
}

#[tokio::test]
async fn against_another_implementation() {
    let engine = Engine::new().unwrap();
    for old in [false, true] {
        let port = tonic_server(old).await;
        let mut c = call(port, "Check", r#"{"service":""}"#);
        c.grpc.reflection = true;
        c.grpc.service = "grpc.health.v1.Health".into();
        let list = grpc_services(&engine, c.clone(), &CancellationToken::new())
            .await
            .unwrap();
        let health = list
            .iter()
            .find(|s| s.name == "grpc.health.v1.Health")
            .unwrap();
        assert!(
            health
                .methods
                .iter()
                .any(|m| m.name == "Watch" && m.server_streaming && !m.client_streaming)
        );

        let events = run(c.clone(), vec![]).await;
        assert_eq!(end(&events).0, 0, "{events:?}");
        assert_eq!(
            received(&events),
            [serde_json::json!({"status": "SERVING"})]
        );
        let ApiStreamEvent::Open { response } = events
            .iter()
            .find(|e| matches!(e, ApiStreamEvent::Open { .. }))
            .unwrap()
        else {
            panic!()
        };
        assert!(
            response
                .headers
                .iter()
                .any(|h| h.name == "grpc-encoding" && h.value == "gzip"),
            "{response:?}"
        );

        c.grpc.message = r#"{"service":"unknown"}"#.into();
        assert_eq!(end(&run(c.clone(), vec![]).await).0, 5);

        // Never ends by itself.
        c.grpc.method = "Watch".into();
        c.grpc.message = "{}".into();
        let (_tx, rx) = mpsc::channel(1);
        let cancel = CancellationToken::new();
        let events = Mutex::new(Vec::new());
        let on_event = |e: ApiStreamEvent| {
            if matches!(&e, ApiStreamEvent::Message { message } if message.direction == ApiDirection::Received)
            {
                cancel.cancel();
            }
            events.lock().unwrap().push(e);
        };
        grpc(&engine, c.clone(), rx, &on_event, &cancel).await;
        let events = events.into_inner().unwrap();
        assert_eq!((received(&events).len(), end(&events).0), (1, 1));
        c.grpc.service = "does.not.Exist".into();
        assert!(matches!(
            run(c, vec![]).await.last(),
            Some(ApiStreamEvent::Failed { .. })
        ));
    }
    // Without reflection.
    let mut c = call(echo(None).await, "", "");
    c.grpc.reflection = true;
    let error = grpc_services(&engine, c, &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Unsupported);
}
