use hostdeck_core::model::EntityKind;
use hostdeck_core::sync::SyncConflict;
use hostdeck_core::{Error, Hlc, Result};
use hostdeck_vault::Vault;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection};
use std::sync::Arc;

use crate::change::{Change, Lost, Seen};
use crate::writer::{CONTENT_FIELDS, Writer, decode_row};
use crate::{Store, StoreEvent, db};

const AAD: &str = "conflict";

#[derive(Serialize, Deserialize)]
struct Saved {
    field: String,
    value: Value,
    at: Hlc,
    seen: Arc<Seen>,
    detected_at: u64,
    /// Fields that have to be restored together with this one.
    #[serde(default)]
    with: Map<String, Value>,
}

impl Drop for Saved {
    fn drop(&mut self) {
        crate::change::wipe(&mut self.value);
        self.with.values_mut().for_each(crate::change::wipe);
    }
}

/// Deterministic: the same loss delivered again does not reappear after being dismissed.
fn conflict_id(kind: &str, id: &str, lost: &Lost) -> String {
    let at = &lost.cell.at;
    let mut hash = Sha256::new();
    for part in [kind, id, &lost.field, &at.device] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    hash.update(at.ms.to_le_bytes());
    hash.update(at.counter.to_le_bytes());
    hash.finalize()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Writer<'_> {
    pub(crate) async fn record_conflicts(
        &mut self,
        kind: &str,
        entity: &str,
        mut lost: Vec<Lost>,
    ) -> Result<()> {
        // Size and hash of an attachment are not a conflict of their own.
        let mut described: Vec<Lost> = Vec::new();
        if kind == EntityKind::NoteFile.as_str() {
            described = lost
                .extract_if(.., |l| CONTENT_FIELDS.contains(&&*l.field))
                .collect();
        }
        // What did not lose is equal in the winner.
        let current = match lost.iter().any(|l| l.field == "contentId") {
            true => self.load(kind, entity).await?.map(|r| r.values()),
            false => None,
        }
        .unwrap_or_default();
        let rows = sqlx::query(
            "SELECT id, data FROM conflicts WHERE kind = ? AND entity_id = ? AND dismissed = 0",
        )
        .bind(kind)
        .bind(entity)
        .fetch_all(&mut *self.tx)
        .await
        .map_err(db)?;
        let mut open: Vec<(String, Saved)> = Vec::new();
        for row in rows {
            let id: String = row.try_get(0).map_err(db)?;
            let data: Vec<u8> = row.try_get(1).map_err(db)?;
            let saved = serde_json::from_slice(&self.vault.open(AAD, &id, &data)?)?;
            open.push((id, saved));
        }
        for item in lost {
            let id = conflict_id(kind, entity, &item);
            // From a sequence by the same author only the last lost version matters.
            let superseded = open.iter().any(|(_, s)| {
                s.field == item.field
                    && s.at > item.cell.at
                    && s.seen
                        .get(&item.cell.at.device)
                        .is_some_and(|x| *x >= (item.cell.at.ms, item.cell.at.counter))
            });
            if superseded {
                continue;
            }
            let older: Vec<String> = open
                .iter()
                .filter(|(_, s)| {
                    s.field == item.field && s.at < item.cell.at && item.cell.has_seen(&s.at)
                })
                .map(|(id, _)| id.clone())
                .collect();
            for old in older {
                self.close_conflict(&old).await?;
                open.retain(|(id, _)| *id != old);
            }
            let mut with = Map::new();
            if item.field == "contentId" {
                for field in CONTENT_FIELDS {
                    let own = described
                        .iter()
                        .find(|l| l.field == field && l.cell.at == item.cell.at)
                        .map(|l| &l.cell.value);
                    if let Some(value) = own.or_else(|| current.get(field)) {
                        with.insert(field.to_owned(), value.clone());
                    }
                }
            }
            let saved = Saved {
                field: item.field.clone(),
                value: item.cell.value.clone(),
                at: item.cell.at.clone(),
                seen: item.cell.seen.clone(),
                detected_at: self.now(),
                with,
            };
            let plain = zeroize::Zeroizing::new(serde_json::to_vec(&saved)?);
            let data = self.vault.seal(AAD, &id, &plain)?;
            let added = sqlx::query(
                "INSERT OR IGNORE INTO conflicts (id, kind, entity_id, data) VALUES (?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(kind)
            .bind(entity)
            .bind(data)
            .execute(&mut *self.tx)
            .await
            .map_err(db)?
            .rows_affected();
            if added > 0 {
                open.push((id, saved));
                self.event(StoreEvent::Conflicts);
            }
        }
        Ok(())
    }

    pub(crate) async fn is_open_conflict(
        &mut self,
        kind: &str,
        entity: &str,
        lost: &Lost,
    ) -> Result<bool> {
        Ok(
            sqlx::query("SELECT 1 FROM conflicts WHERE id = ? AND dismissed = 0")
                .bind(conflict_id(kind, entity, lost))
                .fetch_optional(&mut *self.tx)
                .await
                .map_err(db)?
                .is_some(),
        )
    }

    /// Deletes the content and keeps the id, so that it is not recorded again.
    async fn close_conflict(&mut self, id: &str) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE conflicts SET dismissed = 1, data = x'' WHERE id = ? AND dismissed = 0",
        )
        .bind(id)
        .execute(&mut *self.tx)
        .await
        .map_err(db)?
        .rows_affected();
        self.event(StoreEvent::Conflicts);
        Ok(changed > 0)
    }
}

/// `contentId`, `size` and `sha256` of the contents that restoring some open conflict would use:
/// the losing one, or that of a deleted attachment.
pub(crate) async fn conflict_contents(
    vault: &Vault,
    conn: &mut SqliteConnection,
) -> Result<Vec<Map<String, Value>>> {
    let rows = sqlx::query(
        "SELECT id, entity_id, data FROM conflicts WHERE kind = 'noteFile' AND dismissed = 0",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut out = Vec::new();
    for row in rows {
        let (id, entity): (String, String) =
            (row.try_get(0).map_err(db)?, row.try_get(1).map_err(db)?);
        let data: Vec<u8> = row.try_get(2).map_err(db)?;
        let mut saved: Saved = serde_json::from_slice(&vault.open(AAD, &id, &data)?)?;
        if saved.field == "contentId" {
            let mut fields = std::mem::take(&mut saved.with);
            fields.insert("contentId".into(), saved.value.take());
            out.push(fields);
            continue;
        }
        let record =
            sqlx::query("SELECT kind, id, data FROM records WHERE kind = 'noteFile' AND id = ?")
                .bind(entity)
                .fetch_optional(&mut *conn)
                .await
                .map_err(db)?;
        if let Some(row) = record {
            out.push(decode_row(vault, &row)?.values());
        }
    }
    Ok(out)
}

fn display_name(record: Option<&Change>, id: &str) -> String {
    record
        .and_then(|r| r.fields.get("name")?.value.as_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(id)
        .to_owned()
}

impl Store {
    /// An example is told apart by the request it belongs to; the names repeat.
    async fn conflict_name(
        &self,
        kind: EntityKind,
        record: Option<&Change>,
        id: &str,
    ) -> Result<String> {
        let name = display_name(record, id);
        if kind != EntityKind::ApiExample {
            return Ok(name);
        }
        let Some(request) = record.and_then(|r| r.fields.get("requestId")?.value.as_str()) else {
            return Ok(name);
        };
        let parent = self.read(EntityKind::ApiRequest.as_str(), request).await?;
        Ok(match parent {
            Some(parent) => format!("{} / {name}", display_name(Some(&parent), request)),
            None => name,
        })
    }

    /// Open conflicts, from the most recent to the oldest. A `null` winner means the record was
    /// deleted; values of secrets are never returned.
    pub async fn conflicts(&self) -> Result<Vec<SyncConflict>> {
        self.unlocked()?;
        let rows = sqlx::query(
            "SELECT id, kind, entity_id, data FROM conflicts WHERE dismissed = 0 ORDER BY rowid DESC",
        )
        .fetch_all(&self.0.pool)
        .await
        .map_err(db)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id: String = row.try_get(0).map_err(db)?;
            let kind: String = row.try_get(1).map_err(db)?;
            let entity_id: String = row.try_get(2).map_err(db)?;
            let data: Vec<u8> = row.try_get(3).map_err(db)?;
            // Type from a newer version: kept until the app knows how to display it.
            let Some(kind) = EntityKind::parse(&kind) else {
                continue;
            };
            let mut saved: Saved = self.open_json(AAD, &id, &data)?;
            let record = self.read(kind.as_str(), &entity_id).await?;
            let secret = kind == EntityKind::Secret;
            let winning_value = record
                .as_ref()
                .filter(|r| r.is_alive() && !secret)
                .and_then(|r| r.fields.get(&saved.field))
                .map_or(Value::Null, |c| c.value.clone());
            out.push(SyncConflict {
                id,
                kind,
                entity_name: self
                    .conflict_name(kind, record.as_ref(), &entity_id)
                    .await?,
                entity_id,
                field: std::mem::take(&mut saved.field),
                losing_value: if secret {
                    Value::Null
                } else {
                    saved.value.take()
                },
                winning_value,
                losing_device: saved.at.device.clone(),
                detected_at: saved.detected_at,
            });
        }
        Ok(out)
    }

    /// Writes the losing version back as a new edit. If the record had been deleted, it returns.
    /// `NotFound` with detail `contentPending`, without changing anything, when it needs a content
    /// that neither this device nor the storage has.
    pub async fn restore_conflict(&self, id: &str) -> Result<()> {
        let mut w = self.writer().await?;
        let row = sqlx::query(
            "SELECT kind, entity_id, data FROM conflicts WHERE id = ? AND dismissed = 0",
        )
        .bind(id)
        .fetch_optional(&mut *w.tx)
        .await
        .map_err(db)?
        .ok_or_else(|| Error::not_found("conflict"))?;
        let kind: String = row.try_get(0).map_err(db)?;
        let entity: String = row.try_get(1).map_err(db)?;
        let data: Vec<u8> = row.try_get(2).map_err(db)?;
        let saved: Saved = serde_json::from_slice(&w.vault.open(AAD, id, &data)?)?;
        if kind == EntityKind::NoteFile.as_str() {
            let record = w.load(&kind, &entity).await?;
            let content = match saved.field.as_str() {
                "contentId" => Some(saved.value.clone()),
                // Only a deleted attachment may have lost its content.
                _ => record
                    .filter(|r| !r.is_alive())
                    .and_then(|r| r.values().remove("contentId")),
            };
            if let Some(content) = content.as_ref().and_then(Value::as_str)
                && !w.has_content(content).await?
            {
                return Err(
                    Error::not_found("content of the attachment").with_detail("contentPending")
                );
            }
        }
        w.edit(&kind, &entity, |raw| {
            let same = raw.and_then(|r| r.get(&saved.field)) == Some(&saved.value);
            Ok(if same {
                Map::new()
            } else {
                let mut fields = saved.with.clone();
                fields.insert(saved.field.clone(), saved.value.clone());
                fields
            })
        })
        .await?;
        w.close_conflict(id).await?;
        w.commit().await
    }

    pub async fn dismiss_conflict(&self, id: &str) -> Result<()> {
        let mut w = self.writer().await?;
        let used = w.contents_in_use().await?;
        if !w.close_conflict(id).await? {
            return Err(Error::not_found("conflict"));
        }
        // With sync on, that waits for the grace period.
        if !w.attached {
            w.drop_contents(used.into_keys().collect()).await?;
        }
        w.commit().await
    }
}
