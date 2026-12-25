//! HTTP engine of the API client: opens the stream itself, directly, through a proxy or through an
//! SSH host, and reports the time of each step.
//!
//! Everything arrives resolved: no variables, no ids of secrets. Whoever calls keeps the records.
use async_trait::async_trait;
use hostdeck_core::api::{
    ApiClientCert, ApiFailure, ApiHttpVersion, ApiPhase, ApiResponse, ApiSent, ApiServerEvent,
};
use hostdeck_core::ssh::SshChannels;
use hostdeck_core::{Result, Secret};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Opens (or reuses) the connection to an SSH host, only when a request needs it.
#[async_trait]
pub trait HostDialer: Send + Sync {
    async fn channels(&self, cancel: &CancellationToken) -> Result<Arc<dyn SshChannels>>;
}

#[derive(Clone, Default)]
pub enum Route {
    #[default]
    Direct,
    /// The name is resolved on the server. `id` separates the connections of each host in the pool.
    Host {
        id: String,
        dialer: Arc<dyn HostDialer>,
    },
}

#[derive(Debug, Clone, Default)]
pub enum Proxy {
    /// Environment variables and system settings. Never used with [`Route::Host`].
    #[default]
    System,
    None,
    /// "http://", "https://" or "socks5://", with user and password if any.
    Url(Secret),
}

#[derive(Debug, Clone, Default)]
pub enum Body {
    #[default]
    None,
    Bytes(Vec<u8>),
    /// Streamed from the disk.
    File(PathBuf),
    Form(Vec<Part>),
}

#[derive(Debug, Clone)]
pub struct Part {
    pub name: String,
    pub content_type: Option<String>,
    pub content: PartContent,
}

#[derive(Debug, Clone)]
pub enum PartContent {
    Text(String),
    File(PathBuf),
}

/// `params` has the names of `ApiAuth::params`. `Inherit` and `Unsupported` never get here.
#[derive(Debug, Clone, Default)]
pub struct Auth {
    pub kind: hostdeck_core::api::ApiAuthKind,
    pub params: BTreeMap<String, Secret>,
}

#[derive(Debug, Clone)]
pub struct ClientCert {
    pub cert: ApiClientCert,
    pub passphrase: Option<Secret>,
}

#[derive(Clone)]
pub struct Options {
    pub follow_redirects: bool,
    pub max_redirects: u32,
    pub keep_method: bool,
    /// Whole request, except in a stream of events, where it covers up to the headers.
    pub timeout: Option<Duration>,
    pub http_version: ApiHttpVersion,
    pub encode_url: bool,
    pub proxy: Proxy,
    pub route: Route,
    /// Extra authorities, PEM.
    pub ca_pem: String,
    pub client_certs: Vec<ClientCert>,
    /// Certificates approved by the user: "address:port" to "SHA256:...".
    pub trusted: BTreeMap<String, String>,
    /// Kept in memory; the rest of a larger body is discarded and the response is marked.
    pub max_body: u64,
    /// `None` neither sends nor stores cookies.
    pub cookies: Option<Arc<CookieJar>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            follow_redirects: true,
            max_redirects: 10,
            keep_method: false,
            timeout: Some(Duration::from_secs(30)),
            http_version: ApiHttpVersion::Auto,
            encode_url: true,
            proxy: Proxy::System,
            route: Route::Direct,
            ca_pem: String::new(),
            client_certs: Vec::new(),
            trusted: BTreeMap::new(),
            max_body: 100 << 20,
            cookies: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Request {
    pub method: String,
    /// With the query. The scheme may be missing: "http://" for localhost and private addresses on
    /// this computer or on the host, "https://" otherwise.
    pub url: String,
    /// In order, repeated names included. Those the engine adds (`Host`, `Accept`, `User-Agent`,
    /// `Content-Length`...) give way to the ones here; one with an empty value is not sent.
    pub headers: Vec<(String, String)>,
    pub body: Body,
    pub auth: Auth,
    pub options: Options,
    /// Values to replace by `***` in [`ApiSent`], besides those of `auth`.
    pub mask: Vec<Secret>,
}

/// What happens while sending. Called from the task that sends: must not block.
pub trait Observer: Send + Sync {
    fn phase(&self, _phase: ApiPhase) {}
    fn progress(&self, _received: u64, _total: Option<u64>) {}
    /// Headers of a `text/event-stream`; its events come next, until it ends or is cancelled.
    fn streaming(&self, _response: &ApiResponse) {}
    fn event(&self, _event: ApiServerEvent) {}
}
pub struct Quiet;
impl Observer for Quiet {}

/// `response` and `failure` can both exist: a body interrupted halfway.
#[derive(Default)]
pub struct Outcome {
    pub sent: ApiSent,
    pub response: Option<ApiResponse>,
    /// Decompressed.
    pub body: Vec<u8>,
    pub failure: Option<ApiFailure>,
}

mod address;
mod auth;
pub mod body;
mod conn;
mod cookies;
mod date;
mod decode;
mod dial;
mod engine;
#[cfg(test)]
mod hostile;
mod mask;
pub mod oauth2;
mod payload;
mod pem;
pub mod sse;
pub mod stream;
mod tls;
mod wire;
pub use cookies::CookieJar;
pub use engine::Engine;

/// Milliseconds since 1970.
pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
