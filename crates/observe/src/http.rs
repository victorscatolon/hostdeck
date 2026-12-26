//! HTTP of the connectors: only to the origin of the source, with a limit on the answer and without
//! following redirects, so that a token never reaches another server.
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;
use portopus_core::ssh::SshChannels;
use portopus_core::{Error, ErrorCode, Result, Secret};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, StatusCode};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls_platform_verifier::ConfigVerifierExt;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio_rustls::TlsConnector;
use url::{Host, Url};

pub const USER_AGENT: &str = "Portopus";
const TIMEOUT: Duration = Duration::from_secs(45);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_BODY: usize = 24 * 1024 * 1024;
const MAX_MESSAGE: usize = 400;

#[derive(Clone, Default)]
pub enum Auth {
    #[default]
    None,
    Basic {
        username: String,
        password: Secret,
    },
    Bearer(Secret),
    /// API key in a header of its own.
    Header(&'static str, Secret),
}

impl Auth {
    /// Basic with a username, a token without it.
    pub fn from_source(username: &str, secret: Option<Secret>) -> Self {
        match (username, secret) {
            ("", None) => Self::None,
            ("", Some(token)) => Self::Bearer(token),
            (user, password) => Self::Basic {
                username: user.to_owned(),
                password: password.unwrap_or_default(),
            },
        }
    }

    fn header(&self) -> Result<Option<(HeaderName, HeaderValue)>> {
        let (name, value) = match self {
            Self::None => return Ok(None),
            Self::Basic { username, password } => {
                let pair = zeroize::Zeroizing::new(format!("{username}:{}", password.expose()));
                (
                    "authorization",
                    format!("Basic {}", STANDARD.encode(pair.as_bytes())),
                )
            }
            Self::Bearer(token) => ("authorization", format!("Bearer {}", token.expose().trim())),
            Self::Header(name, value) => (*name, value.expose().trim().to_owned()),
        };
        let mut value = HeaderValue::from_str(&value)
            .map_err(|_| Error::invalid("the token has characters that are not allowed"))?;
        value.set_sensitive(true);
        Ok(Some((HeaderName::from_static(name), value)))
    }

    /// What must never appear in a message.
    fn secret(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Basic { password, .. } => Some(password.expose()),
            Self::Bearer(s) | Self::Header(_, s) => Some(s.expose()),
        }
        .filter(|s| !s.is_empty())
    }
}

pub struct HttpOptions {
    /// Every path is relative to it.
    pub base: String,
    pub auth: Auth,
    pub channels: Option<Arc<dyn SshChannels>>,
    pub ca_cert_path: Option<String>,
    pub allow_plain_http: bool,
}

impl HttpOptions {
    pub fn new(base: impl Into<String>, auth: Auth) -> Self {
        Self {
            base: base.into(),
            auth,
            channels: None,
            ca_cert_path: None,
            allow_plain_http: false,
        }
    }

    /// Address, route and certificates of the source.
    pub fn from_config(config: &crate::SourceConfig, base: impl Into<String>, auth: Auth) -> Self {
        Self {
            base: base.into(),
            auth,
            channels: config.channels.clone(),
            ca_cert_path: config.source.ca_cert_path.clone(),
            allow_plain_http: config.source.allow_plain_http,
        }
    }
}

#[derive(Clone)]
enum Route {
    Direct(reqwest::Client),
    Tunnel(Arc<dyn SshChannels>, Arc<rustls::ClientConfig>),
}

#[derive(Clone)]
pub struct Http {
    base: Url,
    auth: Auth,
    route: Route,
    headers: HeaderMap,
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl Http {
    pub fn new(options: HttpOptions) -> Result<Self> {
        let mut base = parse_base(&options.base)?;
        // Without the slash, joining would replace the last part of the path.
        if !base.path().ends_with('/') {
            base.set_path(&format!("{}/", base.path()));
        }
        let exposed = base.scheme() == "http"
            && options.auth.secret().is_some()
            && options.channels.is_none()
            && !is_loopback(&base);
        if exposed && !options.allow_plain_http {
            return Err(Error::new(
                ErrorCode::ConfirmationRequired,
                "the token would travel unencrypted: use https or an SSH host",
            ));
        }
        let ca = match options.ca_cert_path.as_deref().filter(|p| !p.is_empty()) {
            Some(path) => read_ca(path)?,
            None => Vec::new(),
        };
        let route = match options.channels {
            Some(channels) => Route::Tunnel(channels, Arc::new(tls_config(&ca)?)),
            None => Route::Direct(client(&ca)?),
        };
        Ok(Self {
            base,
            auth: options.auth,
            route,
            headers: HeaderMap::new(),
        })
    }

    /// Header sent in every request. Empty values are left out.
    pub fn with_header(mut self, name: &'static str, value: &str) -> Result<Self> {
        if !value.is_empty() {
            let value = HeaderValue::from_str(value)
                .map_err(|_| Error::invalid(format!("invalid value for {name}")))?;
            self.headers.insert(HeaderName::from_static(name), value);
        }
        Ok(self)
    }

    pub fn base(&self) -> &Url {
        &self.base
    }

    pub async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        json(&self.checked(Method::GET, path, query, None).await?)
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let body = (serde_json::to_vec(body)?, "application/json");
        json(&self.checked(Method::POST, path, &[], Some(body)).await?)
    }

    /// For long expressions, which would not fit in the address.
    pub async fn post_form(&self, path: &str, form: &[(&str, &str)]) -> Result<Value> {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form)
            .finish();
        let body = (body.into_bytes(), "application/x-www-form-urlencoded");
        json(&self.checked(Method::POST, path, &[], Some(body)).await?)
    }

    async fn checked(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<(Vec<u8>, &'static str)>,
    ) -> Result<Answer> {
        let mut headers = HeaderMap::new();
        let body = body.map(|(bytes, kind)| {
            headers.insert("content-type", HeaderValue::from_static(kind));
            bytes
        });
        let answer = self
            .send(method, path, query, headers, body.unwrap_or_default())
            .await?;
        if answer.status.is_success() {
            Ok(answer)
        } else {
            Err(self.failure(&answer))
        }
    }

    /// Any status is an `Ok`; only failing to talk to the server is an error. `path` has no leading
    /// slash and is already encoded.
    pub async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        extra: HeaderMap,
        body: Vec<u8>,
    ) -> Result<Answer> {
        let mut url = self
            .base
            .join(path.trim_start_matches('/'))
            .map_err(|_| Error::invalid("invalid path"))?;
        if url.origin() != self.base.origin() {
            return Err(Error::invalid("the path leads to another server"));
        }
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let mut headers = self.headers.clone();
        headers.insert("accept", HeaderValue::from_static("application/json"));
        if let Some((name, value)) = self.auth.header()? {
            headers.insert(name, value);
        }
        headers.extend(extra);
        tokio::time::timeout(TIMEOUT, async {
            match &self.route {
                Route::Direct(client) => direct(client, method, url, headers, body).await,
                Route::Tunnel(channels, tls) => {
                    tunnelled(channels.as_ref(), tls.clone(), method, url, headers, body).await
                }
            }
        })
        .await
        .map_err(|_| Error::new(ErrorCode::Timeout, "the source took too long to answer"))?
    }

    /// The explanation the server gave, without the token.
    pub fn failure(&self, answer: &Answer) -> Error {
        let status = answer.status;
        let code = match status {
            StatusCode::UNAUTHORIZED => ErrorCode::AuthFailed,
            StatusCode::FORBIDDEN => ErrorCode::PermissionDenied,
            StatusCode::NOT_FOUND => ErrorCode::NotFound,
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => ErrorCode::InvalidInput,
            StatusCode::TOO_MANY_REQUESTS => ErrorCode::RateLimited,
            StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => ErrorCode::Timeout,
            _ => ErrorCode::Network,
        };
        let mut message = format!("the source answered HTTP {}", status.as_u16());
        if status.is_redirection() {
            message.push_str(" (redirect not followed: check the address)");
        } else if let Some(text) = explanation(&answer.body) {
            message = format!("{message}: {}", self.redact(&text));
        }
        let error = Error::new(code, message);
        match retry_after(&answer.headers) {
            Some(secs) if code == ErrorCode::RateLimited => error.with_detail(secs.to_string()),
            _ => error,
        }
    }

    /// For a message taken from an answer with status 200.
    pub fn redact(&self, text: &str) -> String {
        let text = match self.auth.secret() {
            Some(secret) => text.replace(secret.trim(), "***"),
            None => text.to_owned(),
        };
        text.chars().take(MAX_MESSAGE).collect()
    }
}

fn parse_base(text: &str) -> Result<Url> {
    let url = Url::parse(text.trim()).map_err(|_| Error::invalid("invalid address"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
        return Err(Error::invalid(
            "the address must start with https:// or http://",
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::invalid("the credentials do not go in the address"));
    }
    Ok(url)
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost" || name.ends_with(".localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn read_ca(path: &str) -> Result<Vec<CertificateDer<'static>>> {
    let pem = std::fs::read(path)?;
    let certificates: Vec<_> = CertificateDer::pem_slice_iter(&pem)
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| Error::invalid("the CA certificate cannot be read"))?;
    if certificates.is_empty() {
        return Err(Error::invalid("the file has no certificate"));
    }
    Ok(certificates)
}

fn install_crypto() {
    // Fails only if another provider was already installed in the process, and that one works too.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn tls_failure(_: impl std::fmt::Display) -> Error {
    Error::internal("the TLS configuration could not be created")
}

/// Trusts the authorities of the system, or only the given ones.
// `builder` is marked as deprecated along with `ring`, the provider of the whole project.
#[allow(deprecated)]
pub(crate) fn tls_config(ca: &[CertificateDer<'static>]) -> Result<rustls::ClientConfig> {
    install_crypto();
    if ca.is_empty() {
        return rustls::ClientConfig::with_platform_verifier().map_err(tls_failure);
    }
    let mut roots = rustls::RootCertStore::empty();
    for certificate in ca {
        roots.add(certificate.clone()).map_err(tls_failure)?;
    }
    Ok(rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth())
}

fn client(ca: &[CertificateDer<'static>]) -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(CONNECT_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .tls_backend_preconfigured(tls_config(ca)?)
        .build()
        .map_err(|_| Error::internal("HTTP client could not be created"))
}

async fn direct(
    client: &reqwest::Client,
    method: Method,
    url: Url,
    headers: HeaderMap,
    body: Vec<u8>,
) -> Result<Answer> {
    let mut response = client
        .request(method, url)
        .headers(headers)
        .body(body)
        .send()
        .await
        .map_err(|e| network(&e))?;
    let (status, headers) = (response.status(), response.headers().clone());
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| network(&e))? {
        if body.len() + chunk.len() > MAX_BODY {
            return Err(too_big());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Answer {
        status,
        headers,
        body: body.into(),
    })
}

fn too_big() -> Error {
    Error::invalid("the answer is too big: shorten the period or filter more")
}

/// The reqwest message has the address, which may have data in the query.
fn network(e: &reqwest::Error) -> Error {
    if e.is_timeout() {
        return Error::new(ErrorCode::Timeout, "the source took too long to answer");
    }
    let mut cause: &dyn std::error::Error = e;
    while let Some(next) = cause.source() {
        cause = next;
    }
    let what = if e.is_connect() {
        "could not connect to the source"
    } else {
        "the connection to the source failed"
    };
    Error::new(ErrorCode::Network, format!("{what}: {cause}"))
}

/// HTTP/1.1 over a stream opened by the server at the other end of the SSH connection. The name in
/// the address is resolved there, and it is still the one checked in the certificate.
async fn tunnelled(
    channels: &dyn SshChannels,
    tls: Arc<rustls::ClientConfig>,
    method: Method,
    url: Url,
    headers: HeaderMap,
    body: Vec<u8>,
) -> Result<Answer> {
    let failed = |e: &dyn std::fmt::Display| {
        Error::new(
            ErrorCode::Network,
            format!("the connection to the source failed: {e}"),
        )
    };
    let host = url
        .host_str()
        .ok_or_else(|| Error::invalid("invalid address"))?;
    let bare = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let port = url.port_or_known_default().unwrap_or(443);
    let authority = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    let stream = channels.open_tcp(&bare, port).await?;
    let mut target = url.path().to_owned();
    if let Some(query) = url.query() {
        target = format!("{target}?{query}");
    }
    let mut request = hyper::Request::builder()
        .method(method)
        .uri(target)
        .body(Full::new(Bytes::from(body)))
        .map_err(|e| failed(&e))?;
    *request.headers_mut() = headers;
    let host_header =
        HeaderValue::from_str(&authority).map_err(|_| Error::invalid("invalid address"))?;
    request.headers_mut().insert("host", host_header);
    request
        .headers_mut()
        .insert("user-agent", HeaderValue::from_static(USER_AGENT));
    if url.scheme() == "https" {
        let name = ServerName::try_from(bare).map_err(|e| failed(&e))?;
        let stream = TlsConnector::from(tls)
            .connect(name, stream)
            .await
            .map_err(|e| failed(&e))?;
        exchange(stream, request).await
    } else {
        exchange(stream, request).await
    }
}

async fn exchange<S>(stream: S, request: hyper::Request<Full<Bytes>>) -> Result<Answer>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let failed = |e: hyper::Error| {
        Error::new(
            ErrorCode::Network,
            format!("the connection to the source failed: {e}"),
        )
    };
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(failed)?;
    // Lives inside this future: cancelling the request closes the channel.
    let answer = async {
        let response = sender.send_request(request).await.map_err(failed)?;
        let (parts, body) = response.into_parts();
        let body = Limited::new(body, MAX_BODY)
            .collect()
            .await
            .map_err(|e| {
                if e.is::<http_body_util::LengthLimitError>() {
                    too_big()
                } else {
                    Error::new(ErrorCode::Network, "the answer was cut off")
                }
            })?
            .to_bytes();
        Ok(Answer {
            status: parts.status,
            headers: parts.headers,
            body,
        })
    };
    let mut connection = std::pin::pin!(connection);
    let mut answer = std::pin::pin!(answer);
    let mut open = true;
    loop {
        tokio::select! {
            biased;
            result = &mut answer => return result,
            _ = &mut connection, if open => open = false,
        }
    }
}

fn json(answer: &Answer) -> Result<Value> {
    serde_json::from_slice(&answer.body).map_err(|_| {
        Error::new(
            ErrorCode::Network,
            "the answer is not JSON: check the address of the source",
        )
    })
}

/// Common places of the message in the APIs supported.
fn explanation(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let root = value.get(0).unwrap_or(&value);
    [
        "/error/message",
        "/errors/0/message",
        "/error",
        "/message",
        "/Message",
    ]
    .iter()
    .find_map(|path| root.pointer(path)?.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(str::to_owned)
}

fn retry_after(headers: &HeaderMap) -> Option<u64> {
    headers
        .get("retry-after")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Part of a path, encoded.
pub fn segment(text: &str) -> String {
    // `+` means a space only in a query.
    url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{DirectChannels, Server};

    fn token() -> Auth {
        Auth::Bearer(Secret::new("tok-123456"))
    }

    #[tokio::test]
    async fn sends_the_token_and_reads_json() {
        let server = Server::start([("GET /base/api/x", 200, r#"{"ok":1}"#)]).await;
        let http = Http::new(HttpOptions::new(format!("{}/base", server.url()), token())).unwrap();
        let v = http.get("api/x", &[("q", "a b&c")]).await.unwrap();
        assert_eq!(v["ok"], 1);
        let request = &server.requests()[0];
        assert_eq!(request.target, "/base/api/x?q=a+b%26c");
        assert_eq!(request.header("authorization"), Some("Bearer tok-123456"));
    }

    #[tokio::test]
    async fn goes_through_the_ssh_connection() {
        let server = Server::start([("POST /q", 200, r#"{"ok":2}"#)]).await;
        let mut options = HttpOptions::new(server.url(), token());
        let channels = Arc::new(DirectChannels::default());
        options.channels = Some(channels.clone());
        let http = Http::new(options).unwrap();
        let v = http.post("q", &serde_json::json!({"a": 1})).await.unwrap();
        assert_eq!(v["ok"], 2);
        assert_eq!(server.requests()[0].body, r#"{"a":1}"#);
        assert_eq!(channels.opened().len(), 1);
    }

    #[test]
    fn a_token_does_not_travel_in_the_open() {
        let refused = |url: &str, auth: Auth, allow: bool| {
            let mut options = HttpOptions::new(url, auth);
            options.allow_plain_http = allow;
            Http::new(options).err().map(|e| e.code)
        };
        let confirm = Some(ErrorCode::ConfirmationRequired);
        assert_eq!(refused("http://prom.example", token(), false), confirm);
        assert_eq!(
            refused("http://localhost.evil.example", token(), false),
            confirm
        );
        assert_eq!(refused("http://prom.example", token(), true), None);
        assert_eq!(refused("http://prom.example", Auth::None, false), None);
        assert_eq!(refused("http://127.0.0.1:9090", token(), false), None);
        assert_eq!(refused("https://prom.example", token(), false), None);
        assert!(refused("ftp://prom.example", Auth::None, false).is_some());
        assert!(refused("https://u:p@prom.example", Auth::None, false).is_some());
    }

    #[tokio::test]
    async fn redirects_are_not_followed_and_messages_hide_the_token() {
        let server = Server::start([
            ("GET /moved", 302, ""),
            ("GET /bad", 400, r#"{"error":"token tok-123456 is wrong"}"#),
            ("GET /slow", 429, "{}"),
        ])
        .await;
        let http = Http::new(HttpOptions::new(server.url(), token())).unwrap();
        let moved = http.get("moved", &[]).await.unwrap_err();
        assert!(moved.message.contains("redirect"), "{}", moved.message);
        let bad = http.get("bad", &[]).await.unwrap_err();
        assert_eq!(bad.code, ErrorCode::InvalidInput);
        assert!(
            bad.message.contains("token *** is wrong"),
            "{}",
            bad.message
        );
        let slow = http.get("slow", &[]).await.unwrap_err();
        assert_eq!(slow.code, ErrorCode::RateLimited);
        assert_eq!(slow.detail.as_deref(), Some("7"));
    }

    #[tokio::test]
    async fn a_path_cannot_leave_the_origin() {
        let http = Http::new(HttpOptions::new("https://a.example", token())).unwrap();
        let e = http.get("https://b.example/x", &[]).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidInput);
    }
}
