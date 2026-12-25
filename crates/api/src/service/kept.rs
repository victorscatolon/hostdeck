//! What stays after a request: its response, cookies and history.
use super::send::lock;
use super::{Api, blocking};
use crate::responses::Kept;
use hostdeck_core::api::*;
use hostdeck_core::{Error, ErrorCode, Result};
use hostdeck_formats::{openapi, schema_check::Checker};
use hostdeck_http::CookieJar;
use std::path::Path;
use std::sync::Arc;

/// Name of the test added when the collection has a specification.
const SPEC_TEST: &str = "Response matches the specification";
const SPEC_PROBLEMS: usize = 10;
/// Characters of a body in one answer to the screen.
const MAX_TEXT: u32 = 16 << 20;

/// Page for the isolated window.
pub struct ApiPreview {
    pub html: Vec<u8>,
    pub content_type: String,
    /// Written by `pm.visualizer`: its own scripts may run. Those of a response never do.
    pub visualizer: bool,
}

/// Specification read last. `None` if it cannot be read.
pub(super) struct SpecChecker {
    collection_id: String,
    checker: Option<Arc<Checker>>,
}

impl Api {
    pub(super) async fn jar(&self, collection_id: &str) -> Result<Arc<CookieJar>> {
        self.shelf(collection_id).await?;
        if let Some(jar) = lock(&self.0.jars).get(collection_id) {
            return Ok(jar.clone());
        }
        let open = self.until_locked();
        let saved = self.0.store.api_cookies(collection_id).await?;
        let mut jars = lock(&self.0.jars);
        // Locked while it was being read: it must not be left behind.
        if open.is_cancelled() {
            return Err(super::locked());
        }
        let jar = jars
            .entry(collection_id.to_owned())
            .or_insert_with(|| Arc::new(CookieJar::new(saved)));
        Ok(jar.clone())
    }

    pub(super) async fn save_cookies(&self, collection_id: &str) {
        let jar = lock(&self.0.jars).get(collection_id).cloned();
        if let Some(jar) = jar
            && let Err(e) = self
                .0
                .store
                .api_cookies_set(collection_id, &jar.snapshot())
                .await
        {
            tracing::warn!(code = ?e.code, "cookies were not saved");
        }
    }

    pub(super) fn forget_cookies(&self, collection_id: &str) {
        lock(&self.0.jars).remove(collection_id);
    }

    pub async fn cookies(&self, collection_id: &str) -> Result<Vec<ApiCookie>> {
        let mut out = self.jar(collection_id).await?.list();
        out.sort_by(|a, b| (&a.domain, &a.path, &a.name).cmp(&(&b.domain, &b.path, &b.name)));
        Ok(out)
    }

    pub async fn cookie_set(&self, collection_id: &str, cookie: ApiCookie) -> Result<()> {
        let jar = self.jar(collection_id).await?;
        jar.set(cookie)?;
        self.0
            .store
            .api_cookies_set(collection_id, &jar.snapshot())
            .await
    }

    /// `None` deletes all.
    pub async fn cookie_delete(
        &self,
        collection_id: &str,
        cookie: Option<&ApiCookie>,
    ) -> Result<()> {
        let jar = self.jar(collection_id).await?;
        match cookie {
            Some(cookie) => jar.remove(cookie),
            None => jar.clear(),
        }
        self.0
            .store
            .api_cookies_set(collection_id, &jar.snapshot())
            .await
    }

    pub async fn history(
        &self,
        collection_id: Option<&str>,
        search: &str,
        limit: u32,
    ) -> Result<Vec<ApiHistoryItem>> {
        self.0.store.api_history(collection_id, search, limit).await
    }
    pub async fn history_get(&self, id: &str) -> Result<ApiHistoryEntry> {
        self.0.store.api_history_get(id).await
    }
    pub async fn history_clear(&self, collection_id: Option<&str>) -> Result<()> {
        self.0.store.api_history_clear(collection_id).await
    }

    async fn kept(&self, response_id: &str) -> Result<Arc<Kept>> {
        self.ready().await?;
        lock(&self.0.responses).get(response_id)
    }

    /// Formatted, filtered by JSONPath or XPath, and cut at `limit` characters.
    pub async fn response_text(
        &self,
        response_id: &str,
        pretty: bool,
        filter: &str,
        limit: u32,
    ) -> Result<ApiBodyText> {
        let kept = self.kept(response_id).await?;
        let filter = filter.to_owned();
        let limit = limit.min(MAX_TEXT) as usize;
        blocking(move || {
            let kind = &kept.response.content_type;
            hostdeck_http::body::render(&kept.body, kind, pretty, &filter, limit)
        })
        .await
    }

    pub async fn response_bytes(&self, response_id: &str) -> Result<Vec<u8>> {
        Ok(self.kept(response_id).await?.body.clone())
    }

    pub async fn response_save(&self, response_id: &str, path: &Path) -> Result<()> {
        let kept = self.kept(response_id).await?;
        let path = path.to_path_buf();
        blocking(move || crate::disk::write(&path, &kept.body)).await
    }

    pub fn response_close(&self, response_id: &str) {
        lock(&self.0.responses).close(response_id);
    }

    pub async fn response_preview(&self, response_id: &str) -> Result<ApiPreview> {
        let kept = self.kept(response_id).await?;
        if let Some(html) = &kept.visualizer {
            return Ok(ApiPreview {
                html: html.clone().into_bytes(),
                content_type: "text/html; charset=utf-8".into(),
                visualizer: true,
            });
        }
        if kept.response.language != ApiLanguage::Html {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "the response is not a page",
            ));
        }
        Ok(ApiPreview {
            html: kept.body.clone(),
            // The type may come from the content, when the server does not say it.
            content_type: match kept.response.content_type.as_str() {
                t if t.to_ascii_lowercase().contains("html") => t.to_owned(),
                _ => "text/html; charset=utf-8".into(),
            },
            visualizer: false,
        })
    }

    async fn checker(&self, collection_id: &str) -> Result<Option<Arc<Checker>>> {
        if let Some(found) = lock(&self.0.checker).as_ref()
            && found.collection_id == collection_id
        {
            return Ok(found.checker.clone());
        }
        let open = self.until_locked();
        let checker = match self.0.get::<ApiSpec>(collection_id).await? {
            Some(spec) => blocking(move || Ok(Checker::new(&spec.text).ok().map(Arc::new))).await?,
            None => None,
        };
        let mut cache = lock(&self.0.checker);
        if !open.is_cancelled() {
            *cache = Some(SpecChecker {
                collection_id: collection_id.to_owned(),
                checker: checker.clone(),
            });
        }
        Ok(checker)
    }

    pub(super) fn forget_spec(&self) {
        *lock(&self.0.checker) = None;
    }

    /// Whether the response is as the specification says, in a collection created from one.
    pub(super) async fn check_spec(
        &self,
        request: &ApiRequest,
        response: &ApiResponse,
        body: &[u8],
    ) -> Option<ApiTest> {
        let operation = openapi::operation_key(request)?.to_owned();
        if response.truncated {
            return None;
        }
        let checker = self.checker(&request.collection_id).await.ok()??;
        let (status, kind, body) = (
            response.status,
            response.content_type.clone(),
            body.to_vec(),
        );
        let found = blocking(move || {
            let text = hostdeck_http::body::decode_text(&body, &kind, false);
            // A binary body has no schema to follow; the status is still checked.
            checker.check(
                &operation,
                status,
                &kind,
                text.as_deref().unwrap_or_default(),
            )
        })
        .await
        .ok()?;
        let message = found
            .iter()
            .take(SPEC_PROBLEMS)
            .map(|p| match p.pointer.as_str() {
                "" => p.message.clone(),
                at => format!("{at}: {}", p.message),
            })
            .collect::<Vec<_>>()
            .join("\n");
        Some(ApiTest {
            name: SPEC_TEST.into(),
            status: if found.is_empty() {
                ApiTestStatus::Passed
            } else {
                ApiTestStatus::Failed
            },
            message: (!found.is_empty()).then_some(message),
        })
    }
}
