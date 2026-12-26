//! HTTP of what talks to other tools (observability, Git, boards): only to the origin of the
//! account, with a limit on the answer and without following redirects, so that a token never
//! reaches another server. `download` is the exception, and it leaves the token behind.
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
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_REDIRECTS: usize = 4;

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
    hidden: Vec<Secret>,
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl Answer {
    /// `Null` when there is no body, as in a 204.
    pub fn json(&self) -> Result<Value> {
        if self.body.is_empty() {
            return Ok(Value::Null);
        }
        json(self)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    /// Address of the next page, from the `Link` header.
    pub fn next_page(&self) -> Option<String> {
        self.headers
            .get_all("link")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(next_link)
    }
}

/// `<https://...>; rel="prev", <https://...>; rel="next"`. An address may have commas.
fn next_link(header: &str) -> Option<String> {
    let mut rest = header;
    while let Some((_, after)) = rest.split_once('<') {
        let (address, params) = after.split_once('>')?;
        let own = params.split('<').next().unwrap_or(params);
        let next = own.split([';', ',']).any(|p| {
            p.trim().split_once('=').is_some_and(|(k, v)| {
                k.trim().eq_ignore_ascii_case("rel")
                    && v.trim().trim_matches('"').split(' ').any(|r| r == "next")
            })
        });
        if next {
            return Some(address.to_owned());
        }
        rest = params;
    }
    None
}

pub struct Pages {
    pub items: Vec<Value>,
    /// The limit of pages was reached and the server has more.
    pub more: bool,
}

/// An answer with what is needed to ask later whether it changed.
pub struct Fresh {
    pub value: Value,
    pub etag: Option<String>,
}

pub struct Upload<'a> {
    pub field: &'a str,
    pub file_name: &'a str,
    pub content_type: &'a str,
    pub bytes: &'a [u8],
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
            hidden: Vec::new(),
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

    /// One more text that must never appear in a message, such as a key sent along with the token.
    pub fn hiding(mut self, secret: Secret) -> Self {
        self.hidden.push(secret);
        self
    }

    pub fn base(&self) -> &Url {
        &self.base
    }

    pub async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        json(&self.checked(Method::GET, path, query, None).await?)
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let body = (serde_json::to_vec(body)?, "application/json");
        let answer = self.checked(Method::POST, path, &[], Some(body)).await?;
        // Any other answer without a body is a sign of a wrong address.
        if answer.status == StatusCode::NO_CONTENT {
            return Ok(Value::Null);
        }
        json(&answer)
    }

    /// For long expressions, which would not fit in the address.
    pub async fn post_form(&self, path: &str, form: &[(&str, &str)]) -> Result<Value> {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form)
            .finish();
        let body = (body.into_bytes(), "application/x-www-form-urlencoded");
        json(&self.checked(Method::POST, path, &[], Some(body)).await?)
    }

    pub async fn put(&self, path: &str, body: &Value) -> Result<Value> {
        self.write(Method::PUT, path, &[], Some(body)).await
    }

    pub async fn patch(&self, path: &str, body: &Value) -> Result<Value> {
        self.write(Method::PATCH, path, &[], Some(body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<()> {
        self.write(Method::DELETE, path, &[], None).await.map(drop)
    }

    /// Any method, with JSON both ways. An answer without a body is `Null`.
    pub async fn write(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Value> {
        let body = match body {
            Some(value) => Some((serde_json::to_vec(value)?, "application/json")),
            None => None,
        };
        self.checked(method, path, query, body).await?.json()
    }

    /// The whole answer, for whoever needs its headers or a body that is not JSON.
    pub async fn get_answer(&self, path: &str, query: &[(&str, &str)]) -> Result<Answer> {
        self.checked(Method::GET, path, query, None).await
    }

    /// Follows the `Link` header, up to `max_pages`. Each page must be a list.
    pub async fn get_pages(
        &self,
        path: &str,
        query: &[(&str, &str)],
        max_pages: usize,
    ) -> Result<Pages> {
        let mut items = Vec::new();
        let mut next: Option<String> = None;
        for page in 0..max_pages.max(1) {
            let answer = match (page, &next) {
                (0, _) => self.get_answer(path, query).await?,
                (_, Some(address)) => self.get_answer(address, &[]).await?,
                (_, None) => break,
            };
            next = answer.next_page();
            match answer.json()? {
                Value::Array(mut list) => items.append(&mut list),
                _ => return Err(Error::new(ErrorCode::Network, "the answer is not a list")),
            }
        }
        Ok(Pages {
            items,
            more: next.is_some(),
        })
    }

    /// `None` if nothing changed since the answer that had this `etag`.
    pub async fn get_if_changed(
        &self,
        path: &str,
        query: &[(&str, &str)],
        etag: Option<&str>,
    ) -> Result<Option<Fresh>> {
        let mut headers = HeaderMap::new();
        if let Some(value) = etag.and_then(|e| HeaderValue::from_str(e).ok()) {
            headers.insert("if-none-match", value);
        }
        let answer = self
            .send(Method::GET, path, query, headers, Vec::new())
            .await?;
        if answer.status == StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        if !answer.status.is_success() {
            return Err(self.failure(&answer));
        }
        Ok(Some(Fresh {
            value: answer.json()?,
            etag: answer.header("etag").map(str::to_owned),
        }))
    }

    /// One file as `multipart/form-data`.
    pub async fn upload(
        &self,
        path: &str,
        query: &[(&str, &str)],
        file: Upload<'_>,
    ) -> Result<Value> {
        // The name comes from the disk: it cannot close the quotes or start another header.
        let clean = |text: &str| -> String {
            text.chars()
                .map(|c| {
                    if c.is_control() || c == '"' || c == '\\' {
                        '_'
                    } else {
                        c
                    }
                })
                .collect()
        };
        let mut boundary = "portopus-file-boundary".to_owned();
        while contains(file.bytes, boundary.as_bytes()) {
            boundary.push('x');
        }
        let mut body = format!(
            "--{boundary}\r\ncontent-disposition: form-data; name=\"{}\"; filename=\"{}\"\r\ncontent-type: {}\r\n\r\n",
            clean(file.field),
            clean(file.file_name),
            clean(file.content_type)
        )
        .into_bytes();
        body.extend_from_slice(file.bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let kind = HeaderValue::from_str(&format!("multipart/form-data; boundary={boundary}"))
            .map_err(|_| Error::internal("invalid boundary"))?;
        let headers = HeaderMap::from_iter([(reqwest::header::CONTENT_TYPE, kind)]);
        let url = self.address(path, query)?;
        let headers = self.with_auth(headers)?;
        let answer = self
            .exchange(Method::POST, url, headers, body, MAX_BODY, DOWNLOAD_TIMEOUT)
            .await?;
        if answer.status.is_success() {
            answer.json()
        } else {
            Err(self.failure(&answer))
        }
    }

    /// A file or a log, which services often keep in another server. Follows redirects, and from the
    /// first one that leaves the origin the request has neither the token nor the other headers.
    pub async fn download(
        &self,
        path: &str,
        query: &[(&str, &str)],
        max_bytes: usize,
    ) -> Result<Answer> {
        let mut url = self.address(path, query)?;
        let mut trusted = true;
        for _ in 0..=MAX_REDIRECTS {
            let mut headers = if trusted {
                self.with_auth(HeaderMap::new())?
            } else {
                HeaderMap::new()
            };
            headers.insert("accept", HeaderValue::from_static("*/*"));
            let answer = self
                .exchange(
                    Method::GET,
                    url.clone(),
                    headers,
                    Vec::new(),
                    max_bytes,
                    DOWNLOAD_TIMEOUT,
                )
                .await?;
            if answer.status.is_success() {
                return Ok(answer);
            }
            let target = match answer.header("location") {
                Some(target) if answer.status.is_redirection() => target,
                _ => return Err(self.failure(&answer)),
            };
            let next = url
                .join(target)
                .map_err(|_| Error::invalid("invalid redirect"))?;
            if next.origin() != self.base.origin() {
                trusted = false;
                self.check_elsewhere(&next)?;
            }
            url = next;
        }
        Err(Error::new(ErrorCode::Network, "too many redirects"))
    }

    /// Another server chosen by the answer: never less protected than the account, nor a service of
    /// this computer.
    fn check_elsewhere(&self, url: &Url) -> Result<()> {
        let safe =
            url.scheme() == "https" || (url.scheme() == "http" && self.base.scheme() == "http");
        if !safe || (is_loopback(url) && !is_loopback(&self.base)) {
            return Err(Error::invalid("the server redirected to an unsafe address"));
        }
        Ok(())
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
        let url = self.address(path, query)?;
        let mut headers = self.with_auth(HeaderMap::new())?;
        headers.extend(extra);
        self.exchange(method, url, headers, body, MAX_BODY, TIMEOUT)
            .await
    }

    fn address(&self, path: &str, query: &[(&str, &str)]) -> Result<Url> {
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
        Ok(url)
    }

    /// The headers of every request, the token and then `extra`.
    fn with_auth(&self, extra: HeaderMap) -> Result<HeaderMap> {
        let mut headers = self.headers.clone();
        headers.insert("accept", HeaderValue::from_static("application/json"));
        if let Some((name, value)) = self.auth.header()? {
            headers.insert(name, value);
        }
        headers.extend(extra);
        Ok(headers)
    }

    async fn exchange(
        &self,
        method: Method,
        url: Url,
        headers: HeaderMap,
        body: Vec<u8>,
        limit: usize,
        timeout: Duration,
    ) -> Result<Answer> {
        tokio::time::timeout(timeout, async {
            match &self.route {
                Route::Direct(client) => direct(client, method, url, headers, body, limit).await,
                Route::Tunnel(channels, tls) => {
                    let channels = channels.as_ref();
                    tunnelled(channels, tls.clone(), method, url, headers, body, limit).await
                }
            }
        })
        .await
        .map_err(|_| Error::new(ErrorCode::Timeout, "the server took too long to answer"))?
    }

    /// The explanation the server gave, without the token.
    pub fn failure(&self, answer: &Answer) -> Error {
        let status = answer.status;
        let limited = status == StatusCode::FORBIDDEN && wait_of_403(&answer.headers).is_some();
        let code = match status {
            _ if limited => ErrorCode::RateLimited,
            StatusCode::UNAUTHORIZED => ErrorCode::AuthFailed,
            StatusCode::FORBIDDEN => ErrorCode::PermissionDenied,
            StatusCode::NOT_FOUND => ErrorCode::NotFound,
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => ErrorCode::InvalidInput,
            StatusCode::TOO_MANY_REQUESTS => ErrorCode::RateLimited,
            StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => ErrorCode::Timeout,
            StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED => ErrorCode::Conflict,
            // The server is there and refused: not the same as being offline.
            _ if status.is_client_error() => ErrorCode::InvalidInput,
            _ => ErrorCode::Network,
        };
        let mut message = format!("the server answered HTTP {}", status.as_u16());
        if status.is_redirection() {
            message.push_str(" (redirect not followed: check the address)");
        } else if let Some(text) = explanation(answer) {
            message = format!("{message}: {}", self.redact(&text));
        }
        let error = Error::new(code, message);
        match retry_after(&answer.headers).or_else(|| wait_of_403(&answer.headers)) {
            Some(secs) if code == ErrorCode::RateLimited => error.with_detail(secs.to_string()),
            _ => error,
        }
    }

    /// For a message taken from an answer with status 200.
    pub fn redact(&self, text: &str) -> String {
        let hidden = self.hidden.iter().map(Secret::expose);
        let text = self
            .auth
            .secret()
            .into_iter()
            .chain(hidden)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .fold(text.to_owned(), |text, secret| text.replace(secret, "***"));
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
    limit: usize,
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
        if body.len() + chunk.len() > limit {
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
    Error::invalid("the answer is too big")
}

/// The reqwest message has the address, which may have data in the query.
fn network(e: &reqwest::Error) -> Error {
    if e.is_timeout() {
        return Error::new(ErrorCode::Timeout, "the server took too long to answer");
    }
    let mut cause: &dyn std::error::Error = e;
    while let Some(next) = cause.source() {
        cause = next;
    }
    let what = if e.is_connect() {
        "could not connect to the server"
    } else {
        "the connection to the server failed"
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
    limit: usize,
) -> Result<Answer> {
    let failed = |e: &dyn std::fmt::Display| {
        Error::new(
            ErrorCode::Network,
            format!("the connection to the server failed: {e}"),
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
        exchange(stream, request, limit).await
    } else {
        exchange(stream, request, limit).await
    }
}

async fn exchange<S>(
    stream: S,
    request: hyper::Request<Full<Bytes>>,
    limit: usize,
) -> Result<Answer>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let failed = |e: hyper::Error| {
        Error::new(
            ErrorCode::Network,
            format!("the connection to the server failed: {e}"),
        )
    };
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(failed)?;
    // Lives inside this future: cancelling the request closes the channel.
    let answer = async {
        let response = sender.send_request(request).await.map_err(failed)?;
        let (parts, body) = response.into_parts();
        let body = Limited::new(body, limit)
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
            "the answer is not JSON: check the address",
        )
    })
}

/// Common places of the message in the APIs supported.
fn explanation(answer: &Answer) -> Option<String> {
    let Ok(value) = serde_json::from_slice::<Value>(&answer.body) else {
        // Trello answers its errors in plain text. A page in HTML explains nothing.
        let plain = answer.header("content-type")?.starts_with("text/plain");
        let text = String::from_utf8_lossy(&answer.body).trim().to_owned();
        return (plain && !text.is_empty()).then_some(text);
    };
    let root = value.get(0).unwrap_or(&value);
    [
        "/error/message",
        "/errors/0/message",
        "/errorMessages/0",
        "/error_description",
        "/message",
        "/Message",
        "/error",
        "/errors",
    ]
    .iter()
    .find_map(|path| first_text(root.pointer(path)?, 0))
}

/// GitLab and Jira may answer `{"field": ["reason"]}` where others have a text.
fn first_text(value: &Value, depth: u8) -> Option<String> {
    match value {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Array(list) if depth < 3 => list.iter().find_map(|v| first_text(v, depth + 1)),
        Value::Object(map) if depth < 3 => map.iter().find_map(|(key, v)| {
            let text = first_text(v, depth + 1)?;
            Some(if key == "base" {
                text
            } else {
                format!("{key}: {text}")
            })
        }),
        _ => None,
    }
}

fn number(headers: &HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

fn retry_after(headers: &HeaderMap) -> Option<u64> {
    number(headers, "retry-after")
}

/// GitHub answers 403, and not 429, when the limit of requests is over.
fn wait_of_403(headers: &HeaderMap) -> Option<u64> {
    if let Some(secs) = retry_after(headers) {
        return Some(secs);
    }
    if number(headers, "x-ratelimit-remaining")? > 0 {
        return None;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    Some(number(headers, "x-ratelimit-reset")?.saturating_sub(now))
}

fn contains(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|w| w == part)
}

/// Part of a path, encoded.
pub fn segment(text: &str) -> String {
    // `+` means a space only in a query.
    url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

#[cfg(any(test, feature = "testing"))]
pub mod testing;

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

    #[tokio::test]
    async fn writes_and_accepts_an_empty_answer() {
        let server = Server::start([
            ("PUT /a", 200, r#"{"ok":1}"#),
            ("PATCH /a", 204, ""),
            ("DELETE /a", 204, ""),
            ("POST /a", 204, ""),
            ("POST /page", 200, ""),
        ])
        .await;
        let http = Http::new(HttpOptions::new(server.url(), token())).unwrap();
        let body = serde_json::json!({"x": 1});
        assert_eq!(http.put("a", &body).await.unwrap()["ok"], 1);
        assert!(http.patch("a", &body).await.unwrap().is_null());
        http.delete("a").await.unwrap();
        assert!(http.post("a", &body).await.unwrap().is_null());
        assert!(http.post("page", &body).await.is_err());
        let methods: Vec<_> = server.requests().into_iter().map(|r| r.method).collect();
        assert_eq!(methods, ["PUT", "PATCH", "DELETE", "POST", "POST"]);
    }

    #[tokio::test]
    async fn follows_the_pages_up_to_the_limit() {
        let link: &[(&str, &str)] = &[(
            "link",
            r#"</l?page=1&a=1,2>; rel="first", </l?page=2>; rel="next""#,
        )];
        let server = Server::with_headers([
            ("GET /l?page=2", 200, &[], "[3]"),
            ("GET /l", 200, link, "[1,2]"),
        ])
        .await;
        let http = Http::new(HttpOptions::new(server.url(), token())).unwrap();
        let all = http.get_pages("l", &[], 5).await.unwrap();
        assert_eq!((all.items.len(), all.more), (3, false));
        let one = http.get_pages("l", &[], 1).await.unwrap();
        assert_eq!((one.items.len(), one.more), (2, true));
    }

    #[tokio::test]
    async fn a_page_in_another_server_is_refused() {
        let link: &[(&str, &str)] = &[("link", r#"<https://evil.example/l>; rel="next""#)];
        let server = Server::with_headers([("GET /l", 200, link, "[1]")]).await;
        let http = Http::new(HttpOptions::new(server.url(), token())).unwrap();
        let e = http.get_pages("l", &[], 5).await.err().unwrap();
        assert_eq!(e.code, ErrorCode::InvalidInput);
    }

    #[tokio::test]
    async fn asks_whether_it_changed() {
        let server = Server::with_headers([
            ("GET /new", 200, &[("etag", "\"v1\"")], "{}"),
            ("GET /same", 304, &[], ""),
        ])
        .await;
        let http = Http::new(HttpOptions::new(server.url(), token())).unwrap();
        let fresh = http
            .get_if_changed("new", &[], None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fresh.etag.as_deref(), Some("\"v1\""));
        let same = http
            .get_if_changed("same", &[], fresh.etag.as_deref())
            .await;
        assert!(same.unwrap().is_none());
        let sent = server.requests();
        assert_eq!(sent[1].header("if-none-match"), Some("\"v1\""));
    }

    #[tokio::test]
    async fn a_download_leaves_the_token_behind() {
        let storage = Server::start([("GET /file", 200, "content")]).await;
        let target = format!("{}/file?sig=1", storage.url());
        let to_storage = [("location", target.as_str())];
        let server = Server::with_headers([
            ("GET /same", 302, &[("location", "/log")], ""),
            ("GET /log", 302, &to_storage, ""),
        ])
        .await;
        let http = Http::new(HttpOptions::new(server.url(), token()))
            .unwrap()
            .with_header("x-extra", "1")
            .unwrap();
        let answer = http.download("same", &[], 100).await.unwrap();
        assert_eq!(&answer.body[..], b"content");
        assert!(server.requests()[1].header("authorization").is_some());
        let seen = &storage.requests()[0];
        assert_eq!(seen.header("authorization"), None);
        assert_eq!(seen.header("x-extra"), None);
        assert!(http.download("same", &[], 3).await.is_err());
    }

    #[test]
    fn a_download_does_not_go_to_an_unsafe_address() {
        let http = Http::new(HttpOptions::new("https://git.example", token())).unwrap();
        let ok = |a: &str| http.check_elsewhere(&Url::parse(a).unwrap()).is_ok();
        assert!(ok("https://storage.example/x"));
        assert!(!ok("http://storage.example/x"));
        assert!(!ok("https://127.0.0.1/x"));
        assert!(!ok("file:///etc/passwd"));
    }

    #[tokio::test]
    async fn uploads_a_file_with_a_hostile_name() {
        let server = Server::start([("POST /f", 200, "{}")]).await;
        let http = Http::new(HttpOptions::new(server.url(), token())).unwrap();
        let file = Upload {
            field: "file",
            file_name: "a\"\r\nx: y.txt",
            content_type: "text/plain",
            bytes: b"portopus-file-boundary",
        };
        http.upload("f", &[], file).await.unwrap();
        let sent = &server.requests()[0];
        assert!(
            sent.body.contains("filename=\"a___x: y.txt\""),
            "{}",
            sent.body
        );
        let kind = sent.header("content-type").unwrap();
        assert!(kind.ends_with("boundary=portopus-file-boundaryx"), "{kind}");
    }

    #[tokio::test]
    async fn tells_the_refusals_apart() {
        let limit: &[(&str, &str)] = &[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "1")];
        let server = Server::with_headers([
            ("GET /limit", 403, limit, "{}"),
            ("GET /denied", 403, &[("x-ratelimit-remaining", "9")], "{}"),
            (
                "GET /changed",
                409,
                &[],
                r#"{"message":{"base":["sha does not match"]}}"#,
            ),
            (
                "GET /method",
                405,
                &[],
                r#"{"errors":{"summary":"required"}}"#,
            ),
            ("GET /down", 502, &[], "<html>"),
            ("GET /key", 400, &[], r#"{"message":"bad app-key-1"}"#),
        ])
        .await;
        let http = Http::new(HttpOptions::new(server.url(), token()))
            .unwrap()
            .hiding(Secret::new("app-key-1"));
        for (path, code, text) in [
            ("limit", ErrorCode::RateLimited, "403"),
            ("denied", ErrorCode::PermissionDenied, "403"),
            ("changed", ErrorCode::Conflict, ": sha does not match"),
            ("method", ErrorCode::InvalidInput, "summary: required"),
            ("down", ErrorCode::Network, "502"),
            ("key", ErrorCode::InvalidInput, "bad ***"),
        ] {
            let e = http.get(path, &[]).await.unwrap_err();
            assert_eq!(e.code, code, "{path}");
            assert!(e.message.ends_with(text), "{path}: {}", e.message);
        }
    }
}
