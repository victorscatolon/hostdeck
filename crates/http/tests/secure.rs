//! TLS, proxies and authentication that needs more than one message.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::certs::{Authority, self_signed, server};
use common::proxy::proxy;
use common::*;
use portopus_core::api::{ApiAuthKind, ApiClientCert, ApiHttpVersion, ApiPhase};
use portopus_core::{ErrorCode, Secret};
use portopus_http::{Body, ClientCert, Engine, Proxy};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

fn engine() -> Engine {
    Engine::new().unwrap()
}

#[tokio::test]
async fn an_unknown_certificate_is_approved_by_fingerprint() {
    let first = serve_with(Some(server(&self_signed("other.test"), &[], None)), |_| {
        ok("hi")
    })
    .await;
    let engine = engine();
    let failure = send(&engine, get(first.url("/?k=secret")))
        .await
        .failure
        .unwrap();
    assert_eq!(failure.phase, ApiPhase::Tls);
    assert_eq!(
        failure.error.as_ref().unwrap().code,
        ErrorCode::HostKeyUnknown
    );
    assert_eq!(failure.address, Some(first.address()));
    let cert = failure.certificate.unwrap();
    assert_eq!(cert.names, ["other.test"]);
    assert!(cert.not_after > cert.not_before);
    assert!(first.requests().is_empty(), "nothing was sent");

    let mut r = get(first.url("/"));
    r.options.trusted = [(first.address(), cert.fingerprint.clone())].into();
    let tls = send_ok(&engine, r.clone())
        .await
        .response
        .unwrap()
        .tls
        .unwrap();
    assert!(tls.pinned);
    assert_eq!(tls.protocol, "TLS 1.3");
    assert_eq!(tls.chain[0].fingerprint, cert.fingerprint);
    // An open connection does not outlive the approval.
    r.options.trusted.clear();
    assert!(send(&engine, r.clone()).await.failure.is_some());
    // Another certificate in the same address.
    r.options.trusted = [(first.address(), "SHA256:00".into())].into();
    let failure = send(&engine, r).await.failure.unwrap();
    assert_eq!(failure.error.unwrap().code, ErrorCode::HostKeyChanged);
    assert!(failure.certificate.is_some());
}

#[tokio::test]
async fn private_authority_and_http2() {
    let ca = Authority::new("Test CA");
    let leaf = ca.sign("127.0.0.1");
    let port = h2::serve(Some(server(&leaf, &[b"h2", b"http/1.1"], None))).await;
    let engine = engine();
    let mut r = get(format!("https://127.0.0.1:{port}/a"));
    r.options.ca_pem = ca.pem.clone();
    let out = send_ok(&engine, r.clone()).await;
    let response = out.response.unwrap();
    assert_eq!(response.protocol, "HTTP/2");
    assert!(response.timings.tls.is_some());
    let tls = response.tls.unwrap();
    assert!(!tls.pinned);
    assert!(tls.chain[0].issuer.contains("Test CA"));
    r.options.ca_pem = "nonsense".into();
    let error = send(&engine, r).await.failure.unwrap().error.unwrap();
    assert_eq!(error.code, ErrorCode::InvalidInput);

    let old = serve_with(Some(server(&leaf, &[b"http/1.1"], None)), |_| ok("old")).await;
    let mut r = get(old.url("/"));
    r.options.ca_pem = ca.pem.clone();
    assert_eq!(
        send_ok(&engine, r.clone()).await.response.unwrap().protocol,
        "HTTP/1.1"
    );
    r.options.http_version = ApiHttpVersion::Http2;
    assert_eq!(send(&engine, r).await.failure.unwrap().phase, ApiPhase::Tls);
}

#[tokio::test]
async fn a_name_that_does_not_match_is_refused() {
    let ca = Authority::new("Test CA");
    let s = serve_with(Some(server(&ca.sign("else.test"), &[], None)), |_| ok("")).await;
    let mut r = get(s.url("/"));
    r.options.ca_pem = ca.pem.clone();
    let error = send(&engine(), r).await.failure.unwrap().error.unwrap();
    assert_eq!(error.detail.as_deref(), Some("it is for another name"));
}

#[tokio::test]
async fn client_certificates() {
    use p12_keystore::{Certificate, KeyStore, KeyStoreEntry, PrivateKey, PrivateKeyChain};
    use pkcs8::EncodePrivateKey as _;
    let ca = Authority::new("Test CA");
    let s = serve_with(Some(server(&ca.sign("127.0.0.1"), &[], Some(&ca))), |_| {
        ok("known")
    })
    .await;
    let own = ca.sign("client.test");
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, data: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, data).unwrap();
        Some(path.to_string_lossy().into_owned())
    };
    let cert_path = write("c.pem", own.cert_pem.as_bytes());
    let plain = write("k.pem", own.key.serialize_pem().as_bytes());
    let secret =
        <p256::SecretKey as pkcs8::DecodePrivateKey>::from_pkcs8_der(&own.key.serialize_der())
            .unwrap();
    let closed = secret.to_pkcs8_der().unwrap().as_bytes().to_vec();
    let closed = encrypt(&closed, "pass-phrase");
    let closed = write("e.pem", closed.as_bytes());
    let mut store = KeyStore::new();
    store.add_entry(
        "me",
        KeyStoreEntry::PrivateKeyChain(PrivateKeyChain::new(
            vec![1u8],
            PrivateKey::from_der(&own.key.serialize_der()).unwrap(),
            [Certificate::from_der(&own.cert).unwrap()],
        )),
    );
    let pfx = write("c.pfx", &store.writer("pass-phrase").write().unwrap());

    let base = ApiClientCert {
        host: "127.0.0.1".into(),
        ..ApiClientCert::default()
    };
    let pem = |key_path: &Option<String>| ApiClientCert {
        cert_path: cert_path.clone(),
        key_path: key_path.clone(),
        ..base.clone()
    };
    let bundle = ApiClientCert {
        pfx_path: pfx,
        ..base.clone()
    };
    let engine = engine();
    for (cert, passphrase, code) in [
        (pem(&plain), None, None),
        (pem(&closed), Some("pass-phrase"), None),
        (pem(&closed), None, Some(ErrorCode::WrongPassword)),
        (pem(&closed), Some("wrong"), Some(ErrorCode::WrongPassword)),
        (bundle.clone(), Some("pass-phrase"), None),
        (
            bundle.clone(),
            Some("wrong"),
            Some(ErrorCode::WrongPassword),
        ),
        (
            ApiClientCert {
                host: "example.com".into(),
                ..pem(&plain)
            },
            None,
            Some(ErrorCode::Network),
        ),
    ] {
        let mut r = get(s.url("/"));
        r.options.ca_pem = ca.pem.clone();
        r.options.client_certs = vec![ClientCert {
            cert,
            passphrase: passphrase.map(Secret::new),
        }];
        let out = send(&engine, r).await;
        assert_eq!(
            out.failure.clone().map(|f| f.error.unwrap().code),
            code,
            "{:?}",
            out.failure
        );
        if code.is_none() {
            assert_eq!(text(&out), "known");
        }
    }
}

fn encrypt(der: &[u8], password: &str) -> String {
    let key = pkcs8::PrivateKeyInfoRef::try_from(der).unwrap();
    let params =
        pkcs8::pkcs5::pbes2::Parameters::generate_pbkdf2_sha256_aes256cbc(1000, &[7; 8], [9; 16])
            .unwrap();
    let document = key.encrypt_with_params(params, password).unwrap();
    document
        .to_pem("ENCRYPTED PRIVATE KEY", pkcs8::LineEnding::LF)
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn proxies() {
    let ca = Authority::new("Test CA");
    let plain = serve(|_| ok("plain")).await;
    let secure = serve_with(Some(server(&ca.sign("inside.test"), &[], None)), |_| {
        ok("secure")
    })
    .await;
    let (http, http_log) = proxy(None).await;
    let (https, _) = proxy(Some(server(&ca.sign("127.0.0.1"), &[], None))).await;
    let to_plain = format!("http://inside.test:{}/x?y", plain.port);
    let to_secure = format!("https://inside.test:{}/", secure.port);
    let engine = engine();
    for (proxy, url, body) in [
        (
            format!("http://u:pw@127.0.0.1:{http}"),
            &to_plain,
            "proxied",
        ),
        (
            format!("http://u:pw@127.0.0.1:{http}"),
            &to_secure,
            "secure",
        ),
        (
            format!("https://u:pw@127.0.0.1:{https}"),
            &to_secure,
            "secure",
        ),
        (
            format!("socks5://u:pw@127.0.0.1:{http}"),
            &to_plain,
            "plain",
        ),
        (
            format!("socks5h://u:pw@127.0.0.1:{http}"),
            &to_secure,
            "secure",
        ),
    ] {
        let mut r = get(url.clone());
        r.options.ca_pem = ca.pem.clone();
        r.options.proxy = Proxy::Url(Secret::new(proxy.clone()));
        let out = send_ok(&engine, r).await;
        assert_eq!(text(&out), body, "{proxy} {url}");
        assert!(!format!("{:?}", out.sent).contains("dTpwdw"));
    }
    let first = http_log.lock().unwrap()[0].clone();
    assert!(
        first.starts_with(&format!("GET {to_plain} HTTP/1.1\r\n")),
        "{first}"
    );
    // The server never sees the password of the proxy.
    assert!(!format!("{:?}", secure.requests()).contains("Proxy-"));

    for (proxy, code) in [
        (format!("http://127.0.0.1:{http}"), ErrorCode::AuthFailed),
        (format!("socks5://127.0.0.1:{http}"), ErrorCode::AuthFailed),
        (
            format!("socks5://u:no@127.0.0.1:{http}"),
            ErrorCode::AuthFailed,
        ),
        ("ftp://u:hidden@x".to_owned(), ErrorCode::Unsupported),
    ] {
        let mut r = get(to_secure.clone());
        r.options.proxy = Proxy::Url(Secret::new(proxy));
        let error = send(&engine, r).await.failure.unwrap().error.unwrap();
        assert_eq!(error.code, code);
        assert!(!format!("{error:?}").contains("hidden"));
    }
}

#[tokio::test]
async fn digest() {
    use md5::{Digest, Md5};
    let count = AtomicUsize::new(0);
    let s = serve(move |r| {
        let nonce = format!("n{}", count.load(Ordering::Relaxed) / 3);
        let ask = |stale: &str| {
            let value = format!(
                "Digest realm=\"r\", nonce=\"{nonce}\", qop=\"auth-int\", algorithm=MD5-sess{stale}"
            );
            answer(
                "401 No",
                &[
                    ("WWW-Authenticate", "Basic realm=\"b\""),
                    ("WWW-Authenticate", &value),
                ],
                "no",
            )
        };
        let Some(value) = r.header("authorization") else {
            return ask("");
        };
        let field = |name: &str| {
            let rest = value.split_once(&format!(" {name}=")).unwrap().1;
            rest.split(',').next().unwrap().trim_matches('"').to_owned()
        };
        if field("nonce") != nonce {
            return ask(", stale=true");
        }
        let hash = |text: String| {
            Md5::digest(text)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let body = Md5::digest(&r.body)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let a1 = hash(format!(
            "{}:{nonce}:{}",
            hash("u:r:pw-digest".into()),
            field("cnonce")
        ));
        let a2 = hash(format!("{}:{}:{body}", r.method(), r.path()));
        let good = hash(format!(
            "{a1}:{nonce}:{}:{}:auth-int:{a2}",
            field("nc"),
            field("cnonce")
        ));
        if field("response") != good {
            return ask("");
        }
        count.fetch_add(1, Ordering::Relaxed);
        ok(&field("nc"))
    })
    .await;
    let engine = engine();
    let mut r = request("POST", s.url("/d?x=1"));
    r.body = Body::Bytes(b"data".to_vec());
    r.auth = auth(
        ApiAuthKind::Digest,
        &[("username", "u"), ("password", "pw-digest")],
    );
    let mut counts = Vec::new();
    for _ in 0..4 {
        let out = send_ok(&engine, r.clone()).await;
        assert!(!format!("{:?}", out.sent).contains("response="));
        counts.push(text(&out));
    }
    assert_eq!(counts, ["00000001", "00000002", "00000003", "00000001"]);
    // One challenge at first and one when the nonce expired.
    assert_eq!(s.requests().len(), 6);
    r.auth = auth(
        ApiAuthKind::Digest,
        &[("username", "u"), ("password", "wrong")],
    );
    let out = send_ok(&engine, r).await;
    assert_eq!(out.response.unwrap().status, 401);
    assert_eq!(s.requests().len(), 8);
}

#[tokio::test]
async fn ntlm_uses_one_connection() {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    let known = Mutex::new(Vec::new());
    let s = serve(move |r| {
        let mut known = known.lock().unwrap();
        if known.contains(&r.conn) {
            return ok("again");
        }
        let Some(value) = r.header("authorization") else {
            return answer(
                "401 No",
                &[
                    ("WWW-Authenticate", "Negotiate"),
                    ("WWW-Authenticate", "NTLM"),
                ],
                "no",
            );
        };
        let message = STANDARD
            .decode(value.strip_prefix("NTLM ").unwrap())
            .unwrap();
        if message[8] == 1 {
            assert!(r.body.is_empty());
            let mut challenge = b"NTLMSSP\0\x02\0\0\0\0\0\0\0\x30\0\0\0".to_vec();
            challenge.extend(0xa088_8205u32.to_le_bytes());
            challenge.extend([1, 2, 3, 4, 5, 6, 7, 8]);
            challenge.extend([0; 8]);
            challenge.extend([4, 0, 4, 0, 48, 0, 0, 0, 0, 0, 0, 0]);
            let value = format!("NTLM {}", STANDARD.encode(challenge));
            return answer("401 No", &[("WWW-Authenticate", &value)], "go on");
        }
        assert_eq!(message[8], 3);
        known.push(r.conn);
        ok(&r.text())
    })
    .await;
    let mut r = request("POST", s.url("/"));
    r.body = Body::Bytes(b"data".to_vec());
    r.auth = auth(
        ApiAuthKind::Ntlm,
        &[("username", "D\\u"), ("password", "pw-ntlm")],
    );
    let engine = engine();
    let out = send_ok(&engine, r.clone()).await;
    assert_eq!(text(&out), "data");
    let shown = out
        .sent
        .headers
        .iter()
        .find(|h| h.name == "Authorization")
        .unwrap();
    assert_eq!(shown.value, "NTLM ***");
    assert_eq!(text(&send_ok(&engine, r.clone()).await), "again");
    assert!(s.requests().iter().all(|r| r.conn == 0));
    // Another user does not inherit the connection.
    r.auth = auth(
        ApiAuthKind::Ntlm,
        &[("username", "D\\other"), ("password", "x")],
    );
    send_ok(&engine, r).await;
    assert_eq!(s.last().conn, 1);
}

#[tokio::test]
async fn signed_tokens_are_valid() {
    use tokio_rustls::rustls::pki_types::pem::PemObject;
    let s = serve(|r| ok(r.header("authorization").unwrap_or_default())).await;
    let engine = engine();
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let rsa = <rsa::PrivateKey as rsa::Generate>::generate();
    let rsa_pem =
        rsa::pkcs8::EncodePrivateKey::to_pkcs8_pem(&rsa, rsa::pkcs8::LineEnding::LF).unwrap();
    // The key also has to be readable as PEM by the TLS library.
    tokio_rustls::rustls::pki_types::PrivateKeyDer::from_pem_slice(rsa_pem.as_bytes()).unwrap();
    let jwt = |algorithm: &str, name: &str, key: &str| {
        auth(
            ApiAuthKind::Jwt,
            &[
                ("algorithm", algorithm),
                (name, key),
                (
                    "payload",
                    "{\"sub\":\"1234567890\",\"name\":\"John Doe\",\"iat\":1516239022}",
                ),
            ],
        )
    };
    // The example of jwt.io.
    let mut r = get(s.url("/"));
    r.auth = jwt("HS256", "secret", "your-256-bit-secret");
    assert_eq!(
        text(&send_ok(&engine, r).await),
        "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4gRG9lIiwiaWF0IjoxNTE2MjM5MDIyfQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"
    );
    let rsa_public = rsa::pkcs1::EncodeRsaPublicKey::to_pkcs1_der(&rsa.to_public_key()).unwrap();
    use ring::signature as sig;
    for (algorithm, pem, public, check) in [
        (
            "ES256",
            key.serialize_pem(),
            key.public_key_raw(),
            &sig::ECDSA_P256_SHA256_FIXED as &dyn sig::VerificationAlgorithm,
        ),
        (
            "RS256",
            rsa_pem.to_string(),
            rsa_public.as_bytes(),
            &sig::RSA_PKCS1_2048_8192_SHA256,
        ),
        (
            "PS512",
            rsa_pem.to_string(),
            rsa_public.as_bytes(),
            &sig::RSA_PSS_2048_8192_SHA512,
        ),
    ] {
        use base64::Engine as _;
        let mut r = get(s.url("/"));
        r.auth = jwt(algorithm, "privateKey", &pem);
        let value = text(&send_ok(&engine, r).await);
        let token = value.strip_prefix("Bearer ").unwrap();
        let (signed, signature) = token.rsplit_once('.').unwrap();
        let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(signature)
            .unwrap();
        sig::UnparsedPublicKey::new(check, public)
            .verify(signed.as_bytes(), &signature)
            .unwrap();
    }
    let mut r = get(s.url("/"));
    r.auth = jwt("ES384", "privateKey", &key.serialize_pem());
    assert_eq!(
        send(&engine, r).await.failure.unwrap().phase,
        ApiPhase::Preparing
    );
}
