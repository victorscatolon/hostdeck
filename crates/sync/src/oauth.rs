//! OAuth 2.0 with PKCE in the system browser and loopback redirect (RFC 8252).
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures::future::BoxFuture;
use hostdeck_core::sync::OAuthService;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;

use crate::provider::http;

/// Time for the user to complete the authorization in the browser.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

/// Called whenever the service replaces the refresh token (OneDrive does so on every use).
pub type TokenSaver = Arc<dyn Fn(Secret) -> BoxFuture<'static, Result<()>> + Send + Sync>;

/// The app's registration with a service. See `docs/oauth-setup.md`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthClient {
    pub client_id: String,
    /// Google requires a "secret" for installed apps too; it is not confidential.
    #[serde(default)]
    pub client_secret: Option<Secret>,
    /// Fixed redirect port. Dropbox only accepts registered addresses with the exact port.
    #[serde(default)]
    pub redirect_port: Option<u16>,
    /// Replaces the service's addresses (tests and national clouds).
    #[serde(default)]
    pub endpoints: Option<Endpoints>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    pub api: String,
    /// Upload and download host.
    pub content: String,
}

/// Configuration injected by the app. An absent service is unavailable.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OAuthClients {
    pub google_drive: Option<OAuthClient>,
    pub dropbox: Option<OAuthClient>,
    pub one_drive: Option<OAuthClient>,
}

impl OAuthClients {
    fn slot(&self, service: OAuthService) -> Option<&OAuthClient> {
        match service {
            OAuthService::GoogleDrive => &self.google_drive,
            OAuthService::Dropbox => &self.dropbox,
            OAuthService::OneDrive => &self.one_drive,
        }
        .as_ref()
        .filter(|c| !c.client_id.is_empty())
    }

    pub fn configured(&self) -> Vec<OAuthService> {
        [
            OAuthService::GoogleDrive,
            OAuthService::Dropbox,
            OAuthService::OneDrive,
        ]
        .into_iter()
        .filter(|s| self.slot(*s).is_some())
        .collect()
    }

    pub fn get(&self, service: OAuthService) -> Result<&OAuthClient> {
        self.slot(service).ok_or_else(|| {
            Error::new(
                ErrorCode::Unsupported,
                "this build has no client id for the service",
            )
        })
    }
}

/// Port registered with Dropbox when the configuration does not set another.
pub const DROPBOX_REDIRECT_PORT: u16 = 48653;

struct Service {
    endpoints: Endpoints,
    scope: &'static str,
    extra: &'static [(&'static str, &'static str)],
    redirect_host: &'static str,
    default_port: u16,
}

fn service(kind: OAuthService) -> Service {
    let endpoints = |authorize: &str, token: &str, api: &str, content: &str| Endpoints {
        authorize: authorize.into(),
        token: token.into(),
        api: api.into(),
        content: content.into(),
    };
    match kind {
        OAuthService::GoogleDrive => Service {
            endpoints: endpoints(
                "https://accounts.google.com/o/oauth2/v2/auth",
                "https://oauth2.googleapis.com/token",
                "https://www.googleapis.com",
                "https://www.googleapis.com",
            ),
            scope: "https://www.googleapis.com/auth/drive.file",
            // Without `prompt=consent`, Google only returns a refresh token on the first
            // authorization.
            extra: &[("access_type", "offline"), ("prompt", "consent")],
            redirect_host: "127.0.0.1",
            default_port: 0,
        },
        OAuthService::Dropbox => Service {
            endpoints: endpoints(
                "https://www.dropbox.com/oauth2/authorize",
                "https://api.dropboxapi.com/oauth2/token",
                "https://api.dropboxapi.com",
                "https://content.dropboxapi.com",
            ),
            scope: "files.metadata.read files.content.read files.content.write",
            extra: &[("token_access_type", "offline")],
            redirect_host: "localhost",
            default_port: DROPBOX_REDIRECT_PORT,
        },
        OAuthService::OneDrive => Service {
            endpoints: endpoints(
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
                "https://login.microsoftonline.com/common/oauth2/v2.0/token",
                "https://graph.microsoft.com",
                "https://graph.microsoft.com",
            ),
            scope: "Files.ReadWrite.AppFolder offline_access",
            extra: &[],
            // Microsoft ignores the port only for "localhost".
            redirect_host: "localhost",
            default_port: 0,
        },
    }
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: Secret,
    #[serde(default)]
    refresh_token: Option<Secret>,
    #[serde(default)]
    expires_in: Option<u64>,
}

pub(crate) fn expired() -> Error {
    Error::new(ErrorCode::AuthFailed, "cloud authorization is required")
        .with_detail(crate::detail::OAUTH_EXPIRED)
}

async fn request_token(
    http: &Client,
    url: &str,
    client: &OAuthClient,
    fields: &[(&str, &str)],
) -> Result<TokenAnswer> {
    let mut form = fields.to_vec();
    form.push(("client_id", &client.client_id));
    if let Some(secret) = &client.client_secret {
        form.push(("client_secret", secret.expose()));
    }
    let response = http
        .post(url)
        .form(&form)
        .send()
        .await
        .map_err(|e| http::network(&e))?;
    match response.status() {
        s if s.is_success() => http::json(response).await,
        // Revoked or expired token, or invalid code.
        StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED => Err(expired()),
        s => Err(Error::new(
            ErrorCode::Network,
            format!("authorization server answered HTTP {}", s.as_u16()),
        )),
    }
}

fn random_token() -> Result<Secret> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| Error::internal("system random source unavailable"))?;
    Ok(Secret::new(URL_SAFE_NO_PAD.encode(bytes)))
}

/// Runs the complete authorization and returns the refresh token.
///
/// `open_url` must open the address in the system browser, never in one of the app's WebViews.
pub async fn authorize(
    kind: OAuthService,
    client: &OAuthClient,
    open_url: impl FnOnce(&str) -> Result<()> + Send,
    cancel: &CancellationToken,
) -> Result<Secret> {
    let service = service(kind);
    let endpoints = client.endpoints.as_ref().unwrap_or(&service.endpoints);
    let port = client.redirect_port.unwrap_or(service.default_port);
    let listener = TcpListener::bind(("127.0.0.1", port)).await.map_err(|e| {
        Error::new(
            ErrorCode::Io,
            format!("could not listen on the redirect port {port}: {}", e.kind()),
        )
    })?;
    let port = listener.local_addr()?.port();
    // "localhost" may resolve to IPv6 first; without support for it, the browser uses IPv4.
    let listener6 = TcpListener::bind(("::1", port)).await.ok();
    let redirect = format!("http://{}:{port}/callback", service.redirect_host);

    let verifier = random_token()?;
    let state = random_token()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.expose()));
    let mut url = Url::parse(&endpoints.authorize)
        .map_err(|_| Error::invalid("invalid authorization address"))?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &client.client_id)
        .append_pair("redirect_uri", &redirect)
        .append_pair("scope", service.scope)
        .append_pair("state", state.expose())
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .extend_pairs(service.extra);
    open_url(url.as_str())?;

    let code = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::cancelled()),
        r = tokio::time::timeout(LOGIN_TIMEOUT, wait_for_code(listener, listener6, &state)) => {
            r.map_err(|_| Error::new(ErrorCode::Timeout, "authorization was not completed"))??
        }
    };
    let http = http::client()?;
    let fields = [
        ("grant_type", "authorization_code"),
        ("code", code.expose()),
        ("redirect_uri", &redirect),
        ("code_verifier", verifier.expose()),
    ];
    let answer = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::cancelled()),
        r = request_token(&http, &endpoints.token, client, &fields) => r?,
    };
    answer.refresh_token.ok_or_else(|| {
        Error::new(
            ErrorCode::AuthFailed,
            "the service did not grant offline access",
        )
    })
}

/// Serves the browser until the redirect with the right `state` arrives. Each connection runs
/// separately because browsers open speculative connections that never send anything.
async fn wait_for_code(v4: TcpListener, v6: Option<TcpListener>, state: &Secret) -> Result<Secret> {
    let (tx, mut rx) = mpsc::channel(4);
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        let accept6 = async {
            match &v6 {
                Some(l) => l.accept().await,
                None => std::future::pending().await,
            }
        };
        let stream = tokio::select! {
            Some(result) = rx.recv() => {
                // Lets the completion page finish being sent.
                return result;
            }
            r = v4.accept() => r?.0,
            r = accept6 => r?.0,
        };
        let (tx, state) = (tx.clone(), state.clone());
        tasks.spawn(async move {
            let answer = tokio::time::timeout(Duration::from_secs(10), serve(stream, &state)).await;
            if let Ok(Some(result)) = answer {
                let _ = tx.send(result).await;
            }
        });
    }
}

/// `None` for requests that are not the expected redirect (favicon, wrong `state`).
async fn serve(mut stream: TcpStream, state: &Secret) -> Option<Result<Secret>> {
    let mut data = Vec::new();
    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
        let mut chunk = [0u8; 2048];
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 || data.len() > 16 * 1024 {
            return None;
        }
        data.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8(data).ok()?;
    let target = head.strip_prefix("GET ")?.split(' ').next()?;
    let url = Url::parse("http://localhost").ok()?.join(target).ok()?;
    let get = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    };
    let result = if url.path() != "/callback" || get("state").as_deref() != Some(state.expose()) {
        None
    } else if let Some(code) = get("code") {
        Some(Ok(Secret::new(code)))
    } else {
        Some(Err(Error::new(
            ErrorCode::AuthFailed,
            "authorization was denied",
        )))
    };
    let (status, text) = match &result {
        Some(Ok(_)) => (
            "200 OK",
            "Authorization complete. You can return to Hostdeck.",
        ),
        Some(Err(_)) => (
            "200 OK",
            "Authorization denied. You can return to Hostdeck.",
        ),
        None => ("404 Not Found", "Not found"),
    };
    let body = format!("<!doctype html><title>Hostdeck</title><p>{text}</p>");
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    // The code has already been received: failing to show the page does not invalidate the
    // authorization.
    let _ = stream.write_all(answer.as_bytes()).await;
    let _ = stream.shutdown().await;
    result
}

/// Access token renewed on demand.
pub struct OAuthSession {
    http: Client,
    client: OAuthClient,
    endpoints: Endpoints,
    save: TokenSaver,
    tokens: Mutex<Tokens>,
}

struct Tokens {
    refresh: Secret,
    access: Option<(Secret, Instant)>,
}

impl OAuthSession {
    pub fn new(
        kind: OAuthService,
        client: OAuthClient,
        refresh_token: Secret,
        save: TokenSaver,
    ) -> Result<Self> {
        let endpoints = client
            .endpoints
            .clone()
            .unwrap_or_else(|| service(kind).endpoints);
        Ok(Self {
            http: http::client()?,
            client,
            endpoints,
            save,
            tokens: Mutex::new(Tokens {
                refresh: refresh_token,
                access: None,
            }),
        })
    }

    pub(crate) fn http(&self) -> &Client {
        &self.http
    }

    pub(crate) fn endpoints(&self) -> &Endpoints {
        &self.endpoints
    }

    pub(crate) async fn access_token(&self) -> Result<Secret> {
        // The lock covers the renewal: concurrent requests do not spend the same refresh token.
        let mut tokens = self.tokens.lock().await;
        if let Some((token, until)) = &tokens.access
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let fields = [
            ("grant_type", "refresh_token"),
            ("refresh_token", tokens.refresh.expose()),
        ];
        let answer =
            request_token(&self.http, &self.endpoints.token, &self.client, &fields).await?;
        if let Some(new) = answer.refresh_token
            && new != tokens.refresh
        {
            tokens.refresh = new.clone();
            (self.save)(new).await?;
        }
        // Renews one minute before expiry.
        let life = Duration::from_secs(answer.expires_in.unwrap_or(3600).saturating_sub(60));
        tokens.access = Some((answer.access_token.clone(), Instant::now() + life));
        Ok(answer.access_token)
    }

    /// Discards the refused token, if it is still the current one.
    pub(crate) async fn invalidate(&self, token: &Secret) {
        let mut tokens = self.tokens.lock().await;
        if tokens.access.as_ref().is_some_and(|(t, _)| t == token) {
            tokens.access = None;
        }
    }
}
