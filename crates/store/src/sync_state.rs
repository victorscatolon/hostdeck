//! What the `sync` crate needs from the database: outbox, cursors, remote merge and its own state.
use hostdeck_core::Result;
use hostdeck_core::model::EntityKind;
use serde::{Serialize, de::DeserializeOwned};
use sqlx::Row;
use std::collections::{BTreeMap, HashMap};

use crate::api::is_local_secret;
use crate::change::Change;
use crate::writer::{Writer, encode};
use crate::{Store, StoreEvent, db, get_u64, to_i64};

const AAD: &str = "state";

/// Changes ready to send, already combined per record.
pub struct OutboxBatch {
    pub changes: Vec<Change>,
    /// Last row included; hand it back to [`Store::outbox_ack`].
    pub last: i64,
}

impl Writer<'_> {
    async fn state_put<T: Serialize>(&mut self, key: &str, value: &T) -> Result<()> {
        let plain = zeroize::Zeroizing::new(serde_json::to_vec(value)?);
        let data = self.vault.seal(AAD, key, &plain)?;
        sqlx::query("INSERT OR REPLACE INTO state (key, data) VALUES (?, ?)")
            .bind(key)
            .bind(data)
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        Ok(())
    }

    async fn exec(&mut self, sql: &'static str) -> Result<()> {
        sqlx::query(sql).execute(&mut *self.tx).await.map_err(db)?;
        Ok(())
    }

    async fn enqueue_existing(&mut self, only: Option<EntityKind>) -> Result<()> {
        for row in self.rows(only.map(EntityKind::as_str)).await? {
            let record = self.load_row(row).await?;
            if self.syncs(&record.kind, &record.id) {
                self.enqueue(&record).await?;
            }
        }
        Ok(())
    }
}

impl Store {
    /// Encrypted value for the sync's internal use (credentials, key, tokens).
    pub async fn state_get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        self.unlocked()?;
        let row = sqlx::query("SELECT data FROM state WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.0.pool)
            .await
            .map_err(db)?;
        match row {
            Some(row) => {
                let data: Vec<u8> = row.try_get(0).map_err(db)?;
                self.open_json(AAD, key, &data).map(Some)
            }
            None => Ok(None),
        }
    }

    pub async fn state_set<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let mut w = self.writer().await?;
        w.state_put(key, value).await?;
        w.commit().await
    }

    pub async fn state_remove(&self, key: &str) -> Result<()> {
        let _guard = self.0.write.lock().await;
        sqlx::query("DELETE FROM state WHERE key = ?")
            .bind(key)
            .execute(&self.0.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    /// Starts using a repository: resets cursors and outbox, writes `value` to `key` and enqueues
    /// all the syncable state, all in the same transaction. Resending is harmless and guarantees
    /// that nothing done before (or outside) it is lost.
    pub async fn sync_attach<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let mut w = self.writer().await?;
        w.exec("DELETE FROM outbox").await?;
        w.exec("DELETE FROM cursors").await?;
        w.exec("DELETE FROM blob_sync").await?;
        w.state_put(key, value).await?;
        w.set_flag("sync_attached", true).await?;
        w.attached = true;
        w.enqueue_existing(None).await?;
        w.commit().await
    }

    /// Stops recording pending changes and forgets the cursors and the given state keys.
    pub async fn sync_detach(&self, keys: &[&str]) -> Result<()> {
        let mut w = self.writer().await?;
        w.exec("DELETE FROM outbox").await?;
        w.exec("DELETE FROM cursors").await?;
        w.exec("DELETE FROM blob_sync").await?;
        for key in keys {
            sqlx::query("DELETE FROM state WHERE key = ?")
                .bind(*key)
                .execute(&mut *w.tx)
                .await
                .map_err(db)?;
        }
        w.set_flag("sync_attached", false).await?;
        w.event(StoreEvent::Outbox);
        w.commit().await
    }

    pub async fn include_secrets(&self) -> Result<bool> {
        self.meta_flag("include_secrets").await
    }

    /// When turned on, enqueues the secrets that already exist. When turned off, it only stops
    /// sending: what is already at the provider stays there until the key is rotated.
    pub async fn set_include_secrets(&self, enabled: bool) -> Result<()> {
        let mut w = self.writer().await?;
        if w.include_secrets == enabled {
            return Ok(());
        }
        w.set_flag("include_secrets", enabled).await?;
        w.include_secrets = enabled;
        if !enabled {
            sqlx::query("DELETE FROM outbox WHERE kind = ?")
                .bind(EntityKind::Secret.as_str())
                .execute(&mut *w.tx)
                .await
                .map_err(db)?;
        } else if w.attached {
            w.enqueue_existing(Some(EntityKind::Secret)).await?;
        }
        w.event(StoreEvent::Outbox);
        w.commit().await
    }

    pub(crate) async fn meta_flag(&self, key: &str) -> Result<bool> {
        Ok(sqlx::query("SELECT 1 FROM meta WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.0.pool)
            .await
            .map_err(db)?
            .is_some())
    }

    pub async fn pending_ops(&self) -> Result<u32> {
        sqlx::query("SELECT COUNT(*) FROM outbox")
            .fetch_one(&self.0.pool)
            .await
            .and_then(|r| r.try_get(0))
            .map_err(db)
    }

    /// Next pending changes, up to about `max_bytes` of JSON (always at least one).
    pub async fn outbox_batch(&self, max_bytes: usize) -> Result<Option<OutboxBatch>> {
        let vault = self.unlocked()?;
        let mut changes: Vec<Change> = Vec::new();
        let mut index: HashMap<(String, String), usize> = HashMap::new();
        let (mut last, mut size) = (0i64, 0usize);
        'pages: loop {
            let rows = sqlx::query(
                // Few at a time: a note can have megabytes.
                "SELECT seq, uid, data FROM outbox WHERE seq > ? ORDER BY seq LIMIT 16",
            )
            .bind(last)
            .fetch_all(&self.0.pool)
            .await
            .map_err(db)?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                let data: Vec<u8> = row.try_get(2).map_err(db)?;
                if size > 0 && size + data.len() > max_bytes {
                    break 'pages;
                }
                size += data.len();
                last = row.try_get(0).map_err(db)?;
                let uid: String = row.try_get(1).map_err(db)?;
                let change: Change = serde_json::from_slice(&vault.open("outbox", &uid, &data)?)?;
                let key = (change.kind.clone(), change.id.clone());
                match index.get(&key).and_then(|i| changes.get_mut(*i)) {
                    Some(existing) => drop(existing.merge(change)),
                    None => {
                        index.insert(key, changes.len());
                        changes.push(change);
                    }
                }
            }
        }
        Ok((!changes.is_empty()).then_some(OutboxBatch { changes, last }))
    }

    /// Enqueues third-party changes for republication, without touching the records.
    pub async fn outbox_add(&self, changes: &[Change]) -> Result<()> {
        let mut w = self.writer().await?;
        for change in changes {
            w.enqueue(change).await?;
        }
        w.commit().await
    }

    /// Confirms the send: removes the pending changes up to `last` and writes the new state,
    /// atomically.
    pub async fn outbox_ack<T: Serialize>(&self, last: i64, key: &str, value: &T) -> Result<()> {
        let mut w = self.writer().await?;
        sqlx::query("DELETE FROM outbox WHERE seq <= ?")
            .bind(last)
            .execute(&mut *w.tx)
            .await
            .map_err(db)?;
        w.state_put(key, value).await?;
        w.commit().await
    }

    /// Incorporates remote changes and advances the cursor of the source log in the same
    /// transaction. Idempotent and order-independent.
    pub async fn apply_remote(
        &self,
        changes: Vec<Change>,
        cursor: Option<(&str, u64)>,
    ) -> Result<()> {
        let mut w = self.writer().await?;
        for change in changes {
            w.merge_remote(change).await?;
        }
        if let Some((stream, seq)) = cursor {
            sqlx::query(
                "INSERT INTO cursors (stream, seq) VALUES (?, ?)
                 ON CONFLICT (stream) DO UPDATE SET seq = MAX(seq, excluded.seq)",
            )
            .bind(stream)
            .bind(to_i64(seq))
            .execute(&mut *w.tx)
            .await
            .map_err(db)?;
        }
        w.commit().await
    }

    pub async fn cursors(&self) -> Result<BTreeMap<String, u64>> {
        sqlx::query("SELECT stream, seq FROM cursors")
            .fetch_all(&self.0.pool)
            .await
            .map_err(db)?
            .iter()
            .map(|r| Ok((r.try_get(0).map_err(db)?, get_u64(r, 1)?)))
            .collect()
    }

    /// Local tombstones, so that the compaction does not carry secrets already deleted.
    pub async fn tombstones(&self, kind: EntityKind) -> Result<Vec<Change>> {
        let mut w = self.writer().await?;
        let mut out = Vec::new();
        for row in w.rows(Some(kind.as_str())).await? {
            let mut record = w.load_row(row).await?;
            let local = kind == EntityKind::Secret && is_local_secret(&record.id);
            if record.deleted.is_some() && !local {
                record.fields.clear();
                out.push(record);
            }
        }
        Ok(out)
    }

    /// Raw state of all syncable records, in a stable order. For diagnostics and for comparing
    /// replicas.
    pub async fn sync_snapshot(&self) -> Result<Vec<Vec<u8>>> {
        let mut w = self.writer().await?;
        let mut all = w.load_all().await?;
        all.retain(|c| EntityKind::parse(&c.kind).is_none_or(|k| k.syncs(false)));
        all.sort_by(|a, b| (&a.kind, &a.id).cmp(&(&b.kind, &b.id)));
        all.iter().map(|c| Ok(encode(c)?.to_vec())).collect()
    }
}
