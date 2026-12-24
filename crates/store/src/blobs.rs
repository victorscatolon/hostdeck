//! Content of the attachments, in encrypted chunks, and what the sync needs to know about it.
use hostdeck_core::{Error, ErrorCode, Result};
use hostdeck_vault::Vault;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection, SqlitePool};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

use crate::conflicts::conflict_contents;
use crate::notes::hex;
use crate::writer::{Writer, decode_row};
use crate::{Store, StoreEvent, db, get_u64, to_i64};

const AAD: &str = "blob";
/// Every chunk has this size, except the last.
const CHUNK: usize = 1024 * 1024;

/// Content in use.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NoteContent {
    /// 32 hexadecimal digits.
    pub id: String,
    pub size: u64,
    pub sha256: String,
    /// Live records that refer to it. Empty when only an open conflict does.
    pub files: Vec<String>,
}

/// Where the sync repository has a content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlobState {
    /// Not known to be there.
    Pending,
    /// In this device's stream, confirmed.
    Sent,
    /// In another device's stream.
    Stored,
}

impl BlobState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "",
            Self::Sent => "sent",
            Self::Stored => "stored",
        }
    }
}

/// Order and end are authenticated: a missing or swapped chunk does not open.
fn chunk_id(id: &str, index: usize, last: bool) -> String {
    format!("{id}/{index}/{}", u8::from(last))
}

pub(crate) fn open_chunk(
    vault: &Vault,
    id: &str,
    index: usize,
    last: bool,
    row: Option<SqliteRow>,
) -> Result<Zeroizing<Vec<u8>>> {
    let data: Vec<u8> = row
        .ok_or_else(|| Error::new(ErrorCode::Corrupted, "attachment is incomplete"))?
        .try_get(0)
        .map_err(db)?;
    vault.open(AAD, &chunk_id(id, index, last), &data)
}

/// Contents being received have a row id that starts with `~`, after every hexadecimal digit.
fn staged_id(owner: &str) -> String {
    format!("~{owner}")
}

/// What a crash left halfway.
pub(crate) async fn clear_staged(pool: &SqlitePool) -> Result<()> {
    sqlx::query("DELETE FROM blobs WHERE id >= '~'")
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(())
}

/// `None` if the fields do not name a valid content.
fn describe(fields: &Map<String, Value>) -> Option<NoteContent> {
    let text = |name: &str| fields.get(name).and_then(Value::as_str).unwrap_or_default();
    let id = text("contentId");
    let valid = id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    valid.then(|| NoteContent {
        id: id.to_owned(),
        size: fields.get("size").and_then(Value::as_u64).unwrap_or(0),
        sha256: text("sha256").to_owned(),
        files: Vec::new(),
    })
}

/// Contents of the live records.
pub(crate) async fn live_contents(
    vault: &Vault,
    conn: &mut SqliteConnection,
) -> Result<BTreeMap<String, NoteContent>> {
    let mut out: BTreeMap<String, NoteContent> = BTreeMap::new();
    for row in sqlx::query("SELECT kind, id, data FROM records WHERE kind = 'noteFile'")
        .fetch_all(conn)
        .await
        .map_err(db)?
    {
        let record = decode_row(vault, &row)?;
        if let Some(content) = record.view().as_ref().and_then(describe) {
            out.entry(content.id.clone())
                .or_insert(content)
                .files
                .push(record.id);
        }
    }
    Ok(out)
}

/// Those of the live records and those an open conflict could bring back.
async fn contents_in_use(
    vault: &Vault,
    conn: &mut SqliteConnection,
) -> Result<BTreeMap<String, NoteContent>> {
    let mut out = live_contents(vault, conn).await?;
    for fields in conflict_contents(vault, conn).await? {
        if let Some(content) = describe(&fields) {
            out.entry(content.id.clone()).or_insert(content);
        }
    }
    Ok(out)
}

impl Writer<'_> {
    pub(crate) async fn contents_in_use(&mut self) -> Result<BTreeMap<String, NoteContent>> {
        contents_in_use(&self.vault, &mut self.tx).await
    }

    /// Whether this device has the content or knows that the storage does.
    pub(crate) async fn has_content(&mut self, id: &str) -> Result<bool> {
        Ok(sqlx::query(
            "SELECT 1 WHERE EXISTS (SELECT 1 FROM blobs WHERE id = ?1)
             OR EXISTS (SELECT 1 FROM blob_sync WHERE id = ?1 AND state <> '')",
        )
        .bind(id)
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(db)?
        .is_some())
    }

    async fn delete_blob(&mut self, row: &str) -> Result<()> {
        sqlx::query("DELETE FROM blobs WHERE id = ?")
            .bind(row)
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        Ok(())
    }

    async fn put_chunk(&mut self, row: &str, index: usize, sealed: Vec<u8>) -> Result<()> {
        sqlx::query("INSERT INTO blobs (id, chunk, data) VALUES (?, ?, ?)")
            .bind(row)
            .bind(to_i64(index as u64))
            .bind(sealed)
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        Ok(())
    }

    pub(crate) async fn put_blob(&mut self, id: &str, data: &[u8]) -> Result<()> {
        self.delete_blob(id).await?;
        // An empty file still has one chunk.
        let total = data.len().div_ceil(CHUNK).max(1);
        for i in 0..total {
            let end = data.len().min((i + 1) * CHUNK);
            let part = data.get(i * CHUNK..end).unwrap_or_default();
            let sealed = self
                .vault
                .seal(AAD, &chunk_id(id, i, i + 1 == total), part)?;
            self.put_chunk(id, i, sealed).await?;
        }
        Ok(())
    }

    /// Deletes the given contents that nothing uses any more. With sync on, one that is not
    /// in the storage yet waits for the grace period: another device may keep the record.
    pub(crate) async fn drop_contents(&mut self, ids: Vec<String>) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let live = self.contents_in_use().await?;
        for id in ids.iter().filter(|id| !live.contains_key(*id)) {
            let stored = sqlx::query("SELECT 1 FROM blob_sync WHERE id = ? AND state <> ''")
                .bind(id)
                .fetch_optional(&mut *self.tx)
                .await
                .map_err(db)?
                .is_some();
            if stored || !self.attached {
                self.delete_blob(id).await?;
            }
        }
        Ok(())
    }
}

impl Store {
    /// `None` when the content has not arrived from the sync yet.
    pub async fn blob(&self, content_id: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let Some(size) = self.blob_size(content_id).await? else {
            return Ok(None);
        };
        self.blob_read(content_id, 0, usize::try_from(size).unwrap_or(usize::MAX))
            .await
            .map(Some)
    }

    async fn chunk(&self, id: &str, index: usize, last: bool) -> Result<Zeroizing<Vec<u8>>> {
        let vault = self.unlocked()?;
        let row = sqlx::query("SELECT data FROM blobs WHERE id = ? AND chunk = ?")
            .bind(id)
            .bind(to_i64(index as u64))
            .fetch_optional(&self.0.pool)
            .await
            .map_err(db)?;
        open_chunk(&vault, id, index, last, row)
    }

    async fn chunks(&self, id: &str) -> Result<usize> {
        let count: i64 = sqlx::query("SELECT COUNT(*) FROM blobs WHERE id = ?")
            .bind(id)
            .fetch_one(&self.0.pool)
            .await
            .and_then(|r| r.try_get(0))
            .map_err(db)?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// `None` when the content is not on this device.
    pub async fn blob_size(&self, content_id: &str) -> Result<Option<u64>> {
        self.unlocked()?;
        let Some(last) = self.chunks(content_id).await?.checked_sub(1) else {
            return Ok(None);
        };
        let tail = self.chunk(content_id, last, true).await?.len();
        Ok(Some((last * CHUNK + tail) as u64))
    }

    /// Up to `len` bytes from `offset`, reading only the chunks involved.
    pub async fn blob_read(
        &self,
        content_id: &str,
        offset: u64,
        len: usize,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let total = self.chunks(content_id).await?;
        let mut skip = (offset % CHUNK as u64) as usize;
        let mut index = usize::try_from(offset / CHUNK as u64).unwrap_or(usize::MAX);
        // Reserved at once: growing would leave copies behind.
        let mut out = Zeroizing::new(Vec::with_capacity(len.min(total * CHUNK)));
        while out.len() < len && index < total {
            let chunk = self.chunk(content_id, index, index + 1 == total).await?;
            let part = chunk.get(skip..).unwrap_or_default();
            let wanted = part.len().min(len - out.len());
            out.extend_from_slice(&part[..wanted]);
            (skip, index) = (0, index + 1);
        }
        Ok(out)
    }

    /// Writes content received from another device. Repeating it is harmless.
    pub async fn blob_put(&self, content_id: &str, data: &[u8]) -> Result<()> {
        let mut w = self.writer().await?;
        w.put_blob(content_id, data).await?;
        w.commit().await
    }

    pub async fn has_blob(&self, content_id: &str) -> Result<bool> {
        Ok(self.chunks(content_id).await? > 0)
    }

    /// Receives a content piece by piece. It only becomes visible in [`BlobWriter::finish`].
    /// `owner` tells simultaneous writers apart; each has one at a time.
    pub async fn blob_writer(&self, owner: &str, content_id: &str) -> Result<BlobWriter> {
        let row = staged_id(owner);
        let mut w = self.writer().await?;
        w.delete_blob(&row).await?;
        w.commit().await?;
        Ok(BlobWriter {
            store: self.clone(),
            id: content_id.to_owned(),
            row,
            buffer: Zeroizing::default(),
            chunks: 0,
            size: 0,
            hash: Sha256::new(),
        })
    }

    /// Contents in use: by the live records, including the trash, and by the open conflicts.
    pub async fn note_contents(&self) -> Result<Vec<NoteContent>> {
        let vault = self.unlocked()?;
        let mut conn = self.0.pool.acquire().await.map_err(db)?;
        let contents = contents_in_use(&vault, &mut conn).await?;
        Ok(contents.into_values().collect())
    }

    /// Contents present on this device.
    pub async fn blob_ids(&self) -> Result<BTreeSet<String>> {
        self.ids("SELECT DISTINCT id FROM blobs WHERE id < '~'")
            .await
    }

    /// Contents with a confirmed copy in this device's stream.
    pub async fn blobs_sent(&self) -> Result<BTreeSet<String>> {
        self.ids("SELECT id FROM blob_sync WHERE state = 'sent'")
            .await
    }

    async fn ids(&self, sql: &'static str) -> Result<BTreeSet<String>> {
        sqlx::query(sql)
            .fetch_all(&self.0.pool)
            .await
            .map_err(db)?
            .iter()
            .map(|row| row.try_get(0).map_err(db))
            .collect()
    }

    pub async fn blobs_mark(&self, ids: &[String], state: BlobState) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut w = self.writer().await?;
        for id in ids {
            sqlx::query(
                "INSERT INTO blob_sync (id, state) VALUES (?, ?)
                 ON CONFLICT (id) DO UPDATE SET state = excluded.state",
            )
            .bind(id)
            .bind(state.as_str())
            .execute(&mut *w.tx)
            .await
            .map_err(db)?;
        }
        w.commit().await
    }

    /// Contents still to be sent. Always 0 without a repository.
    pub async fn pending_blobs(&self) -> Result<u32> {
        if !self.meta_flag("sync_attached").await? {
            return Ok(0);
        }
        sqlx::query(
            "SELECT COUNT(*) FROM (SELECT DISTINCT id FROM blobs WHERE id < '~') b
             WHERE NOT EXISTS (SELECT 1 FROM blob_sync s
                WHERE s.id = b.id AND (s.state <> '' OR s.unused_since IS NOT NULL))",
        )
        .fetch_one(&self.0.pool)
        .await
        .and_then(|r| r.try_get(0))
        .map_err(db)
    }

    /// Notes since when each content (those on this device and those in `stored`) is not in use,
    /// and returns the ones past `grace_ms`. They are only deleted by [`Store::blobs_forget`].
    pub async fn blobs_unused(
        &self,
        stored: &BTreeSet<String>,
        grace_ms: u64,
    ) -> Result<Vec<String>> {
        let local = self.blob_ids().await?;
        let mut w = self.writer().await?;
        let live = w.contents_in_use().await?;
        let mut known = BTreeMap::new();
        for row in
            sqlx::query("SELECT id, unused_since FROM blob_sync WHERE unused_since IS NOT NULL")
                .fetch_all(&mut *w.tx)
                .await
                .map_err(db)?
        {
            known.insert(row.try_get::<String, _>(0).map_err(db)?, get_u64(&row, 1)?);
        }
        let now = w.now();
        let mut expired = Vec::new();
        for id in known.keys().filter(|id| live.contains_key(*id)) {
            sqlx::query("UPDATE blob_sync SET unused_since = NULL WHERE id = ?")
                .bind(id)
                .execute(&mut *w.tx)
                .await
                .map_err(db)?;
        }
        for id in local.union(stored).filter(|id| !live.contains_key(*id)) {
            match known.get(id) {
                Some(since) if *since <= now => {
                    if now - since >= grace_ms {
                        expired.push(id.clone());
                    }
                }
                // Also when the clock went back: the period starts over.
                _ => {
                    sqlx::query(
                        "INSERT INTO blob_sync (id, unused_since) VALUES (?, ?)
                         ON CONFLICT (id) DO UPDATE SET unused_since = excluded.unused_since",
                    )
                    .bind(id)
                    .bind(to_i64(now))
                    .execute(&mut *w.tx)
                    .await
                    .map_err(db)?;
                }
            }
        }
        w.commit().await?;
        Ok(expired)
    }

    /// Deletes contents from this device, except those that came back into use in the meantime.
    pub async fn blobs_forget(&self, ids: &[String]) -> Result<()> {
        let mut w = self.writer().await?;
        let live = w.contents_in_use().await?;
        for id in ids {
            // Whoever still needs it has to send it again.
            sqlx::query("DELETE FROM blob_sync WHERE id = ?")
                .bind(id)
                .execute(&mut *w.tx)
                .await
                .map_err(db)?;
            if !live.contains_key(id) {
                w.delete_blob(id).await?;
            }
        }
        w.commit().await
    }
}

/// Content being received. Dropping it leaves nothing visible.
pub struct BlobWriter {
    store: Store,
    id: String,
    row: String,
    /// Up to one chunk that may still be the last.
    buffer: Zeroizing<Vec<u8>>,
    chunks: usize,
    size: u64,
    hash: Sha256,
}

impl BlobWriter {
    pub async fn write(&mut self, data: &[u8]) -> Result<()> {
        self.hash.update(data);
        self.size += data.len() as u64;
        self.buffer.extend_from_slice(data);
        if self.buffer.len() <= CHUNK {
            return Ok(());
        }
        let mut w = self.store.writer().await?;
        let mut start = 0;
        while self.buffer.len() - start > CHUNK {
            let chunk = &self.buffer[start..start + CHUNK];
            let sealed = w
                .vault
                .seal(AAD, &chunk_id(&self.id, self.chunks, false), chunk)?;
            w.put_chunk(&self.row, self.chunks, sealed).await?;
            self.chunks += 1;
            start += CHUNK;
        }
        w.commit().await?;
        self.buffer = Zeroizing::new(self.buffer[start..].to_vec());
        Ok(())
    }

    /// Checks the whole content and makes it visible. `Corrupted` if it is not what `expected`
    /// describes; then nothing is kept.
    pub async fn finish(self, expected: &NoteContent) -> Result<()> {
        let mut w = self.store.writer().await?;
        if self.size != expected.size || hex(&self.hash.finalize()) != expected.sha256 {
            w.delete_blob(&self.row).await?;
            w.commit().await?;
            return Err(Error::new(
                ErrorCode::Corrupted,
                "attachment content does not match its record",
            ));
        }
        let sealed = w
            .vault
            .seal(AAD, &chunk_id(&self.id, self.chunks, true), &self.buffer)?;
        w.put_chunk(&self.row, self.chunks, sealed).await?;
        w.delete_blob(&self.id).await?;
        sqlx::query("UPDATE blobs SET id = ? WHERE id = ?")
            .bind(&self.id)
            .bind(&self.row)
            .execute(&mut *w.tx)
            .await
            .map_err(db)?;
        for id in &expected.files {
            w.event(StoreEvent::Changed {
                kind: hostdeck_core::model::EntityKind::NoteFile,
                id: id.clone(),
                remote: true,
            });
        }
        w.commit().await
    }
}
