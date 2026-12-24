use hostdeck_core::Result;
use hostdeck_core::model::EntityKind;
use hostdeck_vault::Vault;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{Row, Sqlite, Transaction};
use std::collections::VecDeque;
use std::sync::Arc;
use zeroize::Zeroizing;

use crate::blobs::{LIVE_FILES, NoteContent, contents_of, open_chunk};
use crate::change::{Change, wipe};
use crate::known_hosts;
use crate::writer::decode_row;
use crate::{Store, db, to_i64};

/// Plaintext record, without clocks, for backup. Contains secrets: it may only leave here
/// encrypted.
#[derive(Serialize, Deserialize)]
pub struct PlainRecord {
    pub kind: String,
    pub id: String,
    pub fields: Map<String, Value>,
}

impl Drop for PlainRecord {
    fn drop(&mut self) {
        self.fields.values_mut().for_each(wipe);
    }
}

/// Reads the database as it was when opened, piece by piece and without holding back writes.
pub struct BackupReader {
    tx: Transaction<'static, Sqlite>,
    vault: Arc<Vault>,
    /// Records not read yet.
    rows: VecDeque<i64>,
}

impl BackupReader {
    /// Contents of attachments in use that are on this device.
    pub async fn contents(&mut self) -> Result<Vec<NoteContent>> {
        let rows = sqlx::query(LIVE_FILES)
            .fetch_all(&mut *self.tx)
            .await
            .map_err(db)?;
        let mut out = Vec::new();
        for content in contents_of(&self.vault, &rows)?.into_values() {
            if self.chunks(&content.id).await? > 0 {
                out.push(content);
            }
        }
        Ok(out)
    }

    async fn chunks(&mut self, id: &str) -> Result<i64> {
        sqlx::query("SELECT COUNT(*) FROM blobs WHERE id = ?")
            .bind(id)
            .fetch_one(&mut *self.tx)
            .await
            .and_then(|r| r.try_get(0))
            .map_err(db)
    }

    /// Piece `index` of a content; `None` past the end.
    pub async fn chunk(&mut self, id: &str, index: usize) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let total = usize::try_from(self.chunks(id).await?).unwrap_or(0);
        if index >= total {
            return Ok(None);
        }
        let row = sqlx::query("SELECT data FROM blobs WHERE id = ? AND chunk = ?")
            .bind(id)
            .bind(to_i64(index as u64))
            .fetch_optional(&mut *self.tx)
            .await
            .map_err(db)?;
        open_chunk(&self.vault, id, index, index + 1 == total, row).map(Some)
    }

    /// Next existing records, up to about `max_bytes` (always at least one). `None` at the end.
    pub async fn records(&mut self, max_bytes: usize) -> Result<Option<Vec<PlainRecord>>> {
        let (mut out, mut size) = (Vec::new(), 0);
        while size < max_bytes
            && let Some(rowid) = self.rows.pop_front()
        {
            let row =
                sqlx::query("SELECT kind, id, data, length(data) FROM records WHERE rowid = ?")
                    .bind(rowid)
                    .fetch_one(&mut *self.tx)
                    .await
                    .map_err(db)?;
            let len: i64 = row.try_get(3).map_err(db)?;
            let record = decode_row(&self.vault, &row)?;
            if let Some(record) = plain(&record) {
                size += usize::try_from(len).unwrap_or(0);
                out.push(record);
            }
        }
        Ok((!out.is_empty()).then_some(out))
    }
}

fn plain(record: &Change) -> Option<PlainRecord> {
    Some(PlainRecord {
        kind: record.kind.clone(),
        id: record.id.clone(),
        fields: record.view()?,
    })
}

impl Store {
    pub async fn backup_reader(&self) -> Result<BackupReader> {
        let vault = self.unlocked()?;
        let mut tx = self.0.pool.begin().await.map_err(db)?;
        // The first read fixes what the transaction sees.
        let rows = sqlx::query("SELECT rowid FROM records ORDER BY rowid")
            .fetch_all(&mut *tx)
            .await
            .map_err(db)?
            .iter()
            .map(|row| row.try_get(0).map_err(db))
            .collect::<Result<_>>()?;
        Ok(BackupReader { tx, vault, rows })
    }

    /// All existing records, including secrets, workspaces and server keys.
    pub async fn export_records(&self) -> Result<Vec<PlainRecord>> {
        let mut w = self.writer().await?;
        Ok(w.load_all().await?.iter().filter_map(plain).collect())
    }

    /// Restores the records as new edits: the backup's content prevails, even over deletions, and
    /// whatever is not in it is kept. Returns how many changed.
    pub async fn import_records(&self, records: Vec<PlainRecord>) -> Result<usize> {
        let mut w = self.writer().await?;
        let mut changed = 0;
        for mut record in records {
            let fields = std::mem::take(&mut record.fields);
            let kind = EntityKind::parse(&record.kind);
            if kind == Some(EntityKind::SyncConfig) {
                continue;
            }
            let known_host = kind == Some(EntityKind::KnownHost);
            if known_host {
                // The id depends on the key of the source vault.
                let address = fields.get("address").and_then(Value::as_str);
                let port = fields.get("port").and_then(Value::as_u64);
                let (Some(address), Some(Ok(port))) = (address, port.map(u16::try_from)) else {
                    continue;
                };
                record.id = known_hosts::record_id(&w.vault, address, port)?;
            }
            let edited = w
                .edit(&record.kind, &record.id, |raw| {
                    Ok(match raw {
                        // A key already accepted here is not replaced by a file.
                        Some(_) if known_host => Map::new(),
                        Some(raw) => fields
                            .into_iter()
                            .filter(|(k, v)| raw.get(k) != Some(v))
                            .collect(),
                        None => fields,
                    })
                })
                .await?;
            changed += usize::from(edited);
        }
        w.commit().await?;
        Ok(changed)
    }
}
