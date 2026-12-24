use async_trait::async_trait;
use hostdeck_core::{Error, ErrorCode, Result};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use tokio::sync::Mutex;

use super::{SyncProvider, already_exists, http};
use crate::oauth::OAuthSession;

const FOLDER: &str = "application/vnd.google-apps.folder";

/// Google Drive com o escopo `drive.file`: o app só enxerga o que ele mesmo criou.
pub struct GoogleDrive {
    session: OAuthSession,
    folder_name: String,
    /// Dois dispositivos podem criar a pasta ao mesmo tempo, porque o Drive aceita nomes
    /// repetidos. Lê de todas e escreve na mais antiga.
    folders: Mutex<Vec<String>>,
    ids: Mutex<HashMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(default)]
    files: Vec<File>,
    next_page_token: Option<String>,
}
#[derive(Deserialize)]
struct File {
    id: String,
    #[serde(default)]
    name: String,
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

impl GoogleDrive {
    pub fn new(session: OAuthSession, root: &str) -> Self {
        let name = root.trim_matches('/');
        Self {
            session,
            folder_name: if name.is_empty() { "Hostdeck" } else { name }.into(),
            folders: Mutex::default(),
            ids: Mutex::default(),
        }
    }

    fn files_url(&self) -> String {
        format!("{}/drive/v3/files", self.session.endpoints().api)
    }

    async fn query(&self, q: &str) -> Result<Vec<File>> {
        let url = self.files_url();
        let mut files = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let response = http::send(&self.session, |c, t| {
                let r = c.get(&url).bearer_auth(t).query(&[
                    ("q", q),
                    ("fields", "nextPageToken,files(id,name)"),
                    ("orderBy", "createdTime"),
                    ("pageSize", "1000"),
                ]);
                match &token {
                    Some(page) => r.query(&[("pageToken", page)]),
                    None => r,
                }
            })
            .await?;
            let page: Page = http::json(response).await?;
            files.extend(page.files);
            token = page.next_page_token;
            if token.is_none() {
                return Ok(files);
            }
        }
    }

    async fn folders(&self, create: bool) -> Result<Vec<String>> {
        let mut cached = self.folders.lock().await;
        if cached.is_empty() {
            let q = format!(
                "name = {} and mimeType = '{FOLDER}' and trashed = false",
                quote(&self.folder_name)
            );
            *cached = self.query(&q).await?.into_iter().map(|f| f.id).collect();
        }
        if cached.is_empty() && create {
            let url = self.files_url();
            let body = json!({"name": self.folder_name, "mimeType": FOLDER});
            let response = http::send(&self.session, |c, t| {
                c.post(&url).bearer_auth(t).json(&body)
            })
            .await?;
            cached.push(http::json::<File>(response).await?.id);
        }
        Ok(cached.clone())
    }

    async fn find(&self, name: &str) -> Result<Option<String>> {
        if let Some(id) = self.ids.lock().await.get(name) {
            return Ok(Some(id.clone()));
        }
        for folder in self.folders(false).await? {
            let q = format!(
                "name = {} and {} in parents and trashed = false",
                quote(name),
                quote(&folder)
            );
            if let Some(file) = self.query(&q).await?.into_iter().next() {
                return Ok(Some(file.id));
            }
        }
        Ok(None)
    }
}

#[async_trait]
impl SyncProvider for GoogleDrive {
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<()> {
        if self.find(name).await?.is_some() {
            return Err(already_exists());
        }
        let folder = self
            .folders(true)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| Error::not_found("sync folder"))?;
        let url = format!(
            "{}/upload/drive/v3/files?uploadType=multipart&fields=id",
            self.session.endpoints().content
        );
        // multipart/related montado à mão: o do reqwest é form-data. O conteúdo cifrado não
        // tem como conter um limite aleatório de 128 bits.
        let boundary = hostdeck_core::new_id();
        let metadata = json!({"name": name, "parents": [folder]});
        let mut body = format!(
            "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n\
             --{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(&data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let content_type = format!("multipart/related; boundary={boundary}");
        let response = http::send(&self.session, |c, t| {
            c.post(&url)
                .bearer_auth(t)
                .header("Content-Type", &content_type)
                .body(body.clone())
        })
        .await?;
        let file: File = http::json(response).await?;
        self.ids.lock().await.insert(name.to_owned(), file.id);
        Ok(())
    }

    async fn get(&self, name: &str) -> Result<Vec<u8>> {
        let id = self
            .find(name)
            .await?
            .ok_or_else(|| Error::not_found("sync object"))?;
        let url = format!("{}/{id}?alt=media", self.files_url());
        http::bytes(http::send(&self.session, |c, t| c.get(&url).bearer_auth(t)).await?).await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let mut ids = HashMap::new();
        for folder in self.folders(false).await? {
            let q = format!("{} in parents and trashed = false", quote(&folder));
            for file in self.query(&q).await? {
                ids.entry(file.name).or_insert(file.id);
            }
        }
        let names = ids
            .keys()
            .filter(|n| n.starts_with(prefix))
            .cloned()
            .collect();
        *self.ids.lock().await = ids;
        Ok(names)
    }

    async fn delete(&self, name: &str) -> Result<()> {
        // Uma repetição de envio pode ter criado dois arquivos com o mesmo nome.
        while let Some(id) = self.find(name).await? {
            let url = format!("{}/{id}", self.files_url());
            match http::send(&self.session, |c, t| c.delete(&url).bearer_auth(t)).await {
                Err(e) if e.code != ErrorCode::NotFound => return Err(e),
                _ => self.ids.lock().await.remove(name),
            };
        }
        Ok(())
    }
}
