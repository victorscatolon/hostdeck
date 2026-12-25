//! An address checked from this computer, or from a host: up or down, how long it takes and how many
//! days the certificate still has.
use crate::host::history::{History, now_ms};
use crate::http::{Answer, Auth, Http, HttpOptions};
use crate::source::unsupported;
use crate::{SourceConfig, TelemetrySource};
use async_trait::async_trait;
use hostdeck_core::observe::*;
use hostdeck_core::ssh::{BoxStream, SshChannels};
use hostdeck_core::{Error, ErrorCode, Result};
use reqwest::Method;
use reqwest::header::HeaderMap;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};
use time::{Date, Month, OffsetDateTime, Time};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use url::Url;

const PRESETS: [&str; 3] = ["status", "responseTime", "certificateDays"];
/// Presets asked together share the check.
const FRESH: Duration = Duration::from_secs(3);
/// Slower than this counts as down.
const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_CHECKS: usize = 10_000;
const DAY_MS: f64 = 86_400_000.0;

struct Check {
    /// Of the answer; `None` without one.
    code: Option<u16>,
    millis: Option<f64>,
    /// Why there was no answer.
    reason: String,
}

impl Check {
    fn up(&self) -> bool {
        self.code.is_some_and(|c| c < 400)
    }

    fn describe(&self) -> String {
        match self.code {
            Some(code) if self.up() => format!("HTTP {code}"),
            Some(code) => format!("HTTP {code} (down)"),
            None => format!("down: {}", self.reason),
        }
    }
}

struct Kept<T> {
    at: Option<Instant>,
    history: History<T>,
}

impl<T> Kept<T> {
    fn new() -> Mutex<Self> {
        Mutex::new(Self {
            at: None,
            history: History::new(MAX_CHECKS),
        })
    }

    fn is_fresh(&self) -> bool {
        self.at.is_some_and(|at| at.elapsed() < FRESH)
    }

    fn push(&mut self, item: T) {
        self.history.push(now_ms(), item);
        self.at = Some(Instant::now());
    }
}

pub struct HttpCheck {
    http: Http,
    url: Url,
    channels: Option<Arc<dyn SshChannels>>,
    /// The server does not answer HEAD as it answers GET.
    needs_get: AtomicBool,
    checks: Mutex<Kept<Check>>,
    /// Days left; `None` when the server did not show a certificate.
    certificates: Mutex<Kept<Option<f64>>>,
}

impl HttpCheck {
    pub fn new(config: SourceConfig) -> Result<Self> {
        let url =
            Url::parse(config.source.url.trim()).map_err(|_| Error::invalid("invalid address"))?;
        // `Http` takes a folder, and this is the address of a page.
        let mut root = url.clone();
        if !root.cannot_be_a_base() {
            root.set_path("/");
        }
        root.set_query(None);
        root.set_fragment(None);
        let auth = Auth::from_source(&config.source.username, config.secret.clone());
        Ok(Self {
            http: Http::new(HttpOptions::from_config(&config, root, auth))?,
            url,
            channels: config.channels,
            needs_get: AtomicBool::new(false),
            checks: Kept::new(),
            certificates: Kept::new(),
        })
    }

    async fn request(&self, method: Method) -> Result<Answer> {
        // The dot keeps a colon in the first part from looking like a scheme.
        let mut path = format!("./{}", self.url.path().trim_start_matches('/'));
        if let Some(query) = self.url.query() {
            path = format!("{path}?{query}");
        }
        let mut headers = HeaderMap::new();
        headers.insert("accept", reqwest::header::HeaderValue::from_static("*/*"));
        self.http
            .send(method, &path, &[], headers, Vec::new())
            .await
    }

    async fn check(&self) -> Result<Check> {
        let work = async {
            if !self.needs_get.load(Ordering::Relaxed) {
                let start = Instant::now();
                let answer = self.request(Method::HEAD).await?;
                if answer.status.as_u16() < 400 {
                    return Ok((answer, start));
                }
            }
            let start = Instant::now();
            let answer = self.request(Method::GET).await?;
            // Only when GET does better, so that a site that is back returns to the lighter one.
            self.needs_get
                .store(answer.status.as_u16() < 400, Ordering::Relaxed);
            Ok((answer, start))
        };
        let outcome = tokio::time::timeout(TIMEOUT, work)
            .await
            .unwrap_or_else(|_| Err(slow()));
        match outcome {
            Ok((answer, start)) => Ok(Check {
                code: Some(answer.status.as_u16()),
                millis: Some(start.elapsed().as_secs_f64() * 1000.0),
                reason: String::new(),
            }),
            Err(e) => Ok(Check {
                code: None,
                millis: None,
                reason: self.down(e).await?.message,
            }),
        }
    }

    /// Tells the site being down from not being able to look at it.
    async fn down(&self, e: Error) -> Result<Error> {
        if !matches!(
            e.code,
            ErrorCode::Network | ErrorCode::Timeout | ErrorCode::Io
        ) {
            return Err(e);
        }
        if let Some(channels) = &self.channels {
            // Without the SSH connection nothing is known about the site.
            channels.exec("true").await?;
        }
        Ok(e)
    }

    async fn certificate_days(&self) -> Result<Option<f64>> {
        let days = tokio::time::timeout(TIMEOUT, self.certificate())
            .await
            .unwrap_or_else(|_| Err(slow()));
        match days {
            Ok(days) => Ok(days),
            Err(e) => self.down(e).await.map(|_| None),
        }
    }

    /// A connection of its own, closed after the handshake: no request and no token go through it,
    /// so it does not matter that the certificate is not trusted.
    async fn certificate(&self) -> Result<Option<f64>> {
        let host = self.url.host_str().unwrap_or_default();
        let host = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned();
        let port = self.url.port_or_known_default().unwrap_or(443);
        let stream: BoxStream = match &self.channels {
            Some(channels) => channels.open_tcp(&host, port).await?,
            None => Box::new(TcpStream::connect((host.as_str(), port)).await?),
        };
        let name = ServerName::try_from(host).map_err(|_| Error::invalid("invalid address"))?;
        let seen = Arc::new(Seen::default());
        let config = rustls::ClientConfig::builder_with_provider(seen.provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|_| Error::internal("the TLS configuration could not be created"))?
            .dangerous()
            .with_custom_certificate_verifier(seen.clone())
            .with_no_client_auth();
        // The certificate arrives even if the server then asks for one of the client and refuses.
        let _ = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(name, stream)
            .await;
        let certificate = seen
            .certificate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let end = certificate.as_deref().and_then(not_after);
        Ok(end.map(|end| {
            let left = end.unix_timestamp() as f64 * 1000.0 - now_ms() as f64;
            (left / DAY_MS).floor()
        }))
    }
}

fn slow() -> Error {
    Error::new(ErrorCode::Timeout, "the address took too long to answer")
}

/// Accepts any certificate, only to look at it.
#[derive(Debug)]
struct Seen {
    provider: Arc<CryptoProvider>,
    certificate: std::sync::Mutex<Option<CertificateDer<'static>>>,
}

impl Default for Seen {
    fn default() -> Self {
        Self {
            #[allow(deprecated)]
            provider: Arc::new(rustls::crypto::ring::default_provider()),
            certificate: std::sync::Mutex::default(),
        }
    }
}

impl ServerCertVerifier for Seen {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        *self
            .certificate
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(certificate.clone().into_owned());
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// First DER element: tag, content and what comes after.
fn element(der: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = der.split_first()?;
    let (&first, mut rest) = rest.split_first()?;
    let mut length = usize::from(first);
    if first & 0x80 != 0 {
        let count = usize::from(first & 0x7f);
        if count == 0 || count > 4 {
            return None;
        }
        let (bytes, after) = rest.split_at_checked(count)?;
        length = bytes.iter().fold(0, |n, b| (n << 8) | usize::from(*b));
        rest = after;
    }
    let (content, after) = rest.split_at_checked(length)?;
    Some((tag, content, after))
}

/// `Certificate { tbsCertificate { [0] version, serial, signature, issuer, validity { .., notAfter }`.
fn not_after(der: &[u8]) -> Option<OffsetDateTime> {
    let (_, certificate, _) = element(der)?;
    let (_, mut fields, _) = element(certificate)?;
    let (tag, _, after) = element(fields)?;
    if tag == 0xa0 {
        fields = after;
    }
    for _ in 0..3 {
        fields = element(fields)?.2;
    }
    let (_, validity, _) = element(fields)?;
    let (tag, text, _) = element(element(validity)?.2)?;
    let text = std::str::from_utf8(text).ok()?.strip_suffix('Z')?;
    let (year, rest) = match tag {
        // UTCTime has two digits: 1950 to 2049.
        0x17 => {
            let (year, rest) = text.split_at_checked(2)?;
            let year: i32 = year.parse().ok()?;
            (if year < 50 { 2000 + year } else { 1900 + year }, rest)
        }
        0x18 => {
            let (year, rest) = text.split_at_checked(4)?;
            (year.parse().ok()?, rest)
        }
        _ => return None,
    };
    let part = |i: usize| rest.get(i * 2..i * 2 + 2)?.parse::<u8>().ok();
    let date = Date::from_calendar_date(year, Month::try_from(part(0)?).ok()?, part(1)?).ok()?;
    let time = Time::from_hms(part(2)?, part(3)?, part(4)?).ok()?;
    Some(date.with_time(time).assume_utc())
}

#[async_trait]
impl TelemetrySource for HttpCheck {
    /// Saving the check of a site that is down now is fine.
    async fn test(&self) -> Result<SourceInfo> {
        Ok(SourceInfo {
            description: self.check().await?.describe(),
        })
    }

    async fn query(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
        _limit: u32,
    ) -> Result<QueryResult> {
        if query.signal != Signal::Metrics || !query.expression.trim().is_empty() {
            return Err(unsupported());
        }
        let preset = query.preset.as_str();
        let series = match preset {
            "status" | "responseTime" => {
                let mut kept = self.checks.lock().await;
                if !kept.is_fresh() {
                    let check = self.check().await?;
                    kept.push(check);
                }
                let history = &kept.history;
                if preset == "responseTime" {
                    history.series(preset, Unit::Milliseconds, range, max_points, |c| c.millis)
                } else {
                    let up = |c: &Check| Some(f64::from(u8::from(c.up())));
                    let mut series = history.series(preset, Unit::None, range, max_points, up);
                    if let Some(last) = history.last() {
                        let (label, value) = match last.code {
                            Some(code) => ("code", code.to_string()),
                            None => ("reason", last.reason.clone()),
                        };
                        series.labels.insert(label.into(), value);
                    }
                    series
                }
            }
            "certificateDays" => {
                if self.url.scheme() != "https" {
                    return Err(Error::new(
                        ErrorCode::Unsupported,
                        "only an https address has a certificate",
                    ));
                }
                let mut kept = self.certificates.lock().await;
                if !kept.is_fresh() {
                    let days = self.certificate_days().await?;
                    kept.push(days);
                }
                kept.history
                    .series(preset, Unit::Days, range, max_points, |days| *days)
            }
            _ => return Err(Error::invalid("the widget has no query")),
        };
        Ok(QueryResult::Series {
            series: vec![series],
        })
    }

    async fn catalog(&self, request: &CatalogRequest) -> Result<Vec<CatalogItem>> {
        if request.kind != CatalogKind::Presets {
            return Ok(Vec::new());
        }
        Ok(PRESETS
            .iter()
            .map(|id| CatalogItem {
                id: (*id).to_owned(),
                signal: Some(Signal::Metrics),
                ..CatalogItem::default()
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{DirectChannels, Server};
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use rustls::pki_types::PrivateKeyDer;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    /// Made for this test, self-signed for localhost: one ended in 2021, the other ends in 2099.
    const KEY: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgBwvQiXUM867hS319kEYeDmJ5qJqbww0JXVLScoNISiihRANCAAQ1YDD/oyrhLqfdWIR/ELrboQtU6vDGoXM3qKd6rorJFHVGOQZr6NtlTBnr7A96hHoUBIeMbqLpc/CrUZh0TWqG";
    const EXPIRED: &str = "MIIBfTCCASOgAwIBAgIUGvWraJ0EePWkxJiFa5GC77EY5CEwCgYIKoZIzj0EAwIwFDESMBAGA1UEAwwJbG9jYWxob3N0MB4XDTIwMDEwMTAwMDAwMFoXDTIxMDEwMTAwMDAwMFowFDESMBAGA1UEAwwJbG9jYWxob3N0MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAENWAw/6Mq4S6n3ViEfxC626ELVOrwxqFzN6ineq6KyRR1RjkGa+jbZUwZ6+wPeoR6FASHjG6i6XPwq1GYdE1qhqNTMFEwHQYDVR0OBBYEFMyFb/7MAzsOXFfjg+VTKBRJSENWMB8GA1UdIwQYMBaAFMyFb/7MAzsOXFfjg+VTKBRJSENWMA8GA1UdEwEB/wQFMAMBAf8wCgYIKoZIzj0EAwIDSAAwRQIgQRt8yGr3T/9jKEgO7xW26Qa4e/z8rCyN5+tsDANotowCIQC7B0nYeCw/rjI1i4Gk8bTJDH8FgQptf7p8TzwhdYRP+Q==";
    const VALID: &str = "MIIBfzCCASWgAwIBAgIUWtjL0+hIMZuU6oisAV60LCpUmUkwCgYIKoZIzj0EAwIwFDESMBAGA1UEAwwJbG9jYWxob3N0MCAXDTIwMDEwMTAwMDAwMFoYDzIwOTkxMjMxMjM1OTU5WjAUMRIwEAYDVQQDDAlsb2NhbGhvc3QwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAAQ1YDD/oyrhLqfdWIR/ELrboQtU6vDGoXM3qKd6rorJFHVGOQZr6NtlTBnr7A96hHoUBIeMbqLpc/CrUZh0TWqGo1MwUTAdBgNVHQ4EFgQUzIVv/swDOw5cV+OD5VMoFElIQ1YwHwYDVR0jBBgwFoAUzIVv/swDOw5cV+OD5VMoFElIQ1YwDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNIADBFAiEA/ZmJzS2XuILliJ4S7tskpI3RaRVMcr1s3fwD8zIjK2oCIBa10tFuVOUCZVXi4XeFf7Ra5LRxpqWx9zBvFvsYQLVL";

    fn decode(text: &str) -> Vec<u8> {
        STANDARD.decode(text).unwrap()
    }

    /// Port, and everything received inside TLS.
    async fn tls_server(certificate: &str) -> (u16, Arc<std::sync::Mutex<Vec<u8>>>) {
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(decode(certificate))],
                PrivateKeyDer::Pkcs8(decode(KEY).into()),
            )
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = received.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                if let Ok(mut stream) = acceptor.accept(stream).await {
                    let mut data = Vec::new();
                    let _ = stream.read_to_end(&mut data).await;
                    seen.lock().unwrap().extend(data);
                }
            }
        });
        (port, received)
    }

    fn check(url: &str, channels: Option<Arc<dyn SshChannels>>) -> Result<HttpCheck> {
        HttpCheck::new(SourceConfig {
            source: ObserveSource {
                kind: SourceKind::HttpCheck,
                url: url.into(),
                ..ObserveSource::default()
            },
            secret: None,
            channels,
        })
    }

    async fn ask(check: &HttpCheck, preset: &str) -> Result<Series> {
        let to_ms = now_ms();
        let range = TimeRange {
            from_ms: to_ms - 60_000,
            to_ms,
        };
        let query = ObserveQuery {
            preset: preset.into(),
            ..ObserveQuery::default()
        };
        match check.query(&query, range, 100, 10).await? {
            QueryResult::Series { mut series } => Ok(series.remove(0)),
            other => panic!("{other:?}"),
        }
    }

    fn last(series: &Series) -> Option<f64> {
        series.points.last().unwrap().1
    }

    #[tokio::test]
    async fn up_with_one_request_for_both_presets() {
        let server = Server::start([("HEAD /a:b?x=1", 204, "")]).await;
        let site = check(&format!("{}/a:b?x=1", server.url()), None).unwrap();
        let (status, time) = tokio::join!(ask(&site, "status"), ask(&site, "responseTime"));
        let status = status.unwrap();
        assert_eq!(
            (last(&status), status.labels["code"].as_str()),
            (Some(1.0), "204")
        );
        assert!(last(&time.unwrap()).unwrap() > 0.0);
        assert_eq!(server.requests().len(), 1);
        assert_eq!(server.requests()[0].target, "/a:b?x=1");
        let e = ask(&site, "certificateDays").await.unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
    }

    #[tokio::test]
    async fn get_when_head_is_refused_and_down_when_both_are() {
        let server = Server::start([("GET /ok", 200, "x"), ("GET /bad", 503, "x")]).await;
        let ok = check(&format!("{}/ok", server.url()), None).unwrap();
        assert_eq!(last(&ask(&ok, "status").await.unwrap()), Some(1.0));
        assert_eq!(ok.test().await.unwrap().description, "HTTP 200");
        assert_eq!(server.requests().len(), 3, "HEAD is not tried again");
        let bad = check(&format!("{}/bad", server.url()), None).unwrap();
        let status = ask(&bad, "status").await.unwrap();
        assert_eq!(
            (last(&status), status.labels["code"].as_str()),
            (Some(0.0), "503")
        );
    }

    #[tokio::test]
    async fn nobody_listening_is_down_and_a_bad_address_is_an_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let gone = check(&format!("https://127.0.0.1:{port}"), None).unwrap();
        let status = ask(&gone, "status").await.unwrap();
        assert_eq!(last(&status), Some(0.0));
        assert!(!status.labels["reason"].is_empty());
        assert_eq!(last(&ask(&gone, "responseTime").await.unwrap()), None);
        assert_eq!(last(&ask(&gone, "certificateDays").await.unwrap()), None);
        for bad in [
            "",
            "example.com",
            "ftp://a.example",
            "mailto:a@b",
            "https://u:p@a.example",
        ] {
            let e = check(bad, None).err().unwrap();
            assert_eq!(e.code, ErrorCode::InvalidInput, "{bad}");
        }
    }

    #[tokio::test]
    async fn without_the_ssh_connection_nothing_is_said_about_the_site() {
        struct Lost;
        #[async_trait]
        impl SshChannels for Lost {
            async fn open_subsystem(&self, _: &str) -> Result<BoxStream> {
                Err(Error::new(ErrorCode::Network, "the host is not connected"))
            }
            async fn open_tcp(&self, _: &str, _: u16) -> Result<BoxStream> {
                self.open_subsystem("").await
            }
            async fn exec(&self, _: &str) -> Result<hostdeck_core::ssh::RemoteProcess> {
                Err(Error::new(ErrorCode::Network, "the host is not connected"))
            }
        }
        let site = check("https://a.example", Some(Arc::new(Lost))).unwrap();
        for preset in ["status", "certificateDays"] {
            let e = ask(&site, preset).await.unwrap_err();
            assert_eq!(e.message, "the host is not connected");
        }
    }

    #[tokio::test]
    async fn days_of_expired_and_untrusted_certificates() {
        let (port, received) = tls_server(EXPIRED).await;
        let url = format!("https://localhost:{port}/");
        let channels = Arc::new(DirectChannels::with_commands([("true", 0, "")]));
        let through = check(&url, Some(channels.clone())).unwrap();
        let days = ask(&through, "certificateDays").await.unwrap();
        assert_eq!(days.unit, Unit::Days);
        assert!(last(&days).unwrap() < -1000.0);
        assert_eq!(channels.opened().len(), 1);
        assert_eq!(last(&ask(&through, "status").await.unwrap()), Some(0.0));
        assert!(received.lock().unwrap().is_empty());

        let (port, received) = tls_server(VALID).await;
        let direct = check(&format!("https://127.0.0.1:{port}/"), None).unwrap();
        assert!(last(&ask(&direct, "certificateDays").await.unwrap()).unwrap() > 10_000.0);
        assert!(received.lock().unwrap().is_empty());
    }

    #[test]
    fn end_of_the_certificate() {
        let end = |c: &str| not_after(&decode(c)).unwrap().unix_timestamp();
        assert_eq!(end(EXPIRED), 1_609_459_200);
        assert_eq!(end(VALID), 4_102_444_799);
        let der = decode(VALID);
        for cut in 0..120 {
            // Never panics, whatever arrives.
            let _ = not_after(&der[..cut]);
        }
        assert_eq!(not_after(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff]), None);
    }
}
