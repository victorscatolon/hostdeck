use portopus_core::{Error, ErrorCode, Result};
use reqwest::{Client, RequestBuilder, Response, StatusCode, header::RETRY_AFTER};
use std::time::Duration;

use crate::oauth::OAuthSession;

const ATTEMPTS: u32 = 4;

/// HTTP client with rustls over `ring` and the system's authorities.
// rustls marks `ring` as deprecated for lacking post-quantum algorithms; it is the project's
// default (no aws-lc) and the content is already end-to-end encrypted.
#[allow(deprecated)]
pub(crate) fn client() -> Result<Client> {
    // Fails only if another provider was already installed in the process, and that one works too.
    let _ = rustls::crypto::ring::default_provider().install_default();
    Client::builder()
        .user_agent("Portopus")
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| Error::internal("HTTP client could not be created"))
}

pub(crate) fn network(e: &reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::new(ErrorCode::Timeout, "storage request timed out")
    } else {
        Error::new(ErrorCode::Network, "storage request failed")
    }
}

/// Sends with a token, renewing it once if refused and retrying transient failures. `build`
/// receives the token and is called on every attempt.
pub(crate) async fn send(
    session: &OAuthSession,
    build: impl Fn(&Client, &str) -> RequestBuilder + Send + Sync,
) -> Result<Response> {
    let mut renewed = false;
    let mut attempt = 0;
    loop {
        let token = session.access_token().await?;
        let result = build(session.http(), token.expose()).send().await;
        attempt += 1;
        let retry = attempt < ATTEMPTS;
        let mut wait = Duration::from_millis(250 << attempt);
        match result {
            Ok(r) if r.status().is_success() => return Ok(r),
            Ok(r) if r.status() == StatusCode::UNAUTHORIZED && !renewed => {
                renewed = true;
                session.invalidate(&token).await;
                continue;
            }
            Ok(r) if is_transient(r.status()) && retry => {
                if let Some(secs) = r
                    .headers()
                    .get(RETRY_AFTER)
                    .and_then(|v| v.to_str().ok()?.parse().ok())
                {
                    wait = Duration::from_secs(u64::min(secs, 30));
                }
            }
            Ok(r) => return Err(status_error(r.status())),
            Err(e) if retry && !e.is_builder() => {}
            Err(e) => return Err(network(&e)),
        }
        tokio::time::sleep(wait).await;
    }
}

fn is_transient(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

fn status_error(status: StatusCode) -> Error {
    let code = match status {
        StatusCode::UNAUTHORIZED => ErrorCode::AuthFailed,
        StatusCode::FORBIDDEN => ErrorCode::PermissionDenied,
        StatusCode::NOT_FOUND => ErrorCode::NotFound,
        StatusCode::CONFLICT => ErrorCode::AlreadyExists,
        _ => ErrorCode::Network,
    };
    Error::new(code, format!("storage answered HTTP {}", status.as_u16()))
}

pub(crate) async fn json<T: serde::de::DeserializeOwned>(response: Response) -> Result<T> {
    response
        .json()
        .await
        .map_err(|_| Error::new(ErrorCode::Network, "unexpected answer from storage"))
}

pub(crate) async fn bytes(response: Response) -> Result<Vec<u8>> {
    Ok(response.bytes().await.map_err(|e| network(&e))?.to_vec())
}
