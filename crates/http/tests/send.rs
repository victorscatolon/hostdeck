//! What goes on the wire and what comes back, without TLS.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use portopus_core::ErrorCode;
use portopus_core::Secret;
use portopus_core::api::{
    ApiAuthKind, ApiHttpVersion, ApiLanguage, ApiPhase, ApiResponse, ApiServerEvent,
};
use portopus_http::{Body, CookieJar, Engine, Observer, Part, PartContent};
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

fn engine() -> Engine {
    Engine::new().unwrap()
}

#[tokio::test]
async fn the_wire_has_what_was_written() {
    let server = serve(|_| {
        Reply::Send(
            b"HTTP/1.1 207 Quite Fine\r\nX-One: 1\r\nset-COOKIE: a=1\r\nX-one: 2\r\nContent-Length: 2\r\nContent-Type: application/json\r\n\r\n{}"
                .to_vec(),
        )
    })
    .await;
    let mut r = request("PURGE", server.url("/a b?q={x}&ç=1#frag"));
    r.headers = vec![
        header("x-Lower-UPPER", "1"),
        header("Accept", "text/plain"),
        header("X-Two", "a"),
        header("x-other", "  é  "),
        header("X-Two", "b"),
        header("User-Agent", ""),
        // A stale size, as those of imported requests.
        header("content-length", "999"),
    ];
    r.body = Body::Bytes(b"hello".to_vec());
    let out = send_ok(&engine(), r).await;
    let got = server.last();
    assert_eq!(got.line, "PURGE /a%20b?q=%7Bx%7D&%C3%A7=1 HTTP/1.1");
    let host = server.address();
    let expected = [
        ("Host", host.as_str()),
        ("x-Lower-UPPER", "1"),
        ("Accept", "text/plain"),
        ("X-Two", "a"),
        ("x-other", "é"),
        ("X-Two", "b"),
        ("content-length", "5"),
        ("Accept-Encoding", "gzip, deflate, br, zstd"),
    ];
    let headers: Vec<_> = got.headers.iter().map(|(n, v)| (&**n, &**v)).collect();
    assert_eq!(headers, expected);
    let sent: Vec<_> = out
        .sent
        .headers
        .iter()
        .map(|h| (&*h.name, &*h.value))
        .collect();
    assert_eq!(sent, expected);
    assert_eq!((got.text().as_str(), out.sent.body_size), ("hello", 5));
    let response = out.response.unwrap();
    assert_eq!(
        (response.status, &*response.status_text),
        (207, "Quite Fine")
    );
    let headers: Vec<_> = response
        .headers
        .iter()
        .map(|h| (&*h.name, &*h.value))
        .collect();
    assert_eq!(
        headers[..3],
        [("X-One", "1"), ("set-COOKIE", "a=1"), ("X-one", "2")]
    );
    assert_eq!(response.protocol, "HTTP/1.1");
    assert_eq!(response.language, ApiLanguage::Json);
    assert_eq!(response.text.as_deref(), Some("{}"));
    assert_eq!(response.cookies[0].name, "a");
    assert_eq!(response.remote_address, Some(host));
    assert!(response.timings.connect.is_some() && response.timings.waiting.is_some());
    assert!(response.timings.dns.is_none() && response.timings.tls.is_none());
}

#[tokio::test]
async fn an_address_may_go_as_typed() {
    let server = serve(|_| ok("")).await;
    let mut r = get(server.url("/{id}|é?a=\"b\" c"));
    r.options.encode_url = false;
    send_ok(&engine(), r).await;
    assert_eq!(server.last().path(), "/{id}|é?a=\"b\"%20c");
}

#[tokio::test]
async fn invalid_requests_fail_before_the_network() {
    let server = serve(|_| ok("")).await;
    type Change = Box<dyn Fn(&mut portopus_http::Request)>;
    fn change(f: impl Fn(&mut portopus_http::Request) + 'static) -> Change {
        Box::new(f)
    }
    for (change, code) in [
        (change(|r| r.method = "A B".into()), ErrorCode::InvalidInput),
        (
            change(|r| r.url = "http://".into()),
            ErrorCode::InvalidInput,
        ),
        (
            change(|r| r.headers.push(header("a b", "1"))),
            ErrorCode::InvalidInput,
        ),
        (
            change(|r| r.headers.push(header("a", "1\r\nEvil: 1"))),
            ErrorCode::InvalidInput,
        ),
        (
            change(|r| r.body = Body::File("Z:/not/here".into())),
            ErrorCode::NotFound,
        ),
        (
            change(|r| r.auth.kind = ApiAuthKind::Unsupported),
            ErrorCode::Unsupported,
        ),
        (
            change(|r| r.headers.push(header("Transfer-Encoding", "gzip"))),
            ErrorCode::Unsupported,
        ),
    ] {
        let mut r = get(server.url("/"));
        change(&mut r);
        let failure = send(&engine(), r).await.failure.unwrap();
        assert_eq!(failure.phase, ApiPhase::Preparing);
        assert_eq!(failure.error.unwrap().code, code);
    }
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn bodies() {
    let server = serve(|r| ok(&r.body.len().to_string())).await;
    let engine = engine();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.bin");
    let big: Vec<u8> = (0..3_000_000u32).map(|i| i as u8).collect();
    std::fs::write(&path, &big).unwrap();

    let mut r = request("GET", server.url("/"));
    r.body = Body::File(path.clone());
    send_ok(&engine, r).await;
    let got = server.last();
    assert!(got.body == big);
    assert_eq!(got.header("content-type"), Some("application/octet-stream"));

    let mut r = request("POST", server.url("/"));
    r.headers = vec![
        header("Transfer-Encoding", "chunked"),
        header("Expect", "100-continue"),
    ];
    r.body = Body::File(path.clone());
    let started = Instant::now();
    send_ok(&engine, r).await;
    assert!(
        started.elapsed() < Duration::from_millis(900),
        "did not wait for the limit"
    );
    let got = server.last();
    assert!(got.body == big);
    assert_eq!(got.header("content-length"), None);

    let mut r = request("POST", server.url("/"));
    r.headers = vec![header("Content-Type", "multipart/form-data")];
    r.body = Body::Form(vec![
        Part {
            name: "a".into(),
            content_type: None,
            content: PartContent::Text("1".into()),
        },
        Part {
            name: "f".into(),
            content_type: Some("x/y".into()),
            content: PartContent::File(path),
        },
    ]);
    let out = send_ok(&engine, r).await;
    let got = server.last();
    let kind = got.header("content-type").unwrap();
    let boundary = kind.split_once("boundary=").unwrap().1;
    assert!(
        got.body.starts_with(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n")
                .as_bytes()
        )
    );
    assert!(
        got.body
            .ends_with(format!("\r\n--{boundary}--\r\n").as_bytes())
    );
    assert_eq!(out.sent.body_size, got.body.len() as u64);
    assert!(out.sent.body.unwrap().contains("<3000000 bytes>"));

    // Without a body.
    send_ok(&engine, request("POST", server.url("/"))).await;
    assert_eq!(server.last().header("content-length"), Some("0"));
    send_ok(&engine, request("DELETE", server.url("/"))).await;
    assert_eq!(server.last().header("content-length"), None);
    let head = send_ok(&engine, request("HEAD", server.url("/"))).await;
    // The server of the test answers a body to HEAD: the connection is not used again.
    assert_eq!(head.response.unwrap().size, 0);
}

fn hop(r: &Req) -> Reply {
    let path = r.path().split('?').next().unwrap();
    match path.split_once("/to/") {
        Some((status, to)) => answer(&format!("{} X", &status[1..]), &[("Location", to)], "moved"),
        None => ok("end"),
    }
}

#[tokio::test]
async fn redirects_change_the_method() {
    let server = serve(hop).await;
    let engine = engine();
    for (status, method, keep, then, body) in [
        (301, "POST", false, "GET", ""),
        (302, "POST", false, "GET", ""),
        (302, "PUT", false, "PUT", "x"),
        (303, "PUT", false, "GET", ""),
        (303, "HEAD", false, "HEAD", ""),
        (307, "POST", false, "POST", "x"),
        (308, "PATCH", false, "PATCH", "x"),
        (301, "POST", true, "POST", "x"),
        (303, "POST", true, "POST", "x"),
    ] {
        let mut r = request(method, server.url(&format!("/{status}/to//end")));
        r.options.keep_method = keep;
        if method != "HEAD" {
            r.headers = vec![header("Content-Type", "text/plain"), header("X-Keep", "1")];
            r.body = Body::Bytes(b"x".to_vec());
        }
        let out = send(&engine, r).await;
        let got = server.last();
        assert_eq!(
            (got.method(), &*got.text()),
            (then, body),
            "{status} {method}"
        );
        assert_eq!(got.header("content-type").is_some(), !body.is_empty());
        let response = out.response.unwrap();
        assert_eq!(response.redirects.len(), 1);
        assert_eq!(response.redirects[0].status, status);
        assert_eq!(response.redirects[0].method, method);
        assert_eq!(response.redirects[0].location, "/end");
        assert_eq!(response.url, server.url("/end"));
    }
}

#[tokio::test]
async fn redirect_limits() {
    let server = serve(|r| match r.path() {
        "/app" => answer("302 Found", &[("Location", "myapp://x?code=1")], "app"),
        _ => answer("302 Found", &[("Location", "/loop")], "again"),
    })
    .await;
    let engine = engine();
    let mut r = get(server.url("/loop"));
    r.options.max_redirects = 3;
    let out = send(&engine, r).await;
    assert_eq!(server.requests().len(), 4);
    assert!(
        out.failure
            .unwrap()
            .error
            .unwrap()
            .message
            .contains("3 redirects")
    );
    let response = out.response.unwrap();
    assert_eq!((response.status, response.redirects.len()), (302, 3));
    assert_eq!(out.body, b"again");
    let mut r = get(server.url("/loop"));
    r.options.follow_redirects = false;
    assert_eq!(send_ok(&engine, r).await.response.unwrap().status, 302);
    // An address for another program is the end of the way.
    assert_eq!(
        text(&send_ok(&engine, get(server.url("/app"))).await),
        "app"
    );
}

#[tokio::test]
async fn credentials_do_not_follow_to_another_origin() {
    let other = serve(hop).await;
    let to = other.url("/end");
    let server = serve(hop).await;
    let engine = engine();
    let secret = "s3cr3t-value";
    for auth_ in [
        auth(ApiAuthKind::Bearer, &[("token", secret)]),
        auth(
            ApiAuthKind::Basic,
            &[("username", "u"), ("password", secret)],
        ),
        auth(ApiAuthKind::ApiKey, &[("key", "X-Key"), ("value", secret)]),
        auth(
            ApiAuthKind::ApiKey,
            &[("key", "k"), ("value", secret), ("in", "query")],
        ),
    ] {
        for (first, same) in [
            (server.url("/302/to//end"), true),
            (server.url(&format!("/307/to/{to}")), false),
        ] {
            let mut r = get(first);
            r.auth = auth_.clone();
            r.headers = vec![
                header("Cookie", "own=1"),
                header("X-Mine", "masked-one"),
                header("X-Free", "free"),
            ];
            r.mask = vec![Secret::new("masked-one")];
            let jar = Arc::new(CookieJar::default());
            r.options.cookies = Some(jar);
            let out = send_ok(&engine, r).await;
            let got = if same { server.last() } else { other.last() };
            let all = format!("{got:?}");
            let base = "dTpzM2NyM3QtdmFsdWU=";
            assert_eq!(all.contains(secret) || all.contains(base), same, "{all}");
            assert_eq!(got.header("cookie").is_some(), same);
            assert_eq!(got.header("x-mine").is_some(), same);
            assert_eq!(got.header("x-free"), Some("free"));
            let shown = format!("{:?} {:?}", out.sent, out.response);
            assert!(
                !shown.contains(secret) && !shown.contains("masked-one"),
                "{shown}"
            );
            assert!(!shown.contains(base) && !shown.contains("own=1"));
        }
    }
}

#[tokio::test]
async fn cookies() {
    let server = serve(|r| match r.path() {
        "/login" => answer(
            "302 Found",
            &[
                ("Location", "/home"),
                ("Set-Cookie", "sid=abc; Path=/; HttpOnly"),
                ("Set-Cookie", "gone=1; Max-Age=0"),
            ],
            "",
        ),
        _ => ok(r.header("cookie").unwrap_or("none")),
    })
    .await;
    let engine = engine();
    let jar = Arc::new(CookieJar::default());
    let mut r = get(server.url("/login"));
    r.options.cookies = Some(jar.clone());
    let out = send_ok(&engine, r).await;
    assert_eq!(text(&out), "sid=abc");
    assert_eq!(out.response.unwrap().cookies[0].name, "sid");
    assert_eq!(jar.list().len(), 1);
    let mut r = get(server.url("/x"));
    r.options.cookies = Some(jar.clone());
    r.headers = vec![header("cookie", "a=1; sid=mine")];
    assert_eq!(text(&send_ok(&engine, r).await), "a=1; sid=mine");
    assert_eq!(
        text(&send_ok(&engine, get(server.url("/login"))).await),
        "none"
    );
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

#[tokio::test]
async fn compressed_bodies() {
    let server = serve(|r| {
        let zeros = gzip(&vec![b'0'; 50 << 20]);
        let zip = [("Content-Encoding", "gzip"), ("Content-Type", "text/plain")];
        match r.path() {
            "/bomb" => answer("200 OK", &zip, zeros),
            "/bad" => answer("200 OK", &zip, "not gzip"),
            "/empty" => answer("200 OK", &zip, ""),
            _ => answer("200 OK", &zip, gzip("olá".as_bytes())),
        }
    })
    .await;
    let engine = engine();
    let out = send_ok(&engine, get(server.url("/"))).await;
    assert_eq!(text(&out), "olá");
    let response = out.response.unwrap();
    assert_eq!(response.size, 4);
    assert!(response.transferred > 20);
    let mut r = get(server.url("/bomb"));
    r.options.max_body = 2 << 20;
    let out = send_ok(&engine, r).await;
    assert_eq!(out.body.len(), 2 << 20);
    let response = out.response.unwrap();
    assert!(response.truncated && response.text_truncated);
    assert_eq!(response.text.unwrap().len(), 1 << 20);
    let out = send(&engine, get(server.url("/bad"))).await;
    let failure = out.failure.unwrap();
    assert_eq!(failure.phase, ApiPhase::Download);
    assert_eq!(failure.error.unwrap().code, ErrorCode::Corrupted);
    assert_eq!(out.response.unwrap().status, 200);
    send_ok(&engine, get(server.url("/empty"))).await;
}

#[tokio::test]
async fn an_interrupted_body_is_kept() {
    let server =
        serve(|_| Reply::Last(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nhalf".to_vec()))
            .await;
    let out = send(&engine(), get(server.url("/"))).await;
    let failure = out.failure.unwrap();
    assert_eq!(failure.phase, ApiPhase::Download);
    assert_eq!(failure.error.unwrap().code, ErrorCode::Network);
    assert_eq!(out.body, b"half");
    let response = out.response.unwrap();
    assert_eq!((response.size, response.text.as_deref()), (4, Some("half")));
}

#[tokio::test]
async fn time_limit_and_cancelling() {
    let server = serve(|r| match r.path() {
        "/silent" => Reply::Hang(Vec::new()),
        _ => Reply::Hang(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nhalf".to_vec()),
    })
    .await;
    let engine = engine();
    for (path, phase, body) in [
        ("/silent", ApiPhase::Waiting, &b""[..]),
        ("/half", ApiPhase::Download, b"half"),
    ] {
        let mut r = get(server.url(path));
        r.options.timeout = Some(Duration::from_millis(150));
        let out = send(&engine, r).await;
        let failure = out.failure.unwrap();
        assert_eq!(
            (failure.phase, failure.error.unwrap().code),
            (phase, ErrorCode::Timeout)
        );
        assert_eq!(out.body, body);

        let cancel = CancellationToken::new();
        let (later, started) = (cancel.clone(), Instant::now());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            later.cancel();
        });
        let out = engine
            .send(get(server.url(path)), &portopus_http::Quiet, &cancel)
            .await;
        assert!(started.elapsed() < Duration::from_secs(2));
        let failure = out.failure.unwrap();
        assert_eq!(
            (failure.phase, failure.error.unwrap().code),
            (phase, ErrorCode::Cancelled)
        );
        assert_eq!(out.sent.method, "GET");
    }
}

#[tokio::test]
async fn connections_are_used_again() {
    let server = serve(|r| match r.path() {
        "/last" => answer("200 OK", &[("Connection", "close")], "x"),
        _ => ok("x"),
    })
    .await;
    let engine = engine();
    let mut reused = Vec::new();
    for path in ["/", "/", "/last", "/"] {
        let response = send_ok(&engine, get(server.url(path)))
            .await
            .response
            .unwrap();
        assert_eq!(response.reused, response.timings.connect.is_none());
        reused.push(response.reused);
    }
    assert_eq!(reused, [false, true, true, false]);
    let conns: Vec<_> = server.requests().iter().map(|r| r.conn).collect();
    assert_eq!(conns, [0, 0, 0, 1]);
}

#[tokio::test]
async fn a_stale_connection_is_retried_only_when_safe() {
    // Answers once per connection, and drops the second request.
    let seen: Arc<Mutex<Vec<usize>>> = Arc::default();
    let server = serve(move |r| {
        let mut seen = seen.lock().unwrap();
        if seen.contains(&r.conn) {
            return Reply::Last(Vec::new());
        }
        seen.push(r.conn);
        ok("x")
    })
    .await;
    let engine = engine();
    send_ok(&engine, get(server.url("/"))).await;
    let out = send_ok(&engine, get(server.url("/"))).await;
    assert!(!out.response.unwrap().reused);
    assert_eq!(server.requests().len(), 3);
    let mut r = request("POST", server.url("/"));
    r.body = Body::Bytes(b"pay".to_vec());
    let failure = send(&engine, r).await.failure.unwrap();
    assert_eq!(failure.phase, ApiPhase::Waiting);
    // Sent only once.
    assert_eq!(
        server
            .requests()
            .iter()
            .filter(|r| r.method() == "POST")
            .count(),
        1
    );
}

#[derive(Default)]
struct Watcher {
    phases: Mutex<Vec<ApiPhase>>,
    events: Mutex<Vec<ApiServerEvent>>,
    streaming: Mutex<Option<ApiResponse>>,
    progress: Mutex<Vec<(u64, Option<u64>)>>,
    cancel: CancellationToken,
}
impl Observer for Watcher {
    fn phase(&self, phase: ApiPhase) {
        self.phases.lock().unwrap().push(phase);
    }
    fn progress(&self, received: u64, total: Option<u64>) {
        self.progress.lock().unwrap().push((received, total));
    }
    fn streaming(&self, response: &ApiResponse) {
        *self.streaming.lock().unwrap() = Some(response.clone());
    }
    fn event(&self, event: ApiServerEvent) {
        let mut events = self.events.lock().unwrap();
        events.push(event);
        if events.len() == 2 {
            self.cancel.cancel();
        }
    }
}

#[tokio::test]
async fn streams_of_events() {
    let server = serve(|_| {
        Reply::Hang(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: 1\n\nid: 7\nevent: e\ndata: 2\n\n".to_vec())
    })
    .await;
    let watcher = Watcher::default();
    let mut r = get(server.url("/"));
    // Covers only up to the headers.
    r.options.timeout = Some(Duration::from_secs(5));
    let out = engine().send(r, &watcher, &watcher.cancel).await;
    assert!(out.failure.is_none(), "stopping is not a failure");
    let events = watcher.events.lock().unwrap();
    assert_eq!((&*events[0].data, &*events[1].event), ("1", "e"));
    assert_eq!(events[1].id.as_deref(), Some("7"));
    assert_eq!(
        watcher.streaming.lock().unwrap().as_ref().unwrap().status,
        200
    );
    assert!(out.response.unwrap().text.unwrap().starts_with("data: 1"));
    assert_eq!(
        *watcher.phases.lock().unwrap(),
        [
            ApiPhase::Preparing,
            ApiPhase::Connect,
            ApiPhase::Waiting,
            ApiPhase::Download
        ]
    );
}

#[tokio::test]
async fn through_a_host() {
    let server = serve(|_| ok("from inside")).await;
    let host = Arc::new(FakeHost::default());
    let mut r = get(format!("http://inside.test:{}/", server.port));
    r.options.route = through(&host);
    r.options.proxy = portopus_http::Proxy::System;
    let engine = engine();
    let watcher = Watcher::default();
    let out = engine
        .send(r.clone(), &watcher, &CancellationToken::new())
        .await;
    assert_eq!(text(&out), "from inside");
    let response = out.response.unwrap();
    assert!(response.timings.tunnel.is_some() && response.timings.dns.is_none());
    assert_eq!(
        *host.opened.lock().unwrap(),
        [format!("inside.test:{}", server.port)]
    );
    assert!(watcher.phases.lock().unwrap().starts_with(&[
        ApiPhase::Preparing,
        ApiPhase::Tunnel,
        ApiPhase::Connect
    ]));
    assert_eq!(
        watcher.progress.lock().unwrap().last(),
        Some(&(11, Some(11)))
    );
    // The connection of a host does not serve the direct route.
    r.options.route = portopus_http::Route::Direct;
    let failure = send(&engine, r).await.failure.unwrap();
    assert_eq!(failure.phase, ApiPhase::Dns);
    let mut r = get("http://inside.test:1/");
    r.options.route = through(&host);
    assert_eq!(
        send(&engine, r).await.failure.unwrap().phase,
        ApiPhase::Connect
    );
}

#[tokio::test]
async fn http2_without_tls() {
    let port = common::h2::serve(None).await;
    let mut r = request("POST", format!("http://127.0.0.1:{port}/x?y"));
    r.options.http_version = ApiHttpVersion::Http2;
    r.headers = vec![
        header("Host", "virtual.test"),
        header("Connection", "close"),
        header("X-Up", "1"),
    ];
    r.body = Body::Bytes(vec![b'z'; 200_000]);
    let engine = engine();
    let out = send_ok(&engine, r.clone()).await;
    assert_eq!(text(&out), "POST http://virtual.test/x?y 200000 x-up=1");
    let response = out.response.unwrap();
    assert_eq!(
        (&*response.protocol, &*response.status_text, response.reused),
        ("HTTP/2", "OK", false)
    );
    assert!(send_ok(&engine, r).await.response.unwrap().reused);
}

#[tokio::test]
async fn refused_connection() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let failure = send(&engine(), get(format!("http://127.0.0.1:{port}/?key=abc")))
        .await
        .failure
        .unwrap();
    assert_eq!(failure.phase, ApiPhase::Connect);
    let error = failure.error.unwrap();
    assert_eq!(error.code, ErrorCode::Network);
    assert!(!format!("{error:?}").contains("abc"));
}
