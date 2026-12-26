//! Requests to an engine, with the version of the API that both sides speak.
use crate::client::{Answer, Call, Client, Reply};
use crate::dial::Dial;
use crate::wire::{Failure, Info, Inspect, PodmanSummary, Summary, Version, health, http_date};
use hyper::{Method, StatusCode};
use portopus_core::containers::{ContainerEngine, ContainerItem};
use portopus_core::{Error, ErrorCode, Result};
use serde::de::DeserializeOwned;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, MutexGuard};
use tokio_util::sync::CancellationToken;

/// Version this code was written for. Docker 20.10 speaks up to 1.41, and 29 from 1.44 on.
const PREFERRED: (u32, u32) = (1, 44);
pub(crate) const QUICK: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub(crate) struct Spoken {
    pub engine: ContainerEngine,
    pub version: String,
    prefix: String,
    /// Clock of the engine, in seconds.
    pub now: Option<i64>,
}

pub(crate) struct Api {
    client: Arc<Client>,
    spoken: Mutex<Option<Spoken>>,
}

fn number(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

fn negotiate(version: &Version) -> (u32, u32) {
    let newest = number(&version.api_version).unwrap_or(PREFERRED);
    let oldest = number(&version.min_api_version).unwrap_or(newest);
    PREFERRED.min(newest).max(oldest)
}

/// Part of an address, encoded.
pub(crate) fn segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Id or name of a container, volume or network, ready for an address.
pub(crate) fn name(text: &str) -> Result<String> {
    let valid = text.len() <= 255
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
    if valid {
        Ok(segment(text))
    } else {
        Err(Error::invalid("invalid id or name"))
    }
}

/// Id or reference of an image. Its slashes are part of the address.
pub(crate) fn image_name(text: &str) -> Result<String> {
    let valid = text.len() <= 512
        && text.split('/').all(|part| {
            part.starts_with(|c: char| c.is_ascii_alphanumeric())
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-:@".contains(&b))
        });
    if valid {
        Ok(text.split('/').map(segment).collect::<Vec<_>>().join("/"))
    } else {
        Err(Error::invalid("invalid image"))
    }
}

/// Podman answers 500 to much of what for Docker is a conflict.
fn refusal(answer: &Answer) -> Error {
    let failure: Failure = serde_json::from_slice(&answer.body).unwrap_or_default();
    let said = format!("{} {}", failure.message, failure.cause).to_lowercase();
    let has = |any: &[&str]| any.iter().any(|t| said.contains(t));
    let code = match answer.status {
        StatusCode::BAD_REQUEST => ErrorCode::InvalidInput,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ErrorCode::PermissionDenied,
        StatusCode::NOT_FOUND => ErrorCode::NotFound,
        StatusCode::CONFLICT => ErrorCode::Conflict,
        StatusCode::NOT_IMPLEMENTED => ErrorCode::Unsupported,
        _ if has(&["does not support reading"]) => ErrorCode::Unsupported,
        _ if has(&[
            "state improper",
            "being used",
            "in use",
            "more than one tag",
            "already in progress",
            "has dependent",
        ]) =>
        {
            ErrorCode::Conflict
        }
        _ => ErrorCode::Internal,
    };
    let message = if failure.message.is_empty() {
        format!("the engine answered {}", answer.status)
    } else {
        failure.message.chars().take(1000).collect()
    };
    Error::new(code, message)
}

fn call(method: Method, path: String, timeout: Duration, slow: bool) -> Call {
    Call {
        method,
        path,
        timeout,
        slow,
    }
}

impl Api {
    pub fn new(dial: Arc<dyn Dial>) -> Self {
        Self {
            client: Arc::new(Client::new(dial)),
            spoken: Mutex::default(),
        }
    }

    /// Whoever holds it may be waiting for an engine that does not answer.
    async fn known(&self, cancel: &CancellationToken) -> Result<MutexGuard<'_, Option<Spoken>>> {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(Error::cancelled()),
            guard = self.spoken.lock() => Ok(guard),
        }
    }

    pub async fn refresh(&self, cancel: &CancellationToken) -> Result<Spoken> {
        let mut spoken = self.known(cancel).await?;
        let fresh = self.ask(cancel).await?;
        *spoken = Some(fresh.clone());
        Ok(fresh)
    }

    pub async fn spoken(&self, cancel: &CancellationToken) -> Result<Spoken> {
        let mut spoken = self.known(cancel).await?;
        if let Some(known) = &*spoken {
            return Ok(known.clone());
        }
        let fresh = self.ask(cancel).await?;
        *spoken = Some(fresh.clone());
        Ok(fresh)
    }

    async fn ask(&self, cancel: &CancellationToken) -> Result<Spoken> {
        let request = call(Method::GET, "/version".into(), QUICK, false);
        let answer = self.client.send(&request, cancel).await?;
        if !answer.status.is_success() {
            return Err(refusal(&answer));
        }
        let version: Version = serde_json::from_slice(&answer.body)?;
        let (major, minor) = negotiate(&version);
        let podman = version
            .components
            .iter()
            .any(|c| c.name.to_lowercase().contains("podman"));
        let date = answer.headers.get("date").and_then(|d| d.to_str().ok());
        Ok(Spoken {
            engine: if podman {
                ContainerEngine::Podman
            } else {
                ContainerEngine::Docker
            },
            version: version.version,
            prefix: format!("/v{major}.{minor}"),
            now: date.and_then(http_date),
        })
    }

    /// Any answer that is not an error, which includes "it was already so".
    pub async fn send(
        &self,
        method: Method,
        path: &str,
        timeout: Duration,
        slow: bool,
        cancel: &CancellationToken,
    ) -> Result<Answer> {
        let mut again = true;
        loop {
            let prefix = self.spoken(cancel).await?.prefix;
            let request = call(method.clone(), format!("{prefix}{path}"), timeout, slow);
            let answer = self.client.send(&request, cancel).await?;
            if answer.status.is_success() || answer.status == StatusCode::NOT_MODIFIED {
                return Ok(answer);
            }
            let error = refusal(&answer);
            // The engine was updated meanwhile. It did nothing yet, whatever the request was.
            let outdated =
                error.code == ErrorCode::InvalidInput && error.message.contains("client version");
            if !(outdated && again) {
                return Err(error);
            }
            again = false;
            self.refresh(cancel).await?;
        }
    }

    pub async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<T> {
        let answer = self.send(Method::GET, path, QUICK, false, cancel).await?;
        Ok(serde_json::from_slice(&answer.body)?)
    }

    pub async fn stream(&self, path: &str, cancel: &CancellationToken) -> Result<Reply> {
        let prefix = self.spoken(cancel).await?.prefix;
        self.client
            .stream(&format!("{prefix}{path}"), QUICK, cancel)
            .await?
            .map_err(|answer| refusal(&answer))
    }

    pub async fn containers(&self, cancel: &CancellationToken) -> Result<Vec<Summary>> {
        self.get("/containers/json?all=1", cancel).await
    }

    pub async fn list(&self, cancel: &CancellationToken) -> Result<Vec<ContainerItem>> {
        let podman = self.spoken(cancel).await?.engine == ContainerEngine::Podman;
        let (all, healths) = tokio::join!(self.containers(cancel), async {
            if podman {
                self.podman_health(cancel).await
            } else {
                HashMap::new()
            }
        });
        let mut items: Vec<_> = all?.into_iter().map(Summary::item).collect();
        for item in &mut items {
            if let Some(status) = healths.get(&item.id) {
                item.health = health(status);
            }
        }
        items.sort_by(|a, b| (Reverse(a.created_at), &a.id).cmp(&(Reverse(b.created_at), &b.id)));
        Ok(items)
    }

    /// Without it only the health is missing.
    async fn podman_health(&self, cancel: &CancellationToken) -> HashMap<String, String> {
        let path = "/v4.0.0/libpod/containers/json?all=true";
        let request = call(Method::GET, path.into(), QUICK, false);
        let answer = self.client.send(&request, cancel).await;
        let all: Vec<PodmanSummary> = answer
            .ok()
            .filter(|a| a.status.is_success())
            .and_then(|a| serde_json::from_slice(&a.body).ok())
            .unwrap_or_default();
        all.into_iter().map(|c| (c.id, c.status)).collect()
    }

    pub async fn inspect(&self, id: &str, cancel: &CancellationToken) -> Result<Inspect> {
        self.get(&format!("/containers/{}/json", name(id)?), cancel)
            .await
    }

    pub async fn total_memory(&self, cancel: &CancellationToken) -> Option<u64> {
        let info: Info = self.get("/info", cancel).await.ok()?;
        Some(info.mem_total).filter(|m| *m > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaks_a_version_that_the_engine_accepts() {
        let of = |newest: &str, oldest: &str| {
            negotiate(&Version {
                api_version: newest.into(),
                min_api_version: oldest.into(),
                ..Version::default()
            })
        };
        assert_eq!(of("1.41", "1.12"), (1, 41));
        assert_eq!(of("1.52", "1.44"), (1, 44));
        assert_eq!(of("1.60", "1.50"), (1, 50));
        assert_eq!(of("", ""), PREFERRED);
    }

    #[test]
    fn names_cannot_change_the_address() {
        assert_eq!(name("web-1").unwrap(), "web-1");
        for bad in ["", "..", "a/b", "a?force=1", "a b", "-x", "á"] {
            assert_eq!(
                name(bad).unwrap_err().code,
                ErrorCode::InvalidInput,
                "{bad}"
            );
        }
        assert_eq!(
            image_name("localhost:5000/a/b:1.0").unwrap(),
            "localhost%3A5000/a/b%3A1.0"
        );
        for bad in ["", "a//b", "a/../b", "a?x", "/a", "a/", "a#b", "a%2f"] {
            assert!(image_name(bad).is_err(), "{bad}");
        }
    }
}
