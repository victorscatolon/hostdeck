#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_core::{ErrorCode, Result, Secret};
use hostdeck_http::oauth2::{self, DeviceCode, Params};
use hostdeck_http::{Engine, Options, Proxy};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

fn params(list: &[(&str, &str)]) -> Params {
    list.iter()
        .map(|(k, v)| ((*k).to_owned(), Secret::new(*v)))
        .collect()
}
fn options() -> Options {
    Options {
        proxy: Proxy::None,
        ..Options::default()
    }
}
fn form(text: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(text.as_bytes())
        .into_owned()
        .collect()
}
fn never(_: &str) -> Result<()> {
    panic!("nothing to open")
}
async fn token(
    params: &Params,
    open: &(dyn Fn(&str) -> Result<()> + Send + Sync),
) -> Result<oauth2::Token> {
    let engine = Engine::new().unwrap();
    oauth2::token(
        &engine,
        params,
        &options(),
        open,
        &|_| {},
        &CancellationToken::new(),
    )
    .await
}
const JSON: (&str, &str) = ("Content-Type", "application/json");
fn granted() -> Reply {
    answer(
        "200 OK",
        &[JSON],
        r#"{"access_token":"tok-1","refresh_token":"ref-1","expires_in":"3600","token_type":"bearer"}"#,
    )
}

#[tokio::test]
async fn client_credentials_and_password() {
    let s = serve(|_| granted()).await;
    let url = s.url("/token");
    let mut p = params(&[
        ("grant_type", "client_credentials"),
        ("accessTokenUrl", &url),
        ("clientId", "me:1"),
        ("clientSecret", "s+cr/t"),
        ("scope", "a b"),
        (
            "tokenRequestParams",
            r#"[{"key":"x","value":"1","send_as":"request_header"},{"key":"y","value":"2","send_as":"request_url"},{"key":"z","value":"3"},{"key":"off","value":"3","enabled":false}]"#,
        ),
    ]);
    let got = token(&p, &never).await.unwrap();
    assert_eq!(
        (got.access.expose(), got.kind.as_str()),
        ("tok-1", "bearer")
    );
    assert!(!format!("{got:?}").contains("tok-1"));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    assert!(got.expires_at.unwrap().abs_diff(now + 3_600_000) < 10_000);
    let seen = s.last();
    // base64("me%3A1:s%2Bcr%2Ft")
    assert_eq!(
        seen.header("authorization"),
        Some("Basic bWUlM0ExOnMlMkJjciUyRnQ=")
    );
    assert_eq!((seen.header("x"), seen.path()), (Some("1"), "/token?y=2"));
    let sent = form(&seen.text());
    assert_eq!((sent["scope"].as_str(), sent["z"].as_str()), ("a b", "3"));
    assert!(!sent.contains_key("client_id") && !sent.contains_key("off"));

    p.insert("grant_type".into(), Secret::new("password_credentials"));
    p.insert("client_authentication".into(), Secret::new("body"));
    p.insert("username".into(), Secret::new("ann"));
    p.insert("password".into(), Secret::new("p&w"));
    token(&p, &never).await.unwrap();
    let seen = s.last();
    let sent = form(&seen.text());
    assert_eq!(seen.header("authorization"), None);
    for (name, value) in [
        ("grant_type", "password"),
        ("username", "ann"),
        ("password", "p&w"),
        ("client_id", "me:1"),
        ("client_secret", "s+cr/t"),
    ] {
        assert_eq!(sent[name], value);
    }
    p.insert("grant_type".into(), Secret::new("implicit"));
    assert_eq!(
        token(&p, &never).await.unwrap_err().code,
        ErrorCode::Unsupported
    );
}

#[tokio::test]
async fn refresh_keeps_the_old_token() {
    let s = serve(|_| answer("200 OK", &[], "access_token=new&expires_in=60")).await;
    let p = params(&[
        ("accessTokenUrl", &s.url("/t")),
        ("clientId", "c"),
        ("refreshToken", "old-one"),
    ]);
    let engine = Engine::new().unwrap();
    let got = oauth2::refresh(&engine, &p, &options(), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        (got.access.expose(), got.refresh.unwrap().expose()),
        ("new", "old-one")
    );
    let sent = form(&s.last().text());
    assert_eq!(
        (
            sent["grant_type"].as_str(),
            sent["refresh_token"].as_str(),
            sent["client_id"].as_str()
        ),
        ("refresh_token", "old-one", "c")
    );
}

#[tokio::test]
async fn errors_do_not_show_secrets() {
    let s = serve(|r| match r.path() {
        "/moved" => answer("307 T", &[("Location", "/token")], ""),
        "/html" => answer("500 No", &[], "<p>no"),
        _ => answer(
            "400 Bad",
            &[JSON],
            r#"{"error":"invalid_client","error_description":"bad secret s3cr3t-value"}"#,
        ),
    })
    .await;
    for (path, code) in [
        ("/token", ErrorCode::AuthFailed),
        ("/html", ErrorCode::Network),
        ("/moved", ErrorCode::Network),
    ] {
        let p = params(&[
            ("grant_type", "client_credentials"),
            ("accessTokenUrl", &s.url(path)),
            ("clientId", "c"),
            ("clientSecret", "s3cr3t-value"),
        ]);
        let error = token(&p, &never).await.unwrap_err();
        assert_eq!(error.code, code, "{error:?}");
        assert!(!format!("{error:?}").contains("s3cr3t"), "{error:?}");
    }
    // The redirect was not followed with the secret.
    assert_eq!(s.requests().len(), 3);
}

/// Follows the redirect of the authorization, after some that are not it.
fn browser(
    seen: Arc<Mutex<HashMap<String, String>>>,
    answer: &'static str,
) -> impl Fn(&str) -> Result<()> + Send + Sync {
    move |url: &str| {
        let query = form(url.split_once('?').unwrap().1);
        *seen.lock().unwrap() = query.clone();
        tokio::spawn(async move {
            let back = url::Url::parse(&query["redirect_uri"]).unwrap();
            let address = format!("127.0.0.1:{}", back.port().unwrap());
            // One that says nothing must not hold the others.
            let _idle = TcpStream::connect(&address).await.unwrap();
            for path in [
                "/favicon.ico".to_owned(),
                format!("{}?code=evil&state=no", back.path()),
                format!("{}?{answer}&state={}", back.path(), query["state"]),
            ] {
                let mut stream = TcpStream::connect(&address).await.unwrap();
                stream
                    .write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
                    .await
                    .unwrap();
                let mut page = String::new();
                stream.read_to_string(&mut page).await.unwrap();
                assert_eq!(
                    page.starts_with("HTTP/1.1 200"),
                    path.contains(answer),
                    "{page}"
                );
            }
        });
        Ok(())
    }
}

#[tokio::test]
async fn authorization_code_with_pkce() {
    use base64::Engine as _;
    use sha2::Digest as _;
    let s = serve(|_| granted()).await;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let fixed = format!("http://localhost:{port}/back/here");
    for redirect in ["", &fixed] {
        let seen = Arc::<Mutex<HashMap<String, String>>>::default();
        let p = params(&[
            ("grant_type", "authorization_code_with_pkce"),
            ("authUrl", "https://login.example/authorize?tenant=1"),
            ("accessTokenUrl", &s.url("/token")),
            ("clientId", "app"),
            ("scope", "openid"),
            ("redirect_uri", redirect),
        ]);
        let got = token(&p, &browser(seen.clone(), "code=good%2Bone"))
            .await
            .unwrap();
        assert_eq!(got.access.expose(), "tok-1");
        let asked = seen.lock().unwrap().clone();
        let sent = form(&s.last().text());
        assert_eq!(
            (
                asked["tenant"].as_str(),
                asked["code_challenge_method"].as_str()
            ),
            ("1", "S256")
        );
        assert_eq!(
            (sent["code"].as_str(), &sent["redirect_uri"]),
            ("good+one", &asked["redirect_uri"])
        );
        let hash = sha2::Sha256::digest(&sent["code_verifier"]);
        assert_eq!(
            asked["code_challenge"],
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hash)
        );
        assert!(sent["code_verifier"].len() >= 43);
        if !redirect.is_empty() {
            assert_eq!(asked["redirect_uri"], redirect);
        }
    }
    let p = params(&[
        ("authUrl", "https://login.example/a"),
        ("accessTokenUrl", &s.url("/token")),
    ]);
    let error = token(
        &p,
        &browser(Arc::default(), "error=access_denied&error_description=no"),
    )
    .await
    .unwrap_err();
    assert_eq!(
        (error.code, error.detail.as_deref()),
        (ErrorCode::AuthFailed, Some("no"))
    );
    let p = params(&[
        ("authUrl", "https://login.example/a"),
        ("redirect_uri", "https://oauth.pstmn.io/v1/callback"),
    ]);
    assert_eq!(
        token(&p, &never).await.unwrap_err().code,
        ErrorCode::InvalidInput
    );

    // Given up while the browser is open.
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let p = params(&[("authUrl", "https://login.example/a")]);
    let open = move |_: &str| {
        stop.cancel();
        Ok(())
    };
    let engine = Engine::new().unwrap();
    let error = oauth2::token(&engine, &p, &options(), &open, &|_| {}, &cancel)
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Cancelled);
}

#[tokio::test]
async fn device_code() {
    let count = AtomicUsize::new(0);
    let s = serve(move |r| {
        if r.path() == "/device" {
            let uri = if r.text().contains("evil") { "file:///c:/x.exe" } else { "https://e.x/d" };
            return answer("200 OK", &[JSON], format!(r#"{{"device_code":"dev","user_code":"AB-CD","verification_uri":"{uri}","expires_in":60,"interval":1}}"#));
        }
        match count.fetch_add(1, Ordering::Relaxed) {
            0 => answer("400 B", &[JSON], r#"{"error":"authorization_pending"}"#),
            _ => granted(),
        }
    })
    .await;
    let engine = Engine::new().unwrap();
    let steps = Mutex::new(Vec::new());
    let mut p = params(&[
        ("grant_type", "device_code"),
        ("deviceAuthUrl", &s.url("/device")),
        ("accessTokenUrl", &s.url("/token")),
        ("clientId", "tv"),
    ]);
    let open = |url: &str| {
        steps.lock().unwrap().push(url.to_owned());
        Ok(())
    };
    let on_code = |code: &DeviceCode| steps.lock().unwrap().push(code.user_code.clone());
    let cancel = CancellationToken::new();
    let options = options();
    let work = oauth2::token(&engine, &p, &options, &open, &on_code, &cancel);
    let got = tokio::time::timeout(Duration::from_secs(10), work)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got.access.expose(), "tok-1");
    assert_eq!(*steps.lock().unwrap(), ["AB-CD", "https://e.x/d"]);
    let sent = form(&s.last().text());
    assert_eq!(
        (sent["device_code"].as_str(), sent["client_id"].as_str()),
        ("dev", "tv")
    );
    p.insert("clientId".into(), Secret::new("evil"));
    assert!(
        oauth2::token(&engine, &p, &options, &never, &|_| {}, &cancel)
            .await
            .is_err()
    );
}
