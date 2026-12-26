use crate::bases::{self, Entry};
use crate::index::{Changes, Fetched, Index, NoteData};
use crate::links::{Item, ItemId, Names, check_name, clean_name};
use crate::rename::relink;
use crate::search::{Mentions, Query};
use crate::{graph, text};
use portopus_core::model::{Entity, EntityKind, VaultState};
use portopus_core::notes::*;
use portopus_core::{Error, ErrorCode, Result};
use portopus_store::{Store, StoreEvent, note_revision};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};

/// Changes of the store are joined until it is quiet for this long, up to a limit.
const QUIET: Duration = Duration::from_millis(30);
const MAX_WAIT: Duration = Duration::from_millis(250);
/// Attempts to write over records that the sync keeps changing.
const ATTEMPTS: u32 = 5;
const THREADS: usize = 8;

type RecordId = (EntityKind, String);

#[derive(Debug, Clone)]
enum Phase {
    /// Locked, or unlocked a moment ago.
    Empty,
    Building,
    Ready,
    Failed(Error),
}

#[derive(Default)]
struct State {
    index: Option<Index>,
    /// Changes when the vault is locked, so that a build in progress is thrown away.
    generation: u64,
    building: bool,
    /// Something was missed during the build: do it once more.
    again: bool,
}

struct Inner {
    store: Store,
    events: broadcast::Sender<NotesChanged>,
    state: RwLock<State>,
    phase: watch::Sender<Phase>,
    /// Held from reading the store until the index has what was read. Whoever comes later reads
    /// later, so an old value never replaces a newer one.
    apply: tokio::sync::Mutex<()>,
    /// One writing command at a time: what it decided from the index is still true when it writes.
    write: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
pub struct Notes(Arc<Inner>);

/// What a command writes, and what it returns.
struct Plan<T> {
    save: Vec<NoteRecord>,
    delete: Vec<NoteRecord>,
    out: T,
}

impl<T> Plan<T> {
    fn save(save: Vec<NoteRecord>, out: T) -> Self {
        Self {
            save,
            delete: Vec::new(),
            out,
        }
    }
}

fn locked() -> Error {
    Error::new(ErrorCode::VaultLocked, "vault is locked")
}

fn exists() -> Error {
    Error::new(ErrorCode::AlreadyExists, "the name is already in use")
}

fn record_id(record: &NoteRecord) -> RecordId {
    match record {
        NoteRecord::Notebook(r) => (EntityKind::Notebook, r.id.clone()),
        NoteRecord::Folder(r) => (EntityKind::NoteFolder, r.id.clone()),
        NoteRecord::Note(r) => (EntityKind::Note, r.id.clone()),
        NoteRecord::File(r) => (EntityKind::NoteFile, r.id.clone()),
    }
}

fn notebook_id(record: &NoteRecord) -> &str {
    match record {
        NoteRecord::Notebook(r) => &r.id,
        NoteRecord::Folder(r) => &r.notebook_id,
        NoteRecord::Note(r) => &r.notebook_id,
        NoteRecord::File(r) => &r.notebook_id,
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| Error::internal("a task of the notes failed"))?
}

/// Keeps the order of the items.
fn parallel<T: Send, R: Send>(items: Vec<T>, f: impl Fn(T) -> Option<R> + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(THREADS);
    if threads == 1 || items.len() < 64 {
        return items.into_iter().filter_map(f).collect();
    }
    let size = items.len().div_ceil(threads);
    let mut items = items.into_iter();
    let f = &f;
    std::thread::scope(|scope| {
        let mut running = Vec::new();
        loop {
            let chunk: Vec<T> = items.by_ref().take(size).collect();
            if chunk.is_empty() {
                break;
            }
            running.push(scope.spawn(move || chunk.into_iter().filter_map(f).collect::<Vec<R>>()));
        }
        running
            .into_iter()
            .flat_map(|t| t.join().unwrap_or_default())
            .collect()
    })
}

impl Inner {
    fn read(&self) -> RwLockReadGuard<'_, State> {
        self.state.read().unwrap_or_else(PoisonError::into_inner)
    }
    fn write(&self) -> RwLockWriteGuard<'_, State> {
        self.state.write().unwrap_or_else(PoisonError::into_inner)
    }

    fn emit(&self, changes: Changes) {
        if let Some(event) = changes.into_event() {
            // Without subscribers there is nobody to notify.
            let _ = self.events.send(event);
        }
    }

    fn clear(&self) {
        let old = {
            let mut state = self.write();
            let generation = state.generation + 1;
            let old = std::mem::take(&mut *state);
            state.generation = generation;
            self.phase.send_replace(Phase::Empty);
            old
        };
        // Freeing thousands of texts takes a while.
        tokio::task::spawn_blocking(move || drop(old));
    }

    /// `again` when an index that exists (or is being built) may have missed something.
    fn build(self: &Arc<Self>, again: bool) {
        let generation = {
            let mut state = self.write();
            if state.building {
                state.again |= again;
                return;
            }
            if state.index.is_some() && !again {
                return;
            }
            state.building = true;
            if state.index.is_none() {
                self.phase.send_replace(Phase::Building);
            }
            state.generation
        };
        let inner = self.clone();
        tokio::spawn(async move {
            let _guard = inner.apply.lock().await;
            let result = inner.load(generation).await;
            let changes = {
                let mut state = inner.write();
                if state.generation != generation {
                    return;
                }
                state.building = false;
                if !inner.store.is_unlocked() {
                    // The notice of the lock is on its way.
                    inner.phase.send_replace(Phase::Empty);
                    return;
                }
                match result {
                    Ok(index) => {
                        let changes = state.index.as_ref().map(|old| index.changes_since(old));
                        state.index = Some(index);
                        inner.phase.send_replace(Phase::Ready);
                        changes
                    }
                    Err(e) => {
                        tracing::warn!(code = ?e.code, "could not index the notes");
                        state.index = None;
                        state.again = false;
                        inner.phase.send_replace(Phase::Failed(e));
                        None
                    }
                }
            };
            inner.emit(changes.unwrap_or_default());
            if std::mem::take(&mut inner.write().again) {
                inner.build(true);
            }
        });
    }

    async fn load(self: &Arc<Self>, generation: u64) -> Result<Index> {
        let inner = self.clone();
        let runtime = tokio::runtime::Handle::current();
        // Decrypting everything would hold a thread of the runtime.
        blocking(move || {
            let started = std::time::Instant::now();
            let store = &inner.store;
            let current = || store.is_unlocked() && inner.read().generation == generation;
            let notebooks = runtime.block_on(store.list::<Notebook>())?;
            let folders = runtime.block_on(store.list::<NoteFolder>())?;
            let files = runtime.block_on(store.list::<NoteFile>())?;
            let notes = runtime.block_on(store.list::<Note>())?;
            let known: HashSet<&str> = notebooks.iter().map(|n| n.id.as_str()).collect();
            let lost: HashSet<&str> = (notes.iter().map(|n| &n.notebook_id))
                .chain(files.iter().map(|f| &f.notebook_id))
                .chain(folders.iter().map(|f| &f.notebook_id))
                .map(String::as_str)
                .filter(|id| !known.contains(id))
                .collect();
            let lost: Vec<String> = lost.into_iter().map(str::to_owned).collect();
            let deleted = runtime.block_on(inner.deleted(&lost))?;
            let read = started.elapsed();
            let total = notes.len();
            let notes = parallel(notes, |note| {
                current().then(|| Arc::new(NoteData::new(note)))
            });
            if notes.len() != total || !current() {
                return Err(if store.is_unlocked() {
                    Error::internal("the notes were not all indexed")
                } else {
                    locked()
                });
            }
            let index = Index::build(notebooks, folders, notes, files, deleted);
            tracing::debug!(notes = total, ?read, total = ?started.elapsed(), "notes indexed");
            Ok(index)
        })
        .await
    }

    async fn get<T: Entity>(&self, id: &str) -> Result<Option<T>> {
        match self.store.get::<T>(id).await {
            Ok(value) => Ok(Some(value)),
            Err(e) if e.code == ErrorCode::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn deleted(&self, notebooks: &[String]) -> Result<Vec<Notebook>> {
        if notebooks.is_empty() {
            return Ok(Vec::new());
        }
        self.store.deleted_notebooks(notebooks).await
    }

    /// Brings the records from the store to the index and tells who listens. `arrived`: see
    /// [`Index::apply`].
    async fn refresh(self: &Arc<Self>, ids: Vec<RecordId>, arrived: HashSet<String>) -> Result<()> {
        let _guard = self.apply.lock().await;
        let mut records = Vec::with_capacity(ids.len());
        let mut notes = Vec::new();
        for (kind, id) in ids {
            match kind {
                EntityKind::Notebook => {
                    let value = self.get(&id).await?;
                    records.push(Fetched::Notebook(id, value));
                }
                EntityKind::NoteFolder => {
                    let value = self.get(&id).await?;
                    records.push(Fetched::Folder(id, value));
                }
                EntityKind::NoteFile => {
                    let value = self.get(&id).await?;
                    records.push(Fetched::File(id, value));
                }
                EntityKind::Note => {
                    let value = self.get::<Note>(&id).await?;
                    notes.push((id, value));
                }
                _ => {}
            }
        }
        // Notebooks that something mentions and that may no longer exist.
        let mut lost: HashSet<String> = notes
            .iter()
            .filter_map(|(_, n)| n.as_ref().map(|n| n.notebook_id.clone()))
            .collect();
        for record in &records {
            match record {
                Fetched::Folder(_, Some(f)) => {
                    lost.insert(f.notebook_id.clone());
                }
                Fetched::File(_, Some(f)) => {
                    lost.insert(f.notebook_id.clone());
                }
                _ => {}
            }
        }
        if let Some(index) = &self.read().index {
            lost.retain(|id| !index.notebooks.contains_key(id));
        }
        for record in &records {
            match record {
                Fetched::Notebook(id, Some(_)) => {
                    lost.remove(id);
                }
                Fetched::Notebook(id, None) => {
                    lost.insert(id.clone());
                }
                _ => {}
            }
        }
        let lost: Vec<String> = lost.into_iter().collect();
        let deleted = self.deleted(&lost).await?;
        let inner = self.clone();
        let changes = blocking(move || {
            let olds: Vec<Option<Arc<NoteData>>> = {
                let state = inner.read();
                let index = state.index.as_ref();
                notes
                    .iter()
                    .map(|(id, _)| index?.notes.get(id.as_str()).cloned())
                    .collect()
            };
            let jobs = notes.into_iter().zip(olds).collect();
            records.extend(parallel(
                jobs,
                |((id, note), old): ((String, Option<Note>), _)| {
                    let data = note.map(|note| match old {
                        Some(old) if old.note == note => old,
                        Some(old)
                            if old.note.body == note.body && old.note.format == note.format =>
                        {
                            Arc::new(NoteData {
                                note,
                                parsed: old.parsed.clone(),
                            })
                        }
                        _ => Arc::new(NoteData::new(note)),
                    });
                    Some(Fetched::Note(id, data))
                },
            ));
            let mut state = inner.write();
            // Without an index there is nothing to update: the next build reads everything.
            Ok(state
                .index
                .as_mut()
                .map(|index| index.apply(records, deleted, &arrived)))
        })
        .await?;
        self.emit(changes.unwrap_or_default());
        Ok(())
    }

    /// Does not make the caller wait: during a build, this only runs at its end.
    fn update(
        self: &Arc<Self>,
        ids: HashSet<RecordId>,
        arrived: HashSet<String>,
    ) -> JoinHandle<()> {
        let inner = self.clone();
        tokio::spawn(async move {
            if let Err(e) = inner.refresh(ids.into_iter().collect(), arrived).await
                && e.code != ErrorCode::VaultLocked
            {
                tracing::warn!(code = ?e.code, "could not update the index of the notes");
                inner.build(true);
            }
        })
    }
}

/// Follows the store until it goes away. Never waits for the index, so that a lock is handled at
/// once.
async fn follow(inner: Weak<Inner>, mut events: broadcast::Receiver<StoreEvent>) {
    let mut pending: HashSet<RecordId> = HashSet::new();
    let mut arrived: HashSet<String> = HashSet::new();
    let mut updating: Option<JoinHandle<()>> = None;
    let mut lagged = false;
    let mut limit = Instant::now();
    loop {
        let event = if pending.is_empty() && !lagged {
            events.recv().await
        } else {
            match timeout_at(limit.min(Instant::now() + QUIET), events.recv()).await {
                Ok(event) => event,
                Err(_) => {
                    let Some(inner) = inner.upgrade() else { return };
                    if updating.as_ref().is_some_and(|u| !u.is_finished()) {
                        // One at a time; meanwhile the changes add up.
                        limit = Instant::now() + MAX_WAIT;
                        continue;
                    }
                    let ids = std::mem::take(&mut pending);
                    let arrived = std::mem::take(&mut arrived);
                    if std::mem::take(&mut lagged) {
                        inner.build(true);
                    } else {
                        updating = Some(inner.update(ids, arrived));
                    }
                    continue;
                }
            }
        };
        if pending.is_empty() && !lagged {
            limit = Instant::now() + MAX_WAIT;
        }
        match event {
            Ok(StoreEvent::Vault(state)) => {
                let Some(inner) = inner.upgrade() else { return };
                // The store has the last word: a notice may be late.
                if state != VaultState::Unlocked || !inner.store.is_unlocked() {
                    pending.clear();
                    arrived.clear();
                    lagged = false;
                    inner.clear();
                }
                if inner.store.is_unlocked() {
                    inner.build(false);
                }
            }
            Ok(StoreEvent::Changed { kind, id, remote }) => {
                if kind == EntityKind::NoteFile && remote {
                    arrived.insert(id.clone());
                }
                if matches!(
                    kind,
                    EntityKind::Notebook
                        | EntityKind::NoteFolder
                        | EntityKind::Note
                        | EntityKind::NoteFile
                ) {
                    pending.insert((kind, id));
                }
            }
            Ok(StoreEvent::Conflicts | StoreEvent::Outbox) => {}
            Err(RecvError::Lagged(_)) => {
                let Some(inner) = inner.upgrade() else { return };
                // The missed notices may include a lock.
                if inner.store.is_unlocked() {
                    lagged = true;
                } else {
                    pending.clear();
                    arrived.clear();
                    inner.clear();
                }
            }
            Err(RecvError::Closed) => return,
        }
    }
}

impl Notes {
    /// Starts following the store: builds the index on unlocking, drops it on locking and applies
    /// what arrives from the sync. Must be called inside a Tokio runtime.
    pub fn start(store: Store) -> Self {
        let events = store.subscribe();
        let inner = Arc::new(Inner {
            store,
            events: broadcast::channel(256).0,
            state: RwLock::default(),
            phase: watch::Sender::new(Phase::Empty),
            apply: tokio::sync::Mutex::default(),
            write: tokio::sync::Mutex::default(),
        });
        if inner.store.is_unlocked() {
            inner.build(false);
        }
        tokio::spawn(follow(Arc::downgrade(&inner), events));
        Self(inner)
    }
    /// Changes already applied to the index, from here or from the sync.
    pub fn subscribe(&self) -> broadcast::Receiver<NotesChanged> {
        self.0.events.subscribe()
    }

    /// Waits for the index.
    async fn ready(&self) -> Result<()> {
        let mut phase = self.0.phase.subscribe();
        let mut waited = false;
        loop {
            if !self.0.store.is_unlocked() {
                return Err(locked());
            }
            let current = phase.borrow_and_update().clone();
            match current {
                Phase::Ready => return Ok(()),
                Phase::Failed(e) if waited => return Err(e),
                // The failure of an earlier command may have been temporary.
                Phase::Failed(_) => self.0.build(false),
                Phase::Empty | Phase::Building => {}
            }
            waited = true;
            if phase.changed().await.is_err() {
                return Err(locked());
            }
        }
    }

    async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Index) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.ready().await?;
        let inner = self.0.clone();
        blocking(move || f(inner.read().index.as_ref().ok_or_else(locked)?)).await
    }

    /// Whether the index has the records as they are in the store.
    async fn is_current(&self, ids: Vec<RecordId>) -> Result<bool> {
        for (kind, id) in ids {
            let inner = &self.0;
            macro_rules! same {
                ($type:ty, $index:ident, $id:ident => $old:expr) => {{
                    let new = inner.get::<$type>(&id).await?;
                    let state = inner.read();
                    let $index = state.index.as_ref().ok_or_else(locked)?;
                    let $id = id.as_str();
                    $old == new.as_ref()
                }};
            }
            let same = match kind {
                EntityKind::Notebook => same!(Notebook, index, id => index.live_notebook(id)),
                EntityKind::NoteFolder => same!(NoteFolder, index, id => index.folders.get(id)),
                EntityKind::NoteFile => same!(NoteFile, index, id => index.files.get(id)),
                EntityKind::Note => {
                    same!(Note, index, id => index.notes.get(id).map(|n| &n.note))
                }
                _ => true,
            };
            if !same {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Decides from the index and writes. If the sync changed one of the records meanwhile, decides
    /// again. The index has the result when it returns.
    async fn change<T: Send + 'static>(
        &self,
        plan: impl Fn(&Index, u64) -> Result<Plan<T>> + Send + Sync + 'static,
    ) -> Result<T> {
        let _guard = self.0.write.lock().await;
        let plan = Arc::new(plan);
        for _ in 0..ATTEMPTS {
            let (decide, now) = (plan.clone(), self.0.store.now());
            let (plan, expected) = self
                .read(move |index| {
                    let mut plan = decide(index, now)?;
                    let used: HashSet<&str> = plan.save.iter().map(notebook_id).collect();
                    let recovered: Vec<_> = used
                        .into_iter()
                        .filter_map(|id| index.recovered_notebook(id).cloned())
                        .collect();
                    let recovered = recovered.into_iter().map(NoteRecord::Notebook);
                    plan.save.extend(recovered);
                    // The texts the decision was based on; the store checks them when writing.
                    let expected = plan
                        .save
                        .iter()
                        .filter_map(|record| match record {
                            NoteRecord::Note(note) => index.notes.get(note.id.as_str()),
                            _ => None,
                        })
                        .map(|n| (n.note.id.clone(), note_revision(&n.note.body)))
                        .collect::<Vec<_>>();
                    Ok((plan, expected))
                })
                .await?;
            let ids: Vec<_> = plan.save.iter().map(record_id).collect();
            if !self.is_current(ids.clone()).await? {
                self.0.refresh(ids, HashSet::new()).await?;
                continue;
            }
            let mut result = Ok(());
            if !plan.save.is_empty() {
                result = self.0.store.notes_save_checked(&plan.save, &expected).await;
            }
            if result.is_ok() && !plan.delete.is_empty() {
                result = self.0.store.notes_delete(&plan.delete).await;
            }
            let ids = ids
                .into_iter()
                .chain(plan.delete.iter().map(record_id))
                .collect();
            if matches!(&result, Err(e) if e.code == ErrorCode::RemoteChanged) {
                self.0.refresh(ids, HashSet::new()).await?;
                continue;
            }
            self.written(ids).await;
            return result.map(|()| plan.out);
        }
        Err(Error::new(
            ErrorCode::RemoteChanged,
            "the notes keep changing",
        ))
    }

    /// After a commit. A failure here does not undo it, and the notice of the store tries again.
    async fn written(&self, ids: Vec<RecordId>) {
        if let Err(e) = self.0.refresh(ids, HashSet::new()).await {
            tracing::warn!(code = ?e.code, "could not update the index of the notes");
        }
    }

    /// After a write that did not go through [`Notes::change`]: updates the index and brings back
    /// the notebook, if it had been deleted on another device.
    async fn written_in(&self, record: RecordId, notebook: impl Fn(&Index) -> Option<String>) {
        let recovered = self.0.read().index.as_ref().and_then(|index| {
            let id = notebook(index)?;
            index.recovered_notebook(&id).cloned()
        });
        let mut ids = vec![record];
        if let Some(recovered) = recovered {
            ids.push((EntityKind::Notebook, recovered.id.clone()));
            let record = NoteRecord::Notebook(recovered);
            // It stays listed, and the next write tries again.
            if let Err(e) = self.0.store.notes_save(&[record]).await {
                tracing::warn!(code = ?e.code, "could not bring back a notebook");
            }
        }
        self.written(ids).await;
    }

    pub async fn notebooks(&self) -> Result<Vec<Notebook>> {
        self.read(|index| {
            let mut out: Vec<_> = index.notebooks.values().cloned().collect();
            out.sort_by(|a, b| {
                let name = |n: &Notebook| (n.name.to_lowercase(), n.id.clone());
                a.sort
                    .total_cmp(&b.sort)
                    .then_with(|| name(a).cmp(&name(b)))
            });
            Ok(out)
        })
        .await
    }
    /// An empty id creates.
    pub async fn notebook_save(&self, value: Notebook) -> Result<Notebook> {
        if value.name.trim().is_empty() {
            return Err(Error::invalid("the name is empty").with_detail("nameEmpty"));
        }
        self.ready().await?;
        let _guard = self.0.write.lock().await;
        let saved = self.0.store.save(&value).await?;
        self.written(vec![(EntityKind::Notebook, saved.id.clone())])
            .await;
        Ok(saved)
    }
    /// With everything in it, permanently.
    pub async fn notebook_delete(&self, id: &str) -> Result<()> {
        let id = id.to_owned();
        self.change(move |index, _| {
            index.notebook(&id)?;
            let notes = index.notes.values().map(|n| &n.note);
            let mut delete: Vec<_> = notes
                .filter(|n| n.notebook_id == id)
                .cloned()
                .map(NoteRecord::Note)
                .collect();
            let files = index.files.values().filter(|f| f.notebook_id == id);
            delete.extend(files.cloned().map(NoteRecord::File));
            let folders = index.folders.values().filter(|f| f.notebook_id == id);
            delete.extend(folders.cloned().map(NoteRecord::Folder));
            let notebook = index.live_notebook(&id).cloned();
            delete.extend(notebook.map(NoteRecord::Notebook));
            Ok(Plan {
                save: Vec::new(),
                delete,
                out: (),
            })
        })
        .await
    }
    /// Sorted by path. Folders that do not exist, or that are inside themselves, become the root.
    pub async fn tree(&self, notebook_id: &str) -> Result<NotesTree> {
        let notebook = notebook_id.to_owned();
        self.read(move |index| index.tree(&notebook)).await
    }

    pub async fn get(&self, id: &str) -> Result<NoteDoc> {
        let id = id.to_owned();
        self.read(move |index| {
            let data = index.note(&id)?;
            Ok(NoteDoc {
                meta: index.meta(data),
                body: data.note.body.clone(),
                revision: note_revision(&data.note.body),
            })
        })
        .await
    }
    /// A name already in use in the folder gets a number.
    pub async fn create(
        &self,
        notebook_id: &str,
        folder_id: Option<&str>,
        name: &str,
        format: NoteFormat,
        body: &str,
    ) -> Result<NoteDoc> {
        check_name(name)?;
        let note = Note {
            id: portopus_core::new_id(),
            notebook_id: notebook_id.to_owned(),
            folder_id: folder_id.map(str::to_owned),
            name: name.to_owned(),
            format,
            body: body.to_owned(),
            ..Note::default()
        };
        let id = note.id.clone();
        self.change(move |index, now| {
            let folder = note.folder_id.as_deref();
            index.check_folder(&note.notebook_id, folder)?;
            let extension = format!(".{}", format.extension());
            let names = index.names(&note.notebook_id);
            let note = Note {
                name: names.free_name(folder, &note.name, &extension),
                created_at: now,
                updated_at: now,
                ..note.clone()
            };
            Ok(Plan::save(vec![NoteRecord::Note(note)], ()))
        })
        .await?;
        self.get(&id).await
    }
    /// `RemoteChanged` if the text is no longer that of `revision`.
    pub async fn save(&self, id: &str, body: &str, revision: &str) -> Result<NoteSaved> {
        self.ready().await?;
        let _guard = self.0.write.lock().await;
        let saved = self.0.store.note_save_body(id, body, revision).await;
        let record = (EntityKind::Note, id.to_owned());
        if matches!(&saved, Ok(saved) if saved.revision != revision) {
            self.written_in(record, |index| {
                Some(index.notes.get(id)?.note.notebook_id.clone())
            })
            .await;
        } else {
            // Also when refused, so that the caller finds the new text on reading again.
            self.written(vec![record]).await;
        }
        saved
    }
    /// Creates the folders of the path that are missing. An empty path is the root (`None`).
    pub async fn folder_ensure(&self, notebook_id: &str, path: &str) -> Result<Option<NoteFolder>> {
        let notebook = notebook_id.to_owned();
        let parts: Vec<String> = path
            .split('/')
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect();
        for part in &parts {
            check_name(part)?;
        }
        self.change(move |index, _| {
            index.notebook(&notebook)?;
            let names = index.names(&notebook);
            let mut last: Option<NoteFolder> = None;
            let mut created = Vec::new();
            for part in &parts {
                let parent = last.take().map(|f| f.id);
                let known = names
                    .child_folder(parent.as_deref(), part)
                    .filter(|_| created.is_empty())
                    .and_then(|id| index.folders.get(id));
                last = Some(match known {
                    Some(folder) => NoteFolder {
                        parent_id: parent,
                        ..folder.clone()
                    },
                    None => {
                        let folder = NoteFolder {
                            id: portopus_core::new_id(),
                            notebook_id: notebook.clone(),
                            parent_id: parent,
                            name: part.clone(),
                        };
                        created.push(NoteRecord::Folder(folder.clone()));
                        folder
                    }
                });
            }
            Ok(Plan::save(created, last))
        })
        .await
    }
    /// Changes the name and, if asked, the links that would break or lead to another item. Returns how many notes had
    /// links rewritten. `AlreadyExists` if the name is taken. The name of an attachment includes
    /// the extension.
    pub async fn rename(&self, item: &NoteItemRef, name: &str, update_links: bool) -> Result<u32> {
        check_name(name)?;
        let (item, name) = (item.clone(), name.to_owned());
        self.change(move |index, now| {
            let mut edit = Edit::new(index, notebook_of(index, &item)?);
            match &item {
                NoteItemRef::Note { id } => {
                    let note = &index.note(id)?.note;
                    check_kept(note.trashed_at)?;
                    edit.place_note(Note {
                        name: name.clone(),
                        ..note.clone()
                    })?;
                }
                NoteItemRef::File { id } => {
                    let file = index.file(id)?;
                    check_kept(file.trashed_at)?;
                    edit.place_file(NoteFile {
                        mime: text::mime(&name).to_owned(),
                        name: name.clone(),
                        ..file.clone()
                    })?;
                }
                NoteItemRef::Folder { id } => {
                    let folder = folder_of(index, id)?;
                    let parent = edit.names.parent(id);
                    if edit
                        .names
                        .child_folder(parent, &name)
                        .is_some_and(|other| other != id)
                    {
                        return Err(exists());
                    }
                    edit.place_folder(NoteFolder {
                        name: name.clone(),
                        ..folder.clone()
                    });
                }
            }
            Ok(edit.finish(update_links, now))
        })
        .await
    }
    /// Links that would break or lead to another item are rewritten. Returns how many notes changed.
    pub async fn move_items(&self, items: &[NoteItemRef], folder_id: Option<&str>) -> Result<u32> {
        let items = items.to_vec();
        let folder_id = folder_id.map(str::to_owned);
        self.change(move |index, now| {
            let Some(first) = items.first() else {
                return Ok(Plan::save(Vec::new(), 0));
            };
            let notebook = notebook_of(index, first)?;
            let target = folder_id.as_deref();
            index.check_folder(notebook, target)?;
            let mut edit = Edit::new(index, notebook);
            for item in outermost(index, notebook, &items)? {
                match item {
                    NoteItemRef::Note { id } => {
                        let note = &index.note(id)?.note;
                        check_kept(note.trashed_at)?;
                        if edit.names.folder(note.folder_id.as_deref()) != target {
                            edit.place_note(Note {
                                folder_id: folder_id.clone(),
                                ..note.clone()
                            })?;
                        }
                    }
                    NoteItemRef::File { id } => {
                        let file = index.file(id)?;
                        check_kept(file.trashed_at)?;
                        if edit.names.folder(file.folder_id.as_deref()) != target {
                            edit.place_file(NoteFile {
                                folder_id: folder_id.clone(),
                                ..file.clone()
                            })?;
                        }
                    }
                    NoteItemRef::Folder { id } => {
                        let folder = folder_of(index, id)?;
                        if edit.names.is_inside(target, id) {
                            return Err(Error::invalid("a folder cannot go inside itself")
                                .with_detail("folderInsideItself"));
                        }
                        if edit.names.parent(id) == target {
                            continue;
                        }
                        if edit.names.child_folder(target, &folder.name).is_some() {
                            return Err(exists());
                        }
                        edit.place_folder(NoteFolder {
                            parent_id: folder_id.clone(),
                            ..folder.clone()
                        });
                    }
                }
            }
            // The destination may be shown in the root only because of a cycle. Without undoing
            // it, what is moved could close it again.
            let mut at = target.map(str::to_owned).filter(|_| edit.has_folders());
            while let Some(folder) = at.take().and_then(|id| index.folders.get(&id)) {
                let parent = edit.names.parent(&folder.id).map(str::to_owned);
                if folder.parent_id != parent && !edit.is_placed(&folder.id) {
                    edit.place_folder(NoteFolder {
                        parent_id: parent.clone(),
                        ..folder.clone()
                    });
                }
                at = parent;
            }
            Ok(edit.finish(true, now))
        })
        .await
    }
    /// A folder takes what is in it to the trash, and the folder itself is deleted.
    pub async fn trash(&self, items: &[NoteItemRef]) -> Result<()> {
        let items = items.to_vec();
        self.change(move |index, now| {
            let mut notes: HashSet<&str> = HashSet::new();
            let mut files: HashSet<&str> = HashSet::new();
            let mut folders: HashSet<&str> = HashSet::new();
            for item in &items {
                match item {
                    NoteItemRef::Note { id } => {
                        notes.insert(&index.note(id)?.note.id);
                    }
                    NoteItemRef::File { id } => {
                        files.insert(&index.file(id)?.id);
                    }
                    NoteItemRef::Folder { id } => {
                        let notebook = &folder_of(index, id)?.notebook_id;
                        let names = index.names(notebook);
                        let inside = |folder: &Option<String>| {
                            names.is_inside(names.folder(folder.as_deref()), id)
                        };
                        let of = |other: &String| other == notebook;
                        folders.extend(
                            index
                                .folders
                                .values()
                                .filter(|f| of(&f.notebook_id) && names.is_inside(Some(&f.id), id))
                                .map(|f| f.id.as_str()),
                        );
                        notes.extend(
                            index
                                .notes_of(notebook)
                                .filter(|n| inside(&n.note.folder_id))
                                .map(|n| n.note.id.as_str()),
                        );
                        files.extend(
                            index
                                .files
                                .values()
                                .filter(|f| of(&f.notebook_id) && inside(&f.folder_id))
                                .map(|f| f.id.as_str()),
                        );
                    }
                }
            }
            let mut save = Vec::new();
            for id in notes {
                let note = &index.note(id)?.note;
                if note.trashed_at.is_none() {
                    save.push(NoteRecord::Note(Note {
                        trashed_at: Some(now),
                        ..note.clone()
                    }));
                }
            }
            for id in files {
                let file = index.file(id)?;
                if file.trashed_at.is_none() {
                    save.push(NoteRecord::File(NoteFile {
                        trashed_at: Some(now),
                        ..file.clone()
                    }));
                }
            }
            let delete = folders
                .into_iter()
                .filter_map(|id| index.folders.get(id).cloned())
                .map(NoteRecord::Folder)
                .collect();
            Ok(Plan {
                save,
                delete,
                out: (),
            })
        })
        .await
    }
    /// To `folder_id`; without it, to the original folder, or to the root if that no longer exists.
    /// A name in use there gets a number.
    pub async fn restore(&self, items: &[NoteItemRef], folder_id: Option<&str>) -> Result<()> {
        let items = items.to_vec();
        let target = folder_id.map(str::to_owned);
        self.change(move |index, _| {
            let mut books: HashMap<&str, Names> = HashMap::new();
            let mut seen = HashSet::new();
            let mut save = Vec::new();
            for item in items.iter().filter(|i| seen.insert(*i)) {
                let notebook = notebook_of(index, item)?;
                index.check_folder(notebook, target.as_deref())?;
                let names = books
                    .entry(notebook)
                    .or_insert_with(|| index.names(notebook).into_owned());
                match item {
                    NoteItemRef::Note { id } => {
                        let note = &index.note(id)?.note;
                        if note.trashed_at.is_none() {
                            continue;
                        }
                        let folder = target.as_deref().or(note.folder_id.as_deref());
                        let folder = names.folder(folder);
                        let extension = format!(".{}", note.format.extension());
                        let name = names.free_name(folder, &note.name, &extension);
                        let place = Item::note(folder, &name, note.format);
                        let folder_id = folder.map(str::to_owned);
                        names.set(ItemId::note(id), Some(place));
                        save.push(NoteRecord::Note(Note {
                            folder_id,
                            name,
                            trashed_at: None,
                            ..note.clone()
                        }));
                    }
                    NoteItemRef::File { id } => {
                        let file = index.file(id)?;
                        if file.trashed_at.is_none() {
                            continue;
                        }
                        let folder = target.as_deref().or(file.folder_id.as_deref());
                        let folder = names.folder(folder);
                        let name = free_file_name(names, folder, &file.name);
                        let folder_id = folder.map(str::to_owned);
                        names.set(ItemId::file(id), Some(Item::file(folder, &name)));
                        save.push(NoteRecord::File(NoteFile {
                            folder_id,
                            name,
                            trashed_at: None,
                            ..file.clone()
                        }));
                    }
                    NoteItemRef::Folder { .. } => {
                        return Err(Error::invalid("folders do not go to the trash"));
                    }
                }
            }
            Ok(Plan::save(save, ()))
        })
        .await
    }
    /// Permanently deletes items of the trash.
    pub async fn purge(&self, items: &[NoteItemRef]) -> Result<()> {
        let items = items.to_vec();
        self.change(move |index, _| {
            let mut delete = Vec::new();
            for item in &items {
                let (trashed_at, record) = match item {
                    NoteItemRef::Note { id } => match index.notes.get(id.as_str()) {
                        Some(n) => (n.note.trashed_at, NoteRecord::Note(n.note.clone())),
                        None => continue,
                    },
                    NoteItemRef::File { id } => match index.files.get(id) {
                        Some(f) => (f.trashed_at, NoteRecord::File(f.clone())),
                        None => continue,
                    },
                    NoteItemRef::Folder { .. } => {
                        return Err(Error::invalid("folders do not go to the trash"));
                    }
                };
                if trashed_at.is_none() {
                    return Err(Error::invalid("the item is not in the trash"));
                }
                delete.push(record);
            }
            Ok(Plan {
                save: Vec::new(),
                delete,
                out: (),
            })
        })
        .await
    }

    pub async fn links(&self, id: &str) -> Result<NoteLinks> {
        let id = id.to_owned();
        self.read(move |index| index.links(&id)).await
    }
    /// Mentions of the name or of an alias that are not links.
    pub async fn unlinked(&self, id: &str) -> Result<Vec<NoteMatches>> {
        let id = id.to_owned();
        let (mentions, notes) = self
            .read(move |index| {
                let data = index.note(&id)?;
                let names = std::iter::once(&data.note.name).chain(&data.parsed.aliases);
                let notebook = &data.note.notebook_id;
                let others = with_paths(index, index.notes_of(notebook));
                let others = others
                    .into_iter()
                    .filter(|(_, n)| n.note.id != id && n.note.format != NoteFormat::Base);
                Ok((
                    Mentions::new(names.map(String::as_str)),
                    others.collect::<Vec<_>>(),
                ))
            })
            .await?;
        let Some(mentions) = mentions else {
            return Ok(Vec::new());
        };
        blocking(move || {
            Ok(parallel(notes, |(_, note)| {
                let ranges = mentions.find(&note);
                (!ranges.is_empty()).then(|| found(&note, ranges))
            }))
        })
        .await
    }
    pub async fn anchors(&self, id: &str) -> Result<NoteAnchors> {
        let id = id.to_owned();
        self.read(move |index| index.anchors(&id)).await
    }
    /// Resolves link targets (`path#subpath`, without alias) as seen from a note. The paths returned
    /// have the extension.
    pub async fn resolve(
        &self,
        notebook_id: &str,
        from: Option<&str>,
        targets: &[String],
    ) -> Result<Vec<Option<NoteTarget>>> {
        let notebook = notebook_id.to_owned();
        let from = from.map(str::to_owned);
        let targets = targets.to_vec();
        self.read(move |index| index.resolve(&notebook, from.as_deref(), &targets))
            .await
    }
    /// Shortest link text that resolves to the item from `from`.
    pub async fn link_text(&self, from: Option<&str>, item: &NoteItemRef) -> Result<String> {
        let (from, item) = (from.map(str::to_owned), item.clone());
        self.read(move |index| index.link_text(from.as_deref(), &item))
            .await
    }
    pub async fn tags(&self, notebook_id: &str) -> Result<Vec<NoteTag>> {
        let notebook = notebook_id.to_owned();
        self.read(move |index| {
            index.notebook(&notebook)?;
            Ok(graph::tags(index, &notebook))
        })
        .await
    }
    pub async fn properties(&self, notebook_id: &str) -> Result<Vec<NoteProperty>> {
        let notebook = notebook_id.to_owned();
        self.read(move |index| graph::properties(index, &notebook))
            .await
    }
    pub async fn property_values(&self, notebook_id: &str, name: &str) -> Result<Vec<String>> {
        let (notebook, name) = (notebook_id.to_owned(), name.to_owned());
        self.read(move |index| {
            index.notebook(&notebook)?;
            Ok(graph::property_values(index, &notebook, &name))
        })
        .await
    }
    /// Obsidian's search syntax. `InvalidInput` when it cannot be parsed. First the notes with the
    /// text in the name, then the most recent.
    pub async fn search(
        &self,
        notebook_id: Option<&str>,
        query: &str,
        limit: u32,
    ) -> Result<Vec<NoteMatches>> {
        let notebook = notebook_id.map(str::to_owned);
        let query = Query::parse(query);
        let notes = self
            .read(move |index| {
                Ok(match &notebook {
                    Some(id) => {
                        index.notebook(id)?;
                        with_paths(index, index.notes_of(id))
                    }
                    None => index
                        .notebooks
                        .keys()
                        .flat_map(|id| with_paths(index, index.notes_of(id)))
                        .collect(),
                })
            })
            .await?;
        let Some(query) = query? else {
            return Ok(Vec::new());
        };
        // From here on without the lock: a slow expression does not hold a save.
        blocking(move || {
            let mut notes = parallel(notes, |(path, note)| {
                query
                    .matches(&note, &path)
                    .then(|| (query.in_name(&path), path, note))
            });
            notes.sort_by(|(in_a, path_a, a), (in_b, path_b, b)| {
                in_b.cmp(in_a)
                    .then_with(|| b.note.updated_at.cmp(&a.note.updated_at))
                    .then_with(|| path_a.cmp(path_b))
            });
            notes.truncate(limit as usize);
            Ok(parallel(notes, |(_, path, note)| {
                let ranges = query.ranges(&note, &path);
                Some(found(&note, ranges))
            }))
        })
        .await
    }
    pub async fn graph(&self, notebook_id: &str, options: &NoteGraphOptions) -> Result<NoteGraph> {
        let (notebook, options) = (notebook_id.to_owned(), options.clone());
        self.read(move |index| graph::graph(index, &notebook, &options))
            .await
    }
    /// Notes with a `portopus://host/<id>` or `portopus://database/<id>` link.
    pub async fn for_entity(&self, kind: &str, id: &str) -> Result<Vec<NoteMeta>> {
        let (kind, id) = (kind.to_owned(), id.to_owned());
        self.read(move |index| Ok(index.for_entity(&kind, &id)))
            .await
    }
    /// `context` is the note where the base is shown.
    pub async fn base_query(
        &self,
        notebook_id: &str,
        source: &str,
        view: Option<&str>,
        context: Option<&str>,
        offset_minutes: i32,
    ) -> Result<BaseResult> {
        let notebook = notebook_id.to_owned();
        let context = context.map(str::to_owned);
        let (entries, context) = self
            .read(move |index| {
                index.notebook(&notebook)?;
                let entries = index.entries(&notebook);
                let context = context.and_then(|id| {
                    let item = NoteItemRef::Note { id: id.clone() };
                    let known = entries.iter().find(|e| e.item == item).cloned();
                    // The one in the trash is not among the entries.
                    known.or_else(|| {
                        let data = index.notes.get(id.as_str())?;
                        Some(index.note_entry(&index.names(&data.note.notebook_id), data))
                    })
                });
                Ok::<(Vec<Entry>, Option<Entry>), Error>((entries, context))
            })
            .await?;
        let (source, view) = (source.to_owned(), view.map(str::to_owned));
        let now = self.0.store.now();
        blocking(move || {
            bases::evaluate(
                &source,
                view.as_deref(),
                &entries,
                context.as_ref(),
                now,
                offset_minutes,
            )
        })
        .await
    }

    /// The type comes from the extension. A name that is not valid here is adjusted, and one in use
    /// gets a number.
    pub async fn file_add(
        &self,
        notebook_id: &str,
        folder_id: Option<&str>,
        name: &str,
        data: &[u8],
    ) -> Result<NoteFile> {
        let _guard = self.0.write.lock().await;
        let (notebook, folder) = (notebook_id.to_owned(), folder_id.map(str::to_owned));
        let (wanted, now) = (clean_name(name), self.0.store.now());
        let file = self
            .read(move |index| {
                let folder = folder.as_deref();
                index.check_folder(&notebook, folder)?;
                Ok(NoteFile {
                    name: free_file_name(&index.names(&notebook), folder, &wanted),
                    folder_id: folder.map(str::to_owned),
                    mime: text::mime(&wanted).to_owned(),
                    notebook_id: notebook.clone(),
                    created_at: now,
                    ..NoteFile::default()
                })
            })
            .await?;
        let file = self.0.store.note_file_add(file, data).await?;
        self.written_in((EntityKind::NoteFile, file.id.clone()), |_| {
            Some(file.notebook_id.clone())
        })
        .await;
        Ok(file)
    }
    /// `NotFound` with detail `contentPending` when the content has not been synced yet.
    pub async fn file_read(&self, id: &str) -> Result<Vec<u8>> {
        let id = id.to_owned();
        let content = self
            .read(move |index| Ok(index.file(&id)?.content_id.clone()))
            .await?;
        match self.0.store.blob(&content).await? {
            Some(mut data) => Ok(std::mem::take(&mut *data)),
            None => Err(Error::not_found("content").with_detail("contentPending")),
        }
    }

    pub async fn versions(&self, id: &str) -> Result<Vec<NoteVersion>> {
        self.0.store.note_versions(id).await
    }
    /// Puts the current text in the version history, before something replaces it.
    pub async fn keep_version(&self, id: &str) -> Result<()> {
        self.0.store.note_keep_version(id).await
    }
    pub async fn version(&self, version_id: &str) -> Result<String> {
        self.0.store.note_version(version_id).await
    }
}

fn found(note: &NoteData, ranges: Vec<std::ops::Range<usize>>) -> NoteMatches {
    let (matches, total) = text::lines(note.text(), ranges);
    NoteMatches {
        note_id: note.note.id.clone(),
        matches,
        total,
    }
}

/// With extension, sorted.
fn with_paths<'a>(
    index: &Index,
    notes: impl Iterator<Item = &'a Arc<NoteData>>,
) -> Vec<(String, Arc<NoteData>)> {
    let mut out: Vec<_> = notes
        .map(|n| {
            let names = index.names(&n.note.notebook_id);
            (names.path(&ItemId::note(&n.note.id)), n.clone())
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn folder_of<'a>(index: &'a Index, id: &str) -> Result<&'a NoteFolder> {
    index
        .folders
        .get(id)
        .ok_or_else(|| Error::not_found("folder"))
}

fn notebook_of<'a>(index: &'a Index, item: &NoteItemRef) -> Result<&'a str> {
    Ok(match item {
        NoteItemRef::Note { id } => &index.note(id)?.note.notebook_id,
        NoteItemRef::File { id } => &index.file(id)?.notebook_id,
        NoteItemRef::Folder { id } => &folder_of(index, id)?.notebook_id,
    })
}

fn check_kept(trashed_at: Option<u64>) -> Result<()> {
    match trashed_at {
        Some(_) => Err(Error::invalid("the item is in the trash")),
        None => Ok(()),
    }
}

/// Without what goes along with another item of the list, all of them from the same notebook.
fn outermost<'a>(
    index: &Index,
    notebook: &str,
    items: &'a [NoteItemRef],
) -> Result<Vec<&'a NoteItemRef>> {
    let names = index.names(notebook);
    let folders: Vec<&str> = items
        .iter()
        .filter_map(|i| match i {
            NoteItemRef::Folder { id } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items.iter().filter(|i| seen.insert(*i)) {
        if notebook_of(index, item)? != notebook {
            return Err(Error::invalid("the items are from different notebooks"));
        }
        let above = match item {
            NoteItemRef::Note { id } => index.note(id)?.note.folder_id.as_deref(),
            NoteItemRef::File { id } => index.file(id)?.folder_id.as_deref(),
            NoteItemRef::Folder { id } => names.parent(id),
        };
        let above = names.folder(above);
        if !folders.iter().any(|f| names.is_inside(above, f)) {
            out.push(item);
        }
    }
    Ok(out)
}

fn free_file_name(names: &Names, folder: Option<&str>, name: &str) -> String {
    let (stem, extension) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    format!("{}{extension}", names.free_name(folder, stem, extension))
}

/// Items that change place or name together.
struct Edit<'a> {
    index: &'a Index,
    notebook: &'a str,
    /// Where everything will be.
    names: Names,
    notes: HashMap<String, Note>,
    files: Vec<NoteFile>,
    folders: HashMap<String, NoteFolder>,
}

impl<'a> Edit<'a> {
    fn new(index: &'a Index, notebook: &'a str) -> Self {
        Self {
            names: index.names(notebook).into_owned(),
            index,
            notebook,
            notes: HashMap::new(),
            files: Vec::new(),
            folders: HashMap::new(),
        }
    }

    fn place(&mut self, id: ItemId, item: Item) -> Result<()> {
        let folder = item.folder.as_deref();
        if self.names.is_taken(folder, &item.file_name, Some(&id)) {
            return Err(exists());
        }
        self.names.set(id, Some(item));
        Ok(())
    }
    fn place_note(&mut self, note: Note) -> Result<()> {
        let item = Item::note(note.folder_id.as_deref(), &note.name, note.format);
        self.place(ItemId::note(&note.id), item)?;
        self.notes.insert(note.id.clone(), note);
        Ok(())
    }
    fn place_file(&mut self, file: NoteFile) -> Result<()> {
        let item = Item::file(file.folder_id.as_deref(), &file.name);
        self.place(ItemId::file(&file.id), item)?;
        self.files.push(file);
        Ok(())
    }
    fn place_folder(&mut self, folder: NoteFolder) {
        self.folders.insert(folder.id.clone(), folder);
        let (placed, notebook) = (&self.folders, self.notebook);
        let all = self.index.folders.values();
        self.names.set_folders(
            all.filter(|f| f.notebook_id == notebook)
                .map(|f| placed.get(&f.id).unwrap_or(f)),
        );
    }
    fn has_folders(&self) -> bool {
        !self.folders.is_empty()
    }
    fn is_placed(&self, folder: &str) -> bool {
        self.folders.contains_key(folder)
    }

    /// Returns how many notes had links rewritten.
    fn finish(mut self, update_links: bool, now: u64) -> Plan<u32> {
        let edited = if update_links {
            relink(self.index, self.notebook, &self.names)
        } else {
            Vec::new()
        };
        let count = edited.len() as u32;
        for note in edited {
            let placed = self.notes.remove(&note.id);
            let note = Note {
                body: note.body.clone(),
                updated_at: now,
                ..placed.unwrap_or(note)
            };
            self.notes.insert(note.id.clone(), note);
        }
        // Only what changes: a rename to the same name writes nothing.
        let index = self.index;
        let changed = |n: &Note| index.notes.get(n.id.as_str()).is_none_or(|o| o.note != *n);
        let notes = self.notes.into_values().filter(changed);
        let files = self.files.into_iter();
        let files = files.filter(|f| index.files.get(&f.id) != Some(f));
        let folders = self.folders.into_values();
        let folders = folders.filter(|f| index.folders.get(&f.id) != Some(f));
        let save = notes
            .map(NoteRecord::Note)
            .chain(files.map(NoteRecord::File))
            .chain(folders.map(NoteRecord::Folder))
            .collect();
        Plan::save(save, count)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use portopus_core::Secret;
    use portopus_vault::KdfParams;

    async fn eventually(check: impl Fn() -> bool) {
        for _ in 0..200 {
            if check() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(check());
    }

    #[tokio::test]
    async fn locking_does_not_wait_for_a_build() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
        let notes = Notes::start(store.clone());
        store
            .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
            .await
            .unwrap();
        let inner = notes.0.clone();
        let id = {
            let book = Notebook {
                name: "Work".into(),
                ..Notebook::default()
            };
            let book = notes.notebook_save(book).await.unwrap().id;
            let doc = notes.create(&book, None, "a", NoteFormat::Markdown, "text");
            doc.await.unwrap().meta.id
        };

        // As a build that takes long would hold it, with changes waiting for its end.
        let build = inner.apply.lock().await;
        let revision = note_revision("text");
        store.note_save_body(&id, "new", &revision).await.unwrap();
        tokio::time::sleep(QUIET * 5).await;
        store.lock();
        eventually(|| inner.read().index.is_none()).await;

        // What was being read when it locked is not kept.
        let generation = inner.read().generation;
        assert!(inner.load(generation).await.is_err());
        store.unlock(Secret::new("master")).await.unwrap();
        eventually(|| inner.read().building).await;
        assert!(inner.load(generation.wrapping_sub(1)).await.is_err());
        // Locked while the new build waits: nothing is installed at the end.
        store.lock();
        drop(build);
        eventually(|| !inner.read().building).await;
        tokio::time::sleep(QUIET * 5).await;
        assert!(inner.read().index.is_none());
        store.unlock(Secret::new("master")).await.unwrap();
        assert_eq!(notes.get(&id).await.unwrap().body, "new");
    }
}
