//! Write transaction: everything that changes records goes through here.
use hostdeck_core::model::EntityKind;
use hostdeck_core::{Error, ErrorCode, Hlc, Result};
use hostdeck_vault::Vault;
use serde_json::{Map, Value};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, Sqlite, Transaction};
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::MutexGuard;
use zeroize::Zeroizing;

use crate::api::is_local_secret;
use crate::change::{Cell, Change, Seen, Tombstone};
use crate::notes::body_of;
use crate::{Store, StoreEvent, db, get_u64, to_i64};

/// Fields of a `noteFile` that only make sense with its `contentId`.
pub(crate) const CONTENT_FIELDS: [&str; 2] = ["size", "sha256"];

pub(crate) struct Writer<'a> {
    store: &'a Store,
    pub(crate) tx: Transaction<'static, Sqlite>,
    pub(crate) vault: Arc<Vault>,
    pub(crate) seen: Seen,
    /// There is a sync repository in use. Without one the outbox would only grow: on connecting,
    /// the whole state is enqueued.
    pub(crate) attached: bool,
    pub(crate) include_secrets: bool,
    /// In order, without repetition.
    events: Vec<StoreEvent>,
    emitted: HashSet<StoreEvent>,
    _guard: MutexGuard<'a, ()>,
}

pub(crate) fn encode(change: &Change) -> Result<Zeroizing<Vec<u8>>> {
    Ok(Zeroizing::new(serde_json::to_vec(change)?))
}

pub(crate) fn decode_row(vault: &Vault, row: &SqliteRow) -> Result<Change> {
    let (kind, id): (String, String) = (row.try_get(0).map_err(db)?, row.try_get(1).map_err(db)?);
    let data: Vec<u8> = row.try_get(2).map_err(db)?;
    Ok(serde_json::from_slice(&vault.open(&kind, &id, &data)?)?)
}

impl Store {
    pub(crate) async fn writer(&self) -> Result<Writer<'_>> {
        let guard = self.0.write.lock().await;
        let vault = self.unlocked()?;
        let mut tx = self
            .0
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(db)?;
        let mut seen = Seen::new();
        for row in sqlx::query("SELECT device, ms, counter FROM seen")
            .fetch_all(&mut *tx)
            .await
            .map_err(db)?
        {
            let counter = row.try_get(2).map_err(db)?;
            seen.insert(row.try_get(0).map_err(db)?, (get_u64(&row, 1)?, counter));
        }
        let mut writer = Writer {
            store: self,
            tx,
            vault,
            seen,
            attached: false,
            include_secrets: false,
            events: Vec::new(),
            emitted: HashSet::new(),
            _guard: guard,
        };
        writer.attached = writer.flag("sync_attached").await?;
        writer.include_secrets = writer.flag("include_secrets").await?;
        Ok(writer)
    }
}

impl Writer<'_> {
    pub(crate) fn now(&self) -> u64 {
        self.store.now()
    }

    async fn flag(&mut self, key: &str) -> Result<bool> {
        Ok(sqlx::query("SELECT 1 FROM meta WHERE key = ?")
            .bind(key)
            .fetch_optional(&mut *self.tx)
            .await
            .map_err(db)?
            .is_some())
    }

    pub(crate) async fn set_flag(&mut self, key: &'static str, on: bool) -> Result<()> {
        let sql = if on {
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?, x'01')"
        } else {
            "DELETE FROM meta WHERE key = ?"
        };
        sqlx::query(sql)
            .bind(key)
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        Ok(())
    }

    pub(crate) async fn load(&mut self, kind: &str, id: &str) -> Result<Option<Change>> {
        sqlx::query("SELECT kind, id, data FROM records WHERE kind = ? AND id = ?")
            .bind(kind)
            .bind(id)
            .fetch_optional(&mut *self.tx)
            .await
            .map_err(db)?
            .map(|row| decode_row(&self.vault, &row))
            .transpose()
    }

    /// Position of every record, or of those of one kind: reading them one by one with
    /// [`Writer::load_row`] keeps only one in memory.
    pub(crate) async fn rows(&mut self, kind: Option<&str>) -> Result<Vec<i64>> {
        sqlx::query("SELECT rowid FROM records WHERE ?1 IS NULL OR kind = ?1 ORDER BY rowid")
            .bind(kind)
            .fetch_all(&mut *self.tx)
            .await
            .map_err(db)?
            .iter()
            .map(|row| row.try_get(0).map_err(db))
            .collect()
    }

    pub(crate) async fn load_row(&mut self, rowid: i64) -> Result<Change> {
        let row = sqlx::query("SELECT kind, id, data FROM records WHERE rowid = ?")
            .bind(rowid)
            .fetch_one(&mut *self.tx)
            .await
            .map_err(db)?;
        decode_row(&self.vault, &row)
    }

    pub(crate) async fn load_all(&mut self) -> Result<Vec<Change>> {
        sqlx::query("SELECT kind, id, data FROM records ORDER BY rowid")
            .fetch_all(&mut *self.tx)
            .await
            .map_err(db)?
            .iter()
            .map(|row| decode_row(&self.vault, row))
            .collect()
    }

    async fn put(&mut self, record: &Change) -> Result<()> {
        let data = self
            .vault
            .seal(&record.kind, &record.id, &encode(record)?)?;
        // UPSERT instead of REPLACE: preserves the rowid, which gives the creation order.
        sqlx::query(
            "INSERT INTO records (kind, id, data) VALUES (?, ?, ?)
             ON CONFLICT (kind, id) DO UPDATE SET data = excluded.data",
        )
        .bind(&record.kind)
        .bind(&record.id)
        .bind(data)
        .execute(&mut *self.tx)
        .await
        .map_err(db)?;
        Ok(())
    }

    async fn observe(&mut self, at: &Hlc) -> Result<()> {
        let new = (at.ms, at.counter);
        if self.seen.get(&at.device).is_some_and(|old| *old >= new) {
            return Ok(());
        }
        self.seen.insert(at.device.clone(), new);
        sqlx::query("INSERT OR REPLACE INTO seen (device, ms, counter) VALUES (?, ?, ?)")
            .bind(&at.device)
            .bind(to_i64(at.ms))
            .bind(at.counter)
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        Ok(())
    }

    async fn tick(&mut self) -> Result<(Hlc, Arc<Seen>)> {
        let at = self.store.clock().tick();
        self.observe(&at).await?;
        Ok((at, Arc::new(self.seen.clone())))
    }

    /// Local edit. `decide` receives the visible fields (or `None` if the record does not exist)
    /// and returns only those that change. Returns whether anything changed.
    ///
    /// The replaced text of a note goes to its version history.
    pub(crate) async fn edit(
        &mut self,
        kind: &str,
        id: &str,
        decide: impl FnOnce(Option<&Map<String, Value>>) -> Result<Map<String, Value>>,
    ) -> Result<bool> {
        self.edit_with(kind, id, true, decide).await
    }

    /// Like [`Writer::edit`], for a note being typed: whoever calls decides when a version is worth
    /// keeping.
    pub(crate) async fn edit_typed(
        &mut self,
        kind: &str,
        id: &str,
        decide: impl FnOnce(Option<&Map<String, Value>>) -> Result<Map<String, Value>>,
    ) -> Result<bool> {
        self.edit_with(kind, id, false, decide).await
    }

    async fn edit_with(
        &mut self,
        kind: &str,
        id: &str,
        keep_text: bool,
        decide: impl FnOnce(Option<&Map<String, Value>>) -> Result<Map<String, Value>>,
    ) -> Result<bool> {
        let current = self.load(kind, id).await?;
        let view = current.as_ref().and_then(Change::view);
        let mut changed = decide(view.as_ref())?;
        if changed.is_empty() {
            return Ok(false);
        }
        if changed.contains_key("contentId") {
            // They describe the content: written together, a concurrent replacement cannot mix them.
            for field in CONTENT_FIELDS {
                if let Some(value) = view.as_ref().and_then(|v| v.get(field)) {
                    changed.entry(field).or_insert_with(|| value.clone());
                }
            }
        }
        if keep_text
            && kind == EntityKind::Note.as_str()
            && let Some(old) = view.as_ref().map(body_of)
            && changed.get("body").is_some_and(|new| new != old)
        {
            self.keep_version(id, old, true).await?;
        }
        let (at, seen) = self.tick().await?;
        let mut change = Change::new(kind, id);
        for (field, value) in changed {
            let cell = Cell {
                value,
                at: at.clone(),
                seen: seen.clone(),
            };
            change.fields.insert(field, cell);
        }
        self.apply_local(current, change).await?;
        Ok(true)
    }

    pub(crate) async fn delete(&mut self, kind: &str, id: &str) -> Result<()> {
        let current = self.load(kind, id).await?;
        if !current.as_ref().is_some_and(Change::is_alive) {
            return Err(Error::not_found(kind));
        }
        let mut change = Change::new(kind, id);
        if kind == EntityKind::Note.as_str() {
            // The tombstone keeps the fields; the text must not stay in it. In the same change,
            // because alone it would be a blank note. It needs an earlier instant: a field newer
            // than the tombstone brings the record back.
            let (at, seen) = self.tick().await?;
            let value = Value::from("");
            change
                .fields
                .insert("body".into(), Cell { value, at, seen });
        }
        let (at, seen) = self.tick().await?;
        change.deleted = Some(Tombstone { at, seen });
        self.apply_local(current, change).await
    }

    async fn apply_local(&mut self, current: Option<Change>, change: Change) -> Result<()> {
        let mut record = current.unwrap_or_else(|| Change::new(&*change.kind, &*change.id));
        record.merge(change.clone());
        self.put(&record).await?;
        if self.attached && self.syncs(&change.kind, &change.id) {
            self.enqueue(&change).await?;
        }
        self.changed(&change.kind, change.id, false);
        Ok(())
    }

    /// Unknown types can only have arrived through the sync, so they stay in it.
    pub(crate) fn syncs(&self, kind: &str, id: &str) -> bool {
        EntityKind::parse(kind).is_none_or(|k| {
            k.syncs(self.include_secrets) && !(k == EntityKind::Secret && is_local_secret(id))
        })
    }

    pub(crate) async fn enqueue(&mut self, change: &Change) -> Result<()> {
        let uid = hostdeck_core::new_id();
        let data = self.vault.seal("outbox", &uid, &encode(change)?)?;
        sqlx::query("INSERT INTO outbox (uid, kind, data) VALUES (?, ?, ?)")
            .bind(uid)
            .bind(&change.kind)
            .bind(data)
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        self.event(StoreEvent::Outbox);
        Ok(())
    }

    /// Incorporates a change coming from another device.
    pub(crate) async fn merge_remote(&mut self, change: Change) -> Result<()> {
        // They would never come from a correct client; accepting them would allow forging server
        // keys.
        if EntityKind::parse(&change.kind).is_some_and(|k| !k.syncs(true)) {
            return Err(Error::new(
                ErrorCode::Corrupted,
                "remote change of a local-only kind",
            ));
        }
        if change.kind == EntityKind::Secret.as_str() && is_local_secret(&change.id) {
            return Ok(());
        }
        let instants: Vec<Hlc> = change.instants().cloned().collect();
        for at in &instants {
            self.observe(at).await?;
            self.store.clock().observe(at);
        }
        let (kind, id) = (change.kind.clone(), change.id.clone());
        let before = self.load(&kind, &id).await?;
        let mut record = before.clone().unwrap_or_else(|| Change::new(&*kind, &*id));
        let mut lost = record.merge(change);
        if before.as_ref() != Some(&record) {
            self.put(&record).await?;
            self.changed(&kind, id.clone(), true);
        }
        if matches!(
            EntityKind::parse(&kind),
            Some(
                EntityKind::Notebook
                    | EntityKind::NoteFolder
                    | EntityKind::Note
                    | EntityKind::NoteFile
            )
        ) {
            lost = self
                .settle_note_kinds(before.as_ref(), &record, lost)
                .await?;
        }
        if let Some(kind) = EntityKind::parse(&kind) {
            crate::api::settle(kind, &mut lost);
        }
        if !lost.is_empty() {
            // Text of this device that lost to a concurrent one.
            let replaced = before
                .as_ref()
                .filter(|_| kind == EntityKind::Note.as_str() && record.is_alive())
                .and_then(|b| b.fields.get("body"))
                .and_then(|own| {
                    lost.iter()
                        .find(|l| l.field == "body" && l.cell.at == own.at)
                })
                .cloned();
            self.record_conflicts(&kind, &id, lost).await?;
            if let Some(lost) = replaced
                && !self.is_open_conflict(&kind, &id, &lost).await?
            {
                let text = lost.cell.value.as_str().unwrap_or_default();
                self.keep_version(&id, text, true).await?;
            }
        }
        Ok(())
    }

    fn changed(&mut self, kind: &str, id: String, remote: bool) {
        if let Some(kind) = EntityKind::parse(kind) {
            self.event(StoreEvent::Changed { kind, id, remote });
        }
    }

    pub(crate) fn event(&mut self, event: StoreEvent) {
        if self.emitted.insert(event.clone()) {
            self.events.push(event);
        }
    }

    pub(crate) async fn commit(self) -> Result<()> {
        self.tx.commit().await.map_err(db)?;
        for event in self.events {
            self.store.emit(event);
        }
        Ok(())
    }
}
