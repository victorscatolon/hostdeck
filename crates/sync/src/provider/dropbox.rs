use async_trait::async_trait;
use hostdeck_core::{ErrorCode, Result};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{SyncProvider, http};
use crate::oauth::OAuthSession;

/// Dropbox com acesso do tipo "App folder": caminhos relativos à pasta do app.
pub struct Dropbox {
    session: OAuthSession,
    root: String,
}

#[derive(Deserialize)]
struct Page {
    entries: Vec<Entry>,
    cursor: String,
    has_more: bool,
}
#[derive(Deserialize)]
struct Entry {
    #[serde(rename = ".tag")]
    tag: String,
    name: String,
}

impl Dropbox {
    pub fn new(session: OAuthSession, root: &str) -> Self {
        let root = match root.trim_matches('/') {
            "" => String::new(),
            root => format!("/{root}"),
        };
        Self { session, root }
    }

    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.root)
    }

    async fn call(&self, method: &str, body: &Value) -> Result<reqwest::Response> {
        let url = format!("{}/2/files/{method}", self.session.endpoints().api);
        http::send(&self.session, |c, t| c.post(&url).bearer_auth(t).json(body)).await
    }
}

/// O Dropbox responde 409 a qualquer erro da rota. Nas chamadas em que só "não encontrado" é
/// possível na prática, traduz para isso.
fn missing(mut e: hostdeck_core::Error) -> hostdeck_core::Error {
    if e.code == ErrorCode::AlreadyExists {
        e.code = ErrorCode::NotFound;
    }
    e
}

/// Argumento em cabeçalho HTTP precisa ser ASCII.
fn header_json(v: &Value) -> String {
    v.to_string()
        .chars()
        .map(|c| {
            if c.is_ascii() {
                c.to_string()
            } else {
                let mut units = [0; 2];
                c.encode_utf16(&mut units)
                    .iter()
                    .map(|u| format!("\\u{u:04x}"))
                    .collect()
            }
        })
        .collect()
}

#[async_trait]
impl SyncProvider for Dropbox {
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<()> {
        let url = format!("{}/2/files/upload", self.session.endpoints().content);
        let arg = header_json(&json!({
            "path": self.path(name), "mode": "add", "autorename": false,
            "mute": true, "strict_conflict": true,
        }));
        http::send(&self.session, |c, t| {
            c.post(&url)
                .bearer_auth(t)
                .header("Dropbox-API-Arg", &arg)
                .header("Content-Type", "application/octet-stream")
                .body(data.clone())
        })
        .await
        .map(drop)
    }

    async fn get(&self, name: &str) -> Result<Vec<u8>> {
        let url = format!("{}/2/files/download", self.session.endpoints().content);
        let arg = header_json(&json!({"path": self.path(name)}));
        let response = http::send(&self.session, |c, t| {
            c.post(&url).bearer_auth(t).header("Dropbox-API-Arg", &arg)
        })
        .await
        .map_err(missing)?;
        http::bytes(response).await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let first = json!({"path": self.root, "limit": 2000});
        let mut response = match self.call("list_folder", &first).await.map_err(missing) {
            Ok(r) => r,
            Err(e) if e.code == ErrorCode::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut names = Vec::new();
        loop {
            let page: Page = http::json(response).await?;
            names.extend(
                page.entries
                    .into_iter()
                    .filter(|e| e.tag == "file" && e.name.starts_with(prefix))
                    .map(|e| e.name),
            );
            if !page.has_more {
                return Ok(names);
            }
            response = self
                .call("list_folder/continue", &json!({"cursor": page.cursor}))
                .await?;
        }
    }

    async fn delete(&self, name: &str) -> Result<()> {
        match self
            .call("delete_v2", &json!({"path": self.path(name)}))
            .await
            .map_err(missing)
        {
            Err(e) if e.code != ErrorCode::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_argument_is_ascii_json() {
        let v = json!({"path": "/Cópia 🗂"});
        let h = header_json(&v);
        assert!(h.is_ascii());
        assert_eq!(serde_json::from_str::<Value>(&h).unwrap(), v);
    }
}
