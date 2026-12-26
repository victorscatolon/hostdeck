//! What the notes need besides ordinary records: batches, text saved against a revision, local
//! versions and their own rules for concurrent edits.
use portopus_core::model::Entity;
use portopus_core::notes::{
    Note, NoteFile, NoteFolder, NoteRecord, NoteSaved, NoteVersion, Notebook,
};
use portopus_core::{Error, ErrorCode, Result};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;

use crate::change::{Change, Lost};
use crate::entities::{decode_entity, diff, to_fields};
use crate::writer::Writer;
use crate::{Store, db, get_u64, to_i64};

const VERSION_AAD: &str = "noteVersion";
/// Largest attachment accepted.
pub const NOTE_FILE_LIMIT: u64 = 100 * 1024 * 1024;
/// A new version is kept only this long after the previous one.
const VERSION_INTERVAL_MS: u64 = 5 * 60 * 1000;
const VERSION_LIMIT: u32 = 100;

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Identifies a text, to detect a save over a version that was not seen.
pub fn note_revision(body: &str) -> String {
    hex(&Sha256::digest(body.as_bytes())[..16])
}

fn version_text(vault: &portopus_vault::Vault, id: &str, data: &[u8]) -> Result<String> {
    String::from_utf8(vault.open(VERSION_AAD, id, data)?.to_vec())
        .map_err(|_| Error::new(ErrorCode::Corrupted, "stored version is not text"))
}

pub(crate) fn body_of(fields: &Map<String, Value>) -> &str {
    fields.get("body").and_then(Value::as_str).unwrap_or("")
}

impl Writer<'_> {
    pub(crate) async fn save_record<T>(&mut self, entity: &T) -> Result<()>
    where
        T: Entity,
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

    /// The most recent version: when it was kept and its text.
    async fn last_version(&mut self, note: &str) -> Result<Option<(u64, String)>> {
        let row = sqlx::query(
            "SELECT at, id, data FROM note_versions WHERE note = ? ORDER BY seq DESC LIMIT 1",
        )
        .bind(note)
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(db)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let (id, data): (String, Vec<u8>) =
            (row.try_get(1).map_err(db)?, row.try_get(2).map_err(db)?);
        let text = version_text(&self.vault, &id, &data)?;
        Ok(Some((get_u64(&row, 0)?, text)))
    }

    /// Keeps `body` in the local history, unless it is already the last version. Without `force`,
    /// only after an interval.
    pub(crate) async fn keep_version(&mut self, note: &str, body: &str, force: bool) -> Result<()> {
        if body.is_empty() {
            return Ok(());
        }
        let now = self.now();
        if let Some((at, text)) = self.last_version(note).await?
            && (text == body || (!force && now.saturating_sub(at) < VERSION_INTERVAL_MS))
        {
            return Ok(());
        }
        let id = portopus_core::new_id();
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

    /// Rules of the notes for a remote change already merged into `record`. Receives the versions
    /// that lost and returns those worth keeping.
    pub(crate) async fn settle_note_kinds(
        &mut self,
        before: Option<&Change>,
        record: &Change,
        mut lost: Vec<Lost>,
    ) -> Result<Vec<Lost>> {
        let alive = record.is_alive();
        // Two trashings, or a trashing and an edit, lose nothing: the item is still in the trash.
        // Only a restore undone by a permanent deletion matters.
        lost.retain(|l| match l.field.as_str() {
            "createdAt" | "updatedAt" => false,
            "trashedAt" => !alive && l.cell.value.is_null(),
            "body" => l.cell.value.as_str() != Some(""),
            _ => true,
        });
        if record.kind != "note" {
            return Ok(lost);
        }
        let body = record.fields.get("body");
        let emptied = body.is_some_and(|b| b.value.as_str() == Some(""));
        // Deleting permanently erases the text first. An edit its author had not seen may keep the
        // note, or be worth restoring; whoever still has the text gives it back.
        let erased = emptied
            && body
                .zip(record.deleted.as_ref())
                .is_some_and(|(b, d)| d.at > b.at && d.at.device == b.at.device);
        let mut text = before
            .and_then(|b| b.fields.get("body"))
            .filter(|c| emptied && c.value.as_str().is_some_and(|t| !t.is_empty()))
            .cloned();
        if let Some(text) = &text
            && alive
            && !erased
        {
            // Also covers a deletion received in two steps: the tombstone may come next.
            let old = text.value.as_str().unwrap_or_default();
            self.keep_version(&record.id, old, true).await?;
        }
        if erased
            && text.is_none()
            && before.is_some_and(Change::is_alive)
            && let Some(blank) = body
            && let Some((_, version)) = self.last_version(&record.id).await?
        {
            let mut cell = blank.clone();
            cell.value = version.into();
            text = Some(cell);
        }
        if !alive && before.is_some_and(Change::is_alive) {
            self.forget_versions(&record.id).await?;
        }
        if let Some(text) = text.filter(|_| erased) {
            if alive {
                let body = text.value.clone();
                self.edit(&record.kind, &record.id, |_| {
                    Ok(Map::from_iter([("body".to_owned(), body)]))
                })
                .await?;
            } else if !lost.is_empty() && !lost.iter().any(|l| l.field == "body") {
                lost.retain(|l| l.field != "trashedAt");
                lost.push(Lost {
                    field: "body".into(),
                    cell: text,
                });
            }
        }
        Ok(lost)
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
        self.notes_save_checked(records, &[]).await
    }

    /// Like [`Store::notes_save`], but only if the current text of each note in `expected` (id and
    /// [`note_revision`]) is still that one. Otherwise nothing is written and it returns
    /// `RemoteChanged`, also for a note that no longer exists.
    pub async fn notes_save_checked(
        &self,
        records: &[NoteRecord],
        expected: &[(String, String)],
    ) -> Result<()> {
        let mut w = self.writer().await?;
        for (id, revision) in expected {
            let current = w.load("note", id).await?.and_then(|c| c.view());
            if current.is_none_or(|fields| note_revision(body_of(&fields)) != *revision) {
                return Err(Error::new(
                    ErrorCode::RemoteChanged,
                    "a note changed since it was read",
                ));
            }
        }
        for record in records {
            match record {
                NoteRecord::Notebook(r) => w.save_record(r).await?,
                NoteRecord::Folder(r) => w.save_record(r).await?,
                NoteRecord::File(r) => w.save_record(r).await?,
                NoteRecord::Note(r) => w.save_record(r).await?,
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
        w.edit_typed("note", id, |_| {
            Ok(Map::from_iter([
                ("body".to_owned(), Value::from(body)),
                ("updatedAt".to_owned(), Value::from(saved.updated_at)),
            ]))
        })
        .await?;
        w.commit().await?;
        Ok(saved)
    }

    /// Keeps the current text in the version history, whatever the time since the last one. Nothing
    /// happens if it already is the last version, or is empty.
    pub async fn note_keep_version(&self, id: &str) -> Result<()> {
        let mut w = self.writer().await?;
        let fields = w
            .load("note", id)
            .await?
            .and_then(|c| c.view())
            .ok_or_else(|| Error::not_found("note"))?;
        w.keep_version(id, body_of(&fields), true).await?;
        w.commit().await
    }

    /// The notebooks of `ids` that were deleted, as they were. Another device may have edited or
    /// created notes in one of them. Saving the value brings the notebook back.
    pub async fn deleted_notebooks(&self, ids: &[String]) -> Result<Vec<Notebook>> {
        let mut out = Vec::new();
        for id in ids {
            if let Some(record) = self.read(Notebook::KIND.as_str(), id).await?
                && !record.is_alive()
                && !record.fields.is_empty()
            {
                out.push(decode_entity(id, record.values())?);
            }
        }
        Ok(out)
    }

    /// Deletes records in one transaction, with the versions of the notes and the content of the
    /// attachments. What no longer exists is ignored. If any of the others is not exactly as given,
    /// the decision to delete was based on something else: `RemoteChanged`, and nothing is deleted.
    pub async fn notes_delete(&self, records: &[NoteRecord]) -> Result<()> {
        let mut w = self.writer().await?;
        let mut found = Vec::new();
        let mut contents = Vec::new();
        for record in records {
            let (kind, id) = match record {
                NoteRecord::Notebook(r) => (Notebook::KIND, &r.id),
                NoteRecord::Folder(r) => (NoteFolder::KIND, &r.id),
                NoteRecord::Note(r) => (Note::KIND, &r.id),
                NoteRecord::File(r) => (NoteFile::KIND, &r.id),
            };
            let Some(fields) = w.load(kind.as_str(), id).await?.and_then(|c| c.view()) else {
                continue;
            };
            let same = match record {
                NoteRecord::Notebook(r) => *r == decode_entity(id, fields)?,
                NoteRecord::Folder(r) => *r == decode_entity(id, fields)?,
                NoteRecord::Note(r) => *r == decode_entity(id, fields)?,
                NoteRecord::File(r) => {
                    contents.push(r.content_id.clone());
                    *r == decode_entity(id, fields)?
                }
            };
            if !same {
                return Err(Error::new(
                    ErrorCode::RemoteChanged,
                    "an item changed since it was read",
                ));
            }
            found.push((kind, id));
        }
        for (kind, id) in found {
            match w.delete(kind.as_str(), id).await {
                // The same record twice in the list.
                Err(e) if e.code == ErrorCode::NotFound => {}
                other => other?,
            }
            if kind == Note::KIND {
                w.forget_versions(id).await?;
            }
        }
        w.drop_contents(contents).await?;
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
        version_text(&vault, id, &data)
    }

    /// Stores an attachment: fills in `content_id`, `size` and `sha256` and saves the record. An
    /// empty id gets a new one.
    pub async fn note_file_add(&self, mut file: NoteFile, data: &[u8]) -> Result<NoteFile> {
        if data.len() as u64 > NOTE_FILE_LIMIT {
            return Err(Error::invalid("the attachment is too large"));
        }
        if file.id.is_empty() {
            file.id = portopus_core::new_id();
        }
        file.content_id = portopus_core::new_id().replace('-', "");
        file.size = data.len() as u64;
        file.sha256 = hex(&Sha256::digest(data));
        let mut w = self.writer().await?;
        let replaced = w.load("noteFile", &file.id).await?.and_then(|c| {
            let fields = c.view()?;
            Some(fields.get("contentId")?.as_str()?.to_owned())
        });
        w.put_blob(&file.content_id, data).await?;
        w.save_record(&file).await?;
        w.drop_contents(replaced.into_iter().collect()).await?;
        w.commit().await?;
        Ok(file)
    }
}
