use async_trait::async_trait;
use portopus_core::{Error, ErrorCode, Result};
use reqwest::Url;
use serde::Deserialize;

use super::{SyncProvider, http};
use crate::oauth::OAuthSession;

/// OneDrive through the app folder in Microsoft Graph (`Files.ReadWrite.AppFolder`).
pub struct OneDrive {
    session: OAuthSession,
    root: String,
}

#[derive(Deserialize)]
struct Page {
    value: Vec<Item>,
    #[serde(rename = "@odata.nextLink")]
    next: Option<String>,
}
#[derive(Deserialize)]
struct Item {
    name: String,
    file: Option<serde_json::Value>,
}

impl OneDrive {
    pub fn new(session: OAuthSession, root: &str) -> Self {
        Self {
            session,
            root: root.trim_matches('/').to_owned(),
        }
    }

    /// `approot:/folder/name:suffix`, with the parts typed by the user encoded.
    fn url(&self, name: Option<&str>, suffix: &str) -> Result<Url> {
        let invalid = |_| Error::invalid("invalid OneDrive address");
        let mut url = Url::parse(&self.session.endpoints().api).map_err(invalid)?;
        let parts: Vec<&str> = self
            .root
            .split('/')
            .filter(|p| !p.is_empty())
            .chain(name)
            .collect();
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|()| Error::invalid("invalid OneDrive address"))?;
            path.pop_if_empty()
                .extend(["v1.0", "me", "drive", "special"]);
            if parts.is_empty() {
                path.push("approot");
            } else {
                path.push("approot:");
                if let Some((last, dirs)) = parts.split_last() {
                    path.extend(dirs);
                    path.push(&if suffix.is_empty() {
                        (*last).to_owned()
                    } else {
                        format!("{last}:")
                    });
                }
            }
            if !suffix.is_empty() {
                path.push(suffix);
            }
        }
        Ok(url)
    }
}

#[async_trait]
impl SyncProvider for OneDrive {
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<()> {
        let mut url = self.url(Some(name), "content")?;
        url.query_pairs_mut()
            .append_pair("@microsoft.graph.conflictBehavior", "fail");
        http::send(&self.session, |c, t| {
            c.put(url.clone())
                .bearer_auth(t)
                .header("Content-Type", "application/octet-stream")
                .body(data.clone())
        })
        .await
        .map(drop)
    }

    async fn get(&self, name: &str) -> Result<Vec<u8>> {
        let url = self.url(Some(name), "content")?;
        // Answers with a redirect; reqwest drops the token when the host changes.
        http::bytes(http::send(&self.session, |c, t| c.get(url.clone()).bearer_auth(t)).await?)
            .await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let mut url = self.url(None, "children")?;
        url.query_pairs_mut()
            .append_pair("$select", "name,file")
            .append_pair("$top", "1000");
        let origin = url.origin();
        let mut names = Vec::new();
        loop {
            let response =
                match http::send(&self.session, |c, t| c.get(url.clone()).bearer_auth(t)).await {
                    Ok(r) => r,
                    // The folder only comes into being on the first upload.
                    Err(e) if e.code == ErrorCode::NotFound => return Ok(names),
                    Err(e) => return Err(e),
                };
            let page: Page = http::json(response).await?;
            names.extend(
                page.value
                    .into_iter()
                    .filter(|i| i.file.is_some() && i.name.starts_with(prefix))
                    .map(|i| i.name),
            );
            let Some(next) = page.next else {
                return Ok(names);
            };
            url = Url::parse(&next)
                .ok()
                // The token must not go to another server.
                .filter(|u| u.origin() == origin)
                .ok_or_else(|| Error::new(ErrorCode::Network, "unexpected answer from storage"))?;
        }
    }

    async fn delete(&self, name: &str) -> Result<()> {
        let url = self.url(Some(name), "")?;
        match http::send(&self.session, |c, t| c.delete(url.clone()).bearer_auth(t)).await {
            Err(e) if e.code != ErrorCode::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}
