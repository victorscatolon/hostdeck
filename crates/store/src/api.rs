//! What the API client needs besides ordinary records: batches with their secrets, history and
//! cookies.
use hostdeck_core::api::{
    ApiCollection, ApiCookie, ApiEnvironment, ApiExample, ApiFolder, ApiHistoryEntry,
    ApiHistoryItem, ApiLocal, ApiRequest, ApiSpec,
};
use hostdeck_core::model::{Entity, EntityKind};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

use crate::change::Lost;
use crate::entities::decode_entity;
use crate::notes::hex;
use crate::writer::{Writer, decode_row};
use crate::{LOCAL_SECRET, Store, db, to_i64};

const HISTORY_AAD: &str = "apiHistory";
const HISTORY_ITEM_AAD: &str = "apiHistoryItem";
const COOKIES_AAD: &str = "apiCookies";
/// Items kept in the history of the API client; the oldest are discarded.
pub const API_HISTORY_LIMIT: u32 = 2000;
/// Largest total size of that history, encrypted.
pub const API_HISTORY_BYTES: u64 = 128 << 20;

#[derive(Debug, Clone, PartialEq)]
pub enum ApiRecord {
    Collection(ApiCollection),
    Folder(ApiFolder),
    Request(ApiRequest),
    Example(ApiExample),
    Environment(ApiEnvironment),
    Spec(ApiSpec),
    Local(ApiLocal),
}

impl ApiRecord {
    pub fn kind(&self) -> EntityKind {
        match self {
            Self::Collection(_) => EntityKind::ApiCollection,
            Self::Folder(_) => EntityKind::ApiFolder,
            Self::Request(_) => EntityKind::ApiRequest,
            Self::Example(_) => EntityKind::ApiExample,
            Self::Environment(_) => EntityKind::ApiEnvironment,
            Self::Spec(_) => EntityKind::ApiSpec,
            Self::Local(_) => EntityKind::ApiLocal,
        }
    }
    pub fn id(&self) -> &str {
        match self {
            Self::Collection(r) => &r.id,
            Self::Folder(r) => &r.id,
            Self::Request(r) => &r.id,
            Self::Example(r) => &r.id,
            Self::Environment(r) => &r.id,
            Self::Spec(r) => &r.id,
            Self::Local(r) => &r.id,
        }
    }
}

/// Everything here happens in one transaction, or nothing does.
#[derive(Debug, Default)]
pub struct ApiWrite {
    /// With the ids filled in.
    pub save: Vec<ApiRecord>,
    /// What no longer exists is ignored.
    pub delete: Vec<(EntityKind, String)>,
    /// Secrets to create or replace.
    pub secrets: Vec<(String, Secret)>,
    /// Secrets that nothing uses any more.
    pub forget: Vec<String>,
    /// Collections whose history and cookies go away.
    pub purge: Vec<String>,
    /// Request that must still have this [`api_revision`]; otherwise `Conflict`.
    pub expected: Option<(String, String)>,
}

/// Identifies the content of a request, to detect a save over a change that was not seen.
pub fn api_revision(request: &ApiRequest) -> Result<String> {
    Ok(hex(&Sha256::digest(serde_json::to_vec(request)?)[..16]))
}

/// Order and specification are not worth a conflict: the first loses no work and the second only
/// makes sense whole, and the fields of a write win together.
pub(crate) fn settle(kind: EntityKind, lost: &mut Vec<Lost>) {
    match kind {
        EntityKind::ApiSpec => lost.clear(),
        k if k.is_api() => lost.retain(|l| l.field != "sort"),
        _ => {}
    }
}

impl Writer<'_> {
    /// `NotFound` is not an error here.
    async fn delete_if_there(&mut self, kind: EntityKind, id: &str) -> Result<()> {
        match self.delete(kind.as_str(), id).await {
            Err(e) if e.code == ErrorCode::NotFound => Ok(()),
            other => other,
        }
    }

    pub(crate) async fn put_secret(&mut self, id: &str, value: &Secret) -> Result<()> {
        let new = Value::from(value.expose());
        self.edit(EntityKind::Secret.as_str(), id, |raw| {
            let same = raw.and_then(|r| r.get("value")) == Some(&new);
            Ok(if same {
                Map::new()
            } else {
                Map::from_iter([("value".to_owned(), new)])
            })
        })
        .await
        .map(drop)
    }

    async fn purge_collection(&mut self, id: &str) -> Result<()> {
        for (sql, aad) in [
            ("DELETE FROM api_history WHERE collection = ?", HISTORY_AAD),
            ("DELETE FROM api_cookies WHERE collection = ?", COOKIES_AAD),
        ] {
            let key = self.vault.blind_id(aad, id)?;
            sqlx::query(sql)
                .bind(key)
                .execute(&mut *self.tx)
                .await
                .map_err(db)?;
        }
        Ok(())
    }
}

impl Store {
    pub async fn api_write(&self, write: &ApiWrite) -> Result<()> {
        let mut w = self.writer().await?;
        if let Some((id, revision)) = &write.expected {
            let kind = EntityKind::ApiRequest.as_str();
            let current = match w.load(kind, id).await?.and_then(|c| c.view()) {
                Some(fields) => Some(api_revision(&decode_entity(id, fields)?)?),
                None => None,
            };
            if current.as_ref() != Some(revision) {
                return Err(Error::new(
                    ErrorCode::Conflict,
                    "the request changed since it was read",
                ));
            }
        }
        for (id, value) in &write.secrets {
            w.put_secret(id, value).await?;
        }
        for record in &write.save {
            match record {
                ApiRecord::Collection(r) => w.save_record(r).await?,
                ApiRecord::Folder(r) => w.save_record(r).await?,
                ApiRecord::Request(r) => w.save_record(r).await?,
                ApiRecord::Example(r) => w.save_record(r).await?,
                ApiRecord::Environment(r) => w.save_record(r).await?,
                ApiRecord::Spec(r) => w.save_record(r).await?,
                ApiRecord::Local(r) => w.save_record(r).await?,
            }
        }
        for (kind, id) in &write.delete {
            if !kind.is_api() {
                return Err(Error::internal("not a record of the API client"));
            }
            w.delete_if_there(*kind, id).await?;
        }
        for id in &write.forget {
            w.delete_if_there(EntityKind::Secret, id).await?;
        }
        for id in &write.purge {
            w.purge_collection(id).await?;
        }
        w.commit().await
    }

    /// Hands over the records one by one: only one is decrypted at a time.
    pub async fn visit<T: Entity>(&self, mut f: impl FnMut(T)) -> Result<()> {
        let vault = self.unlocked()?;
        let mut last = i64::MIN;
        loop {
            let rows: Vec<SqliteRow> = sqlx::query(
                "SELECT kind, id, data, rowid FROM records
                 WHERE kind = ? AND rowid > ? ORDER BY rowid LIMIT 64",
            )
            .bind(T::KIND.as_str())
            .bind(last)
            .fetch_all(&self.0.pool)
            .await
            .map_err(db)?;
            if rows.is_empty() {
                return Ok(());
            }
            for row in &rows {
                last = row.try_get(3).map_err(db)?;
                let record = decode_row(&vault, row)?;
                if let Some(fields) = record.view() {
                    f(decode_entity(&record.id, fields)?);
                }
            }
        }
    }

    pub async fn api_history_add(&self, entry: &ApiHistoryEntry) -> Result<()> {
        self.api_history_add_limited(entry, API_HISTORY_LIMIT, API_HISTORY_BYTES)
            .await
    }

    async fn api_history_add_limited(
        &self,
        entry: &ApiHistoryEntry,
        limit: u32,
        bytes: u64,
    ) -> Result<()> {
        let id = &entry.item.id;
        if id.is_empty() {
            return Err(Error::invalid("a history entry needs an id"));
        }
        let item = self.seal_json(HISTORY_ITEM_AAD, id, &entry.item)?;
        let data = self.seal_json(HISTORY_AAD, id, entry)?;
        let collection = self
            .unlocked()?
            .blind_id(HISTORY_AAD, &entry.item.collection_id)?;
        let _guard = self.0.write.lock().await;
        let mut tx = self
            .0
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(db)?;
        sqlx::query(
            "INSERT INTO api_history (id, collection, size, item, data) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(collection)
        .bind(to_i64((item.len() + data.len()) as u64))
        .bind(item)
        .bind(data)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        // The newest always stays, whatever its size.
        sqlx::query(
            "DELETE FROM api_history WHERE seq IN (
                SELECT seq FROM (
                    SELECT seq, ROW_NUMBER() OVER w AS n, SUM(size) OVER w AS total
                    FROM api_history WINDOW w AS (ORDER BY seq DESC)
                ) WHERE n > 1 AND (n > ?1 OR total > ?2))",
        )
        .bind(limit)
        .bind(to_i64(bytes))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)
    }

    /// Most recent first. `search` ignores case and looks at the name, the address and the method.
    pub async fn api_history(
        &self,
        collection_id: Option<&str>,
        search: &str,
        limit: u32,
    ) -> Result<Vec<ApiHistoryItem>> {
        let vault = self.unlocked()?;
        let collection = collection_id
            .map(|c| vault.blind_id(HISTORY_AAD, c))
            .transpose()?;
        let words: Vec<String> = search
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let mut out = Vec::new();
        let mut before = i64::MAX;
        loop {
            let rows = sqlx::query(
                "SELECT seq, id, item FROM api_history
                 WHERE seq < ?1 AND (?2 IS NULL OR collection = ?2)
                 ORDER BY seq DESC LIMIT 200",
            )
            .bind(before)
            .bind(collection.as_deref())
            .fetch_all(&self.0.pool)
            .await
            .map_err(db)?;
            if rows.is_empty() {
                return Ok(out);
            }
            for row in rows {
                if out.len() >= limit as usize {
                    return Ok(out);
                }
                before = row.try_get(0).map_err(db)?;
                let id: String = row.try_get(1).map_err(db)?;
                let data: Vec<u8> = row.try_get(2).map_err(db)?;
                let item: ApiHistoryItem = self.open_json(HISTORY_ITEM_AAD, &id, &data)?;
                let text = format!("{} {} {}", item.method, item.name, item.url).to_lowercase();
                if words.iter().all(|w| text.contains(w)) {
                    out.push(item);
                }
            }
        }
    }

    pub async fn api_history_get(&self, id: &str) -> Result<ApiHistoryEntry> {
        self.unlocked()?;
        let data: Vec<u8> = sqlx::query("SELECT data FROM api_history WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.0.pool)
            .await
            .map_err(db)?
            .ok_or_else(|| Error::not_found("history entry"))?
            .try_get(0)
            .map_err(db)?;
        self.open_json(HISTORY_AAD, id, &data)
    }

    pub async fn api_history_clear(&self, collection_id: Option<&str>) -> Result<()> {
        let vault = self.unlocked()?;
        let collection = collection_id
            .map(|c| vault.blind_id(HISTORY_AAD, c))
            .transpose()?;
        let _guard = self.0.write.lock().await;
        sqlx::query("DELETE FROM api_history WHERE ?1 IS NULL OR collection = ?1")
            .bind(collection)
            .execute(&self.0.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    pub async fn api_cookies(&self, collection_id: &str) -> Result<Vec<ApiCookie>> {
        let key = self.unlocked()?.blind_id(COOKIES_AAD, collection_id)?;
        let row = sqlx::query("SELECT data FROM api_cookies WHERE collection = ?")
            .bind(&key)
            .fetch_optional(&self.0.pool)
            .await
            .map_err(db)?;
        match row {
            Some(row) => {
                let data: Vec<u8> = row.try_get(0).map_err(db)?;
                self.open_json(COOKIES_AAD, &key, &data)
            }
            None => Ok(Vec::new()),
        }
    }

    pub async fn api_cookies_set(&self, collection_id: &str, cookies: &[ApiCookie]) -> Result<()> {
        let key = self.unlocked()?.blind_id(COOKIES_AAD, collection_id)?;
        let data = self.seal_json(COOKIES_AAD, &key, &cookies)?;
        let _guard = self.0.write.lock().await;
        let query = if cookies.is_empty() {
            sqlx::query("DELETE FROM api_cookies WHERE collection = ?").bind(key)
        } else {
            sqlx::query("INSERT OR REPLACE INTO api_cookies (collection, data) VALUES (?, ?)")
                .bind(key)
                .bind(data)
        };
        query.execute(&self.0.pool).await.map_err(db)?;
        Ok(())
    }
}

/// Id of a secret that never leaves this device, even when the sync includes the secrets.
pub fn local_secret_id() -> String {
    format!("{LOCAL_SECRET}{}", hostdeck_core::new_id())
}

pub fn is_local_secret(id: &str) -> bool {
    id.starts_with(LOCAL_SECRET)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hostdeck_vault::KdfParams;

    #[tokio::test]
    async fn history_is_limited_by_number_and_by_size() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("h.db")).await.unwrap();
        store
            .create_vault_with(Secret::new("m"), KdfParams::INSECURE_FAST)
            .await
            .unwrap();
        let entry = |i: usize, collection: &str, body: usize| ApiHistoryEntry {
            item: ApiHistoryItem {
                id: format!("h{i}"),
                collection_id: collection.into(),
                name: format!("Request {i}"),
                method: "GET".into(),
                url: format!("https://api.test/items/{i}"),
                ..Default::default()
            },
            request: ApiRequest {
                description: "x".repeat(body),
                ..Default::default()
            },
            ..Default::default()
        };
        for i in 0..8 {
            store
                .api_history_add_limited(&entry(i, "a", 0), 5, 1 << 30)
                .await
                .unwrap();
        }
        let ids = async |c: Option<&str>, search: &str| -> Vec<String> {
            let all = store.api_history(c, search, 50).await.unwrap();
            all.into_iter().map(|i| i.id).collect()
        };
        assert_eq!(ids(None, "").await, ["h7", "h6", "h5", "h4", "h3"]);
        assert_eq!(ids(None, "get ITEMS/6").await, ["h6"]);
        // One that is larger than the whole limit pushes out the others and stays.
        store
            .api_history_add_limited(&entry(8, "b", 50_000), 5, 20_000)
            .await
            .unwrap();
        assert_eq!(ids(None, "").await, ["h8"]);
        store
            .api_history_add_limited(&entry(9, "a", 0), 5, 1 << 20)
            .await
            .unwrap();
        assert_eq!(ids(Some("a"), "").await, ["h9"]);
        let full = store.api_history_get("h8").await.unwrap();
        assert_eq!(full.request.description.len(), 50_000);
        store.api_history_clear(Some("a")).await.unwrap();
        assert_eq!(ids(None, "").await, ["h8"]);
        store.api_history_clear(None).await.unwrap();
        assert!(ids(None, "").await.is_empty());
        store.lock();
        assert!(store.api_history(None, "", 1).await.is_err());
        assert!(store.api_history_get("h8").await.is_err());
    }
}
