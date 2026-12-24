//! What the notes need besides ordinary records: batches, text saved against a revision, local
//! versions and the content of the attachments.
use hostdeck_core::notes::{NoteFile, NoteRecord, NoteSaved, NoteVersion};
use hostdeck_core::{Error, ErrorCode, Result};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;
use zeroize::Zeroizing;

use crate::entities::{diff, to_fields};
use crate::writer::Writer;
use crate::{Store, db, get_u64, to_i64};

const BLOB_AAD: &str = "blob";
const VERSION_AAD: &str = "noteVersion";
const CHUNK: usize = 1024 * 1024;
/// Largest attachment accepted.
pub const NOTE_FILE_LIMIT: u64 = 100 * 1024 * 1024;
/// A new version is kept only this long after the previous one.
const VERSION_INTERVAL_MS: u64 = 5 * 60 * 1000;
const VERSION_LIMIT: u32 = 100;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Identifies a text, to detect a save over a version that was not seen.
pub fn note_revision(body: &str) -> String {
    hex(&Sha256::digest(body.as_bytes())[..16])
}

fn body_of(fields: &Map<String, Value>) -> &str {
    fields.get("body").and_then(Value::as_str).unwrap_or("")
}

impl Writer<'_> {
    async fn save_record<T>(&mut self, entity: &T) -> Result<()>
    where
        T: hostdeck_core::model::Entity,
    {
        if entity.id().is_empty() {
            return Err(Error::invalid("a record of a batch needs an id"));
        }
        let mut fields = to_fields(entity)?;
        fields.remove("id");
        self.edit(T::KIND.as_str(), entity.id(), |raw| match raw {
            Some(raw) => diff::<T>(raw, fields),
            None => Ok(fields),
        })
        .await
        .map(drop)
    }

    /// Keeps `body` in the local history. Without `force`, only after an interval.
    async fn keep_version(&mut self, note: &str, body: &str, force: bool) -> Result<()> {
        if body.is_empty() {
            return Ok(());
        }
        let now = self.now();
        let last = sqlx::query("SELECT at FROM note_versions WHERE note = ? ORDER BY seq DESC")
            .bind(note)
            .fetch_optional(&mut *self.tx)
            .await
            .map_err(db)?
            .map(|r| get_u64(&r, 0))
            .transpose()?;
        if !force && last.is_some_and(|at| now.saturating_sub(at) < VERSION_INTERVAL_MS) {
            return Ok(());
        }
        let id = hostdeck_core::new_id();
        let data = self.vault.seal(VERSION_AAD, &id, body.as_bytes())?;
        sqlx::query("INSERT INTO note_versions (id, note, at, size, data) VALUES (?, ?, ?, ?, ?)")
            .bind(id)
            .bind(note)
            .bind(to_i64(now))
            .bind(to_i64(body.len() as u64))
            .bind(data)
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        sqlx::query(
            "DELETE FROM note_versions WHERE note = ?1 AND seq <= (
                SELECT seq FROM note_versions WHERE note = ?1 ORDER BY seq DESC LIMIT 1 OFFSET ?2)",
        )
        .bind(note)
        .bind(VERSION_LIMIT)
        .execute(&mut *self.tx)
        .await
        .map_err(db)?;
        Ok(())
    }

    async fn forget_versions(&mut self, note: &str) -> Result<()> {
        sqlx::query("DELETE FROM note_versions WHERE note = ?")
            .bind(note)
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        Ok(())
    }
}

impl Store {
    /// Creates or updates everything in one transaction. The ids must be filled in. A replaced
    /// text goes to the version history.
    pub async fn notes_save(&self, records: &[NoteRecord]) -> Result<()> {
        let mut w = self.writer().await?;
        for record in records {
            match record {
                NoteRecord::Notebook(r) => w.save_record(r).await?,
                NoteRecord::Folder(r) => w.save_record(r).await?,
                NoteRecord::File(r) => w.save_record(r).await?,
                NoteRecord::Note(r) => {
                    let old = w.load("note", &r.id).await?.and_then(|c| c.view());
                    if let Some(old) = old.as_ref().map(body_of).filter(|b| *b != r.body) {
                        w.keep_version(&r.id, old, true).await?;
                    }
                    w.save_record(r).await?;
                }
            }
        }
        w.commit().await
    }

    /// Writes the text if the current one still is `revision`; otherwise `RemoteChanged`.
    pub async fn note_save_body(&self, id: &str, body: &str, revision: &str) -> Result<NoteSaved> {
        let mut w = self.writer().await?;
        let fields = w
            .load("note", id)
            .await?
            .and_then(|c| c.view())
            .ok_or_else(|| Error::not_found("note"))?;
        let old = body_of(&fields);
        let saved = NoteSaved {
            revision: note_revision(body),
            updated_at: w.now(),
        };
        if old == body {
            let updated_at = fields.get("updatedAt").and_then(Value::as_u64);
            return Ok(NoteSaved {
                updated_at: updated_at.unwrap_or_default(),
                ..saved
            });
        }
        if note_revision(old) != revision {
            return Err(Error::new(
                ErrorCode::RemoteChanged,
                "the note changed since it was read",
            ));
        }
        w.keep_version(id, old, false).await?;
        w.edit("note", id, |_| {
            Ok(Map::from_iter([
                ("body".to_owned(), Value::from(body)),
                ("updatedAt".to_owned(), Value::from(saved.updated_at)),
            ]))
        })
        .await?;
        w.commit().await?;
        Ok(saved)
    }

    /// Deletes records in one transaction, with the versions of the notes and the content of the
    /// attachments. What no longer exists is ignored.
    pub async fn notes_delete(&self, records: &[NoteRecord]) -> Result<()> {
        let mut w = self.writer().await?;
        for record in records {
            let (kind, id) = match record {
                NoteRecord::Notebook(r) => ("notebook", &r.id),
                NoteRecord::Folder(r) => ("noteFolder", &r.id),
                NoteRecord::Note(r) => ("note", &r.id),
                NoteRecord::File(r) => ("noteFile", &r.id),
            };
            if !w.load(kind, id).await?.is_some_and(|c| c.is_alive()) {
                continue;
            }
            match record {
                NoteRecord::Note(_) => {
                    // The tombstone keeps the fields; the text must not stay in it.
                    w.edit(kind, id, |raw| {
                        let empty = raw.is_none_or(|r| body_of(r).is_empty());
                        Ok(if empty {
                            Map::new()
                        } else {
                            Map::from_iter([("body".to_owned(), Value::from(""))])
                        })
                    })
                    .await?;
                    w.forget_versions(id).await?;
                }
                NoteRecord::File(file) => {
                    sqlx::query("DELETE FROM blobs WHERE id = ?")
                        .bind(&file.content_id)
                        .execute(&mut *w.tx)
                        .await
                        .map_err(db)?;
                }
                NoteRecord::Notebook(_) | NoteRecord::Folder(_) => {}
            }
            w.delete(kind, id).await?;
        }
        w.commit().await
    }

    /// From the most recent to the oldest.
    pub async fn note_versions(&self, note: &str) -> Result<Vec<NoteVersion>> {
        self.unlocked()?;
        sqlx::query("SELECT id, at, size FROM note_versions WHERE note = ? ORDER BY seq DESC")
            .bind(note)
            .fetch_all(&self.0.pool)
            .await
            .map_err(db)?
            .iter()
            .map(|row| {
                Ok(NoteVersion {
                    id: row.try_get(0).map_err(db)?,
                    at: get_u64(row, 1)?,
                    size: get_u64(row, 2)?,
                })
            })
            .collect()
    }

    pub async fn note_version(&self, id: &str) -> Result<String> {
        let vault = self.unlocked()?;
        let data: Vec<u8> = sqlx::query("SELECT data FROM note_versions WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.0.pool)
            .await
            .map_err(db)?
            .ok_or_else(|| Error::not_found("version"))?
            .try_get(0)
            .map_err(db)?;
        let plain = vault.open(VERSION_AAD, id, &data)?;
        String::from_utf8(plain.to_vec())
            .map_err(|_| Error::new(ErrorCode::Corrupted, "stored version is not text"))
    }

    /// Stores an attachment: fills in `content_id`, `size` and `sha256` and saves the record. An
    /// empty id gets a new one.
    pub async fn note_file_add(&self, mut file: NoteFile, data: &[u8]) -> Result<NoteFile> {
        if data.len() as u64 > NOTE_FILE_LIMIT {
            return Err(Error::invalid("the attachment is too large"));
        }
        if file.id.is_empty() {
            file.id = hostdeck_core::new_id();
        }
        file.content_id = hostdeck_core::new_id().replace('-', "");
        file.size = data.len() as u64;
        file.sha256 = hex(&Sha256::digest(data));
        let mut w = self.writer().await?;
        w.put_blob(&file.content_id, data).await?;
        w.save_record(&file).await?;
        w.commit().await?;
        Ok(file)
    }

    /// `None` when the content has not arrived from the sync yet.
    pub async fn blob(&self, content_id: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let vault = self.unlocked()?;
        let rows = sqlx::query("SELECT chunk, data FROM blobs WHERE id = ? ORDER BY chunk")
            .bind(content_id)
            .fetch_all(&self.0.pool)
            .await
            .map_err(db)?;
        if rows.is_empty() {
            return Ok(None);
        }
        let last = rows.len() - 1;
        let mut out = Zeroizing::new(Vec::new());
        for (i, row) in rows.iter().enumerate() {
            let data: Vec<u8> = row.try_get(1).map_err(db)?;
            out.extend_from_slice(&vault.open(
                BLOB_AAD,
                &chunk_id(content_id, i, i == last),
                &data,
            )?);
        }
        Ok(Some(out))
    }

    /// Writes content received from another device. Repeating it is harmless.
    pub async fn blob_put(&self, content_id: &str, data: &[u8]) -> Result<()> {
        let mut w = self.writer().await?;
        w.put_blob(content_id, data).await?;
        w.commit().await
    }

    pub async fn has_blob(&self, content_id: &str) -> Result<bool> {
        Ok(sqlx::query("SELECT 1 FROM blobs WHERE id = ? LIMIT 1")
            .bind(content_id)
            .fetch_optional(&self.0.pool)
            .await
            .map_err(db)?
            .is_some())
    }
}

/// Order and end are authenticated: a missing or swapped chunk does not open.
fn chunk_id(id: &str, index: usize, last: bool) -> String {
    format!("{id}/{index}/{}", u8::from(last))
}

impl Writer<'_> {
    pub(crate) async fn put_blob(&mut self, id: &str, data: &[u8]) -> Result<()> {
        sqlx::query("DELETE FROM blobs WHERE id = ?")
            .bind(id)
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        // An empty file still has one chunk.
        let total = data.len().div_ceil(CHUNK).max(1);
        for i in 0..total {
            let end = data.len().min((i + 1) * CHUNK);
            let part = data.get(i * CHUNK..end).unwrap_or_default();
            let sealed = self
                .vault
                .seal(BLOB_AAD, &chunk_id(id, i, i + 1 == total), part)?;
            sqlx::query("INSERT INTO blobs (id, chunk, data) VALUES (?, ?, ?)")
                .bind(id)
                .bind(to_i64(i as u64))
                .bind(sealed)
                .execute(&mut *self.tx)
                .await
                .map_err(db)?;
        }
        Ok(())
    }
}
