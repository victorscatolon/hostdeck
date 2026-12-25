//! The service. Its commands are spread by subject over the modules below.
mod bridge;
mod code;
mod environments;
mod files;
mod kept;
mod links;
mod records;
mod run;
mod send;
mod streams;
mod tokens;

pub use kept::ApiPreview;
pub use send::Events;

use crate::folder::Folder;
use crate::index::{Changes, Fetched, Index, Shelf};
use crate::report::Report;
use crate::responses::Responses;
use crate::secrets::{self, Owner, Settler};
use hostdeck_core::api::*;
use hostdeck_core::model::{Entity, EntityKind, VaultState};
use hostdeck_core::{Error, ErrorCode, Result};
use hostdeck_store::{ApiRecord, ApiWrite, Store, StoreEvent};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{MutexGuard, broadcast, watch};
use tokio::time::{Instant, timeout_at};
use tokio_util::sync::CancellationToken;

/// Changes of the store are joined until it is quiet for this long, up to a limit.
const QUIET: Duration = Duration::from_millis(30);
const MAX_WAIT: Duration = Duration::from_millis(250);
/// With more changes than this at once, reading everything is faster.
const MANY: usize = 500;

use send::lock;

type RecordId = (EntityKind, String);

/// Opens the SSH hosts that requests go through.
pub trait ApiHosts: Send + Sync {
    fn dialer(&self, host_id: &str) -> Arc<dyn hostdeck_http::HostDialer>;
}

pub struct ApiOptions {
    /// Executable that runs the scripts: see `hostdeck_script::ScriptHost::new`.
    pub script_program: std::path::PathBuf,
    pub hosts: Arc<dyn ApiHosts>,
    /// How often the linked folders are looked at.
    pub link_poll: Duration,
}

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

pub(crate) struct Inner {
    store: Store,
    options: ApiOptions,
    events: broadcast::Sender<ApiChanged>,
    state: RwLock<State>,
    phase: watch::Sender<Phase>,
    /// Held from reading the store until the index has what was read. Whoever comes later reads
    /// later, so an old value never replaces a newer one.
    apply: tokio::sync::Mutex<()>,
    /// One writing command at a time: what it decided from the index is still true when it writes.
    write: tokio::sync::Mutex<()>,
    /// Ends what is going on when the vault is locked.
    open: RwLock<CancellationToken>,
    engine: hostdeck_http::Engine,
    scripts: hostdeck_script::ScriptHost,
    responses: Mutex<Responses>,
    jars: Mutex<HashMap<String, Arc<hostdeck_http::CookieJar>>>,
    checker: Mutex<Option<kept::SpecChecker>>,
    reports: Mutex<VecDeque<Arc<Report>>>,
    /// Linked collections, as their files were read.
    links: Mutex<HashMap<String, Arc<Folder>>>,
    streams: Mutex<HashMap<String, streams::Talk>>,
    tokens: Mutex<tokens::Tokens>,
    renewing: tokio::sync::Mutex<()>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Api(Arc<Inner>);

fn locked() -> Error {
    Error::new(ErrorCode::VaultLocked, "vault is locked")
}

pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| Error::internal("a task of the API client failed"))?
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
        let mut open = self.open.write().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *open).cancel();
        drop(open);
        let responses = std::mem::take(&mut *lock(&self.responses));
        lock(&self.jars).clear();
        lock(&self.links).clear();
        *lock(&self.checker) = None;
        lock(&self.streams).clear();
        *lock(&self.tokens) = tokens::Tokens::default();
        let reports = std::mem::take(&mut *lock(&self.reports));
        // Connections may be authenticated.
        self.engine.close_idle();
        tokio::task::spawn_blocking(move || drop((old, responses, reports)));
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
            let guard = inner.apply.lock().await;
            let result = inner.load().await;
            let read = result.is_ok();
            {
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
                    Ok(mut index) => {
                        if let Some(old) = state.index.take() {
                            index.keep_linked(old);
                        }
                        state.index = Some(index);
                    }
                    Err(e) => {
                        tracing::warn!(code = ?e.code, "could not read the API collections");
                        state.index = None;
                        state.again = false;
                        inner.phase.send_replace(Phase::Failed(e));
                    }
                }
            }
            drop(guard);
            if read {
                inner.open_links().await;
                {
                    let state = inner.read();
                    if state.generation != generation || state.index.is_none() {
                        return;
                    }
                    inner.phase.send_replace(Phase::Ready);
                }
                inner.sweep().await;
            }
            // An empty notice makes the UI reload everything.
            let _ = inner.events.send(ApiChanged::default());
            if std::mem::take(&mut inner.write().again) {
                inner.build(true);
            }
        });
    }

    async fn load(self: &Arc<Self>) -> Result<Index> {
        let store = self.store.clone();
        let runtime = tokio::runtime::Handle::current();
        // Decrypting everything would hold a thread of the runtime.
        blocking(move || {
            let mut index = Index::default();
            let mut changes = Changes::default();
            macro_rules! all {
                ($type:ty, $variant:ident) => {
                    runtime.block_on(store.visit::<$type>(|r| {
                        let id = r.id.clone();
                        index.apply(Fetched::$variant(id, Some(r)), &mut changes);
                    }))?
                };
            }
            all!(ApiCollection, Collection);
            all!(ApiFolder, Folder);
            all!(ApiRequest, Request);
            all!(ApiExample, Example);
            all!(ApiEnvironment, Environment);
            all!(ApiLocal, Local);
            Ok(index)
        })
        .await
    }

    /// Collections deleted on another device leave their local values here.
    async fn sweep(self: &Arc<Self>) {
        let _guard = self.write.lock().await;
        let gone = self.read().index.as_ref().map(Index::abandoned);
        let mut write = ApiWrite::default();
        for local in gone.into_iter().flatten() {
            write.delete.push((EntityKind::ApiLocal, local.id.clone()));
            write.purge.push(local.id.clone());
            let local = ApiRecord::Local(local.as_ref().clone());
            write.forget.extend(secrets::used(&local));
        }
        if !write.delete.is_empty()
            && let Err(e) = self.save(write).await
        {
            tracing::warn!(code = ?e.code, "old local values were not deleted");
        }
    }

    async fn get<T: Entity>(&self, id: &str) -> Result<Option<T>> {
        match self.store.get::<T>(id).await {
            Ok(value) => Ok(Some(value)),
            Err(e) if e.code == ErrorCode::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Brings the records from the store to the index and tells who listens.
    async fn refresh(self: &Arc<Self>, ids: Vec<RecordId>) -> Result<()> {
        let _guard = self.apply.lock().await;
        let mut records = Vec::with_capacity(ids.len());
        for (kind, id) in ids {
            records.push(match kind {
                EntityKind::ApiCollection => Fetched::Collection(id.clone(), self.get(&id).await?),
                EntityKind::ApiFolder => Fetched::Folder(id.clone(), self.get(&id).await?),
                EntityKind::ApiRequest => Fetched::Request(id.clone(), self.get(&id).await?),
                EntityKind::ApiExample => Fetched::Example(id.clone(), self.get(&id).await?),
                EntityKind::ApiEnvironment => {
                    Fetched::Environment(id.clone(), self.get(&id).await?)
                }
                EntityKind::ApiLocal => Fetched::Local(id.clone(), self.get(&id).await?),
                _ => continue,
            });
        }
        let mut changes = Changes::default();
        if let Some(index) = &mut self.write().index {
            for record in records {
                index.apply(record, &mut changes);
            }
        }
        self.emit(changes);
        Ok(())
    }
}

/// Follows the store until it goes away.
async fn follow(inner: Weak<Inner>, mut events: broadcast::Receiver<StoreEvent>) {
    let mut pending: HashSet<RecordId> = HashSet::new();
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
                    let ids = std::mem::take(&mut pending);
                    if std::mem::take(&mut lagged) || ids.len() > MANY {
                        inner.build(true);
                    } else {
                        // Apart, so that a lock is handled at once. The order does not matter: each
                        // one reads the store when its turn comes.
                        tokio::spawn(async move {
                            if let Err(e) = inner.refresh(ids.into_iter().collect()).await
                                && e.code != ErrorCode::VaultLocked
                            {
                                tracing::warn!(code = ?e.code, "could not update the collections");
                                inner.build(true);
                            }
                        });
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
                    lagged = false;
                    inner.clear();
                }
                if inner.store.is_unlocked() {
                    inner.build(false);
                }
            }
            Ok(StoreEvent::Changed { kind, id, .. }) => {
                if kind.is_api() && kind != EntityKind::ApiSpec {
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
                    inner.clear();
                }
            }
            Err(RecvError::Closed) => return,
        }
    }
}

/// A change to one collection, decided from what the index has.
pub(crate) struct Edit<'a> {
    pub id: String,
    pub shelf: Arc<Shelf>,
    /// As it was; `local` is what will be saved.
    before: ApiLocal,
    pub local: ApiLocal,
    pub linked: bool,
    pub write: ApiWrite,
    /// Secrets the replaced versions used, and those that are still in use.
    dropped: HashSet<String>,
    kept: HashSet<String>,
    /// Overwrites what changed in the files since they were read.
    pub force: bool,
    _guard: Option<MutexGuard<'a, ()>>,
}

impl Edit<'_> {
    pub fn owner(&self) -> Owner {
        // The map to them is in `ApiLocal`, which does not sync.
        if self.linked {
            Owner::Local
        } else {
            Owner::Shared
        }
    }

    /// Current version of a record, as the settling compares it.
    pub fn old(&self, record: &ApiRecord) -> Option<ApiRecord> {
        Some(match record {
            ApiRecord::Collection(_) => {
                ApiRecord::Collection(self.shelf.collection.as_ref()?.as_ref().clone())
            }
            ApiRecord::Folder(r) => {
                ApiRecord::Folder(self.shelf.folders.get(&r.id)?.as_ref().clone())
            }
            ApiRecord::Request(r) => {
                ApiRecord::Request(self.shelf.requests.get(&r.id)?.as_ref().clone())
            }
            _ => return None,
        })
    }

    /// Settles the secrets of a record and adds it to what is written.
    pub async fn save(&mut self, store: &Store, mut record: ApiRecord) -> Result<ApiRecord> {
        let old = self.old(&record);
        let mut settler = Settler::new(store);
        settler
            .record(&mut record, old.as_ref(), HashSet::new(), self.owner())
            .await?;
        self.write.secrets.append(&mut settler.secrets);
        if let Some(old) = &old {
            self.dropped.extend(secrets::used(old));
        }
        self.kept.extend(secrets::used(&record));
        self.write.save.push(record.clone());
        Ok(record)
    }

    pub fn delete(&mut self, record: &ApiRecord) {
        self.dropped.extend(secrets::used(record));
        self.write
            .delete
            .push((record.kind(), record.id().to_owned()));
    }

    pub fn drop_draft(&mut self, request: &str) {
        self.local.drafts.remove(request);
    }
}

impl Api {
    /// Starts following the store: reads everything on unlocking and drops it on locking. Must be
    /// called inside a Tokio runtime.
    pub fn start(store: Store, options: ApiOptions) -> Result<Self> {
        let events = store.subscribe();
        let inner = Arc::new(Inner {
            store,
            engine: hostdeck_http::Engine::new()?,
            scripts: hostdeck_script::ScriptHost::new(options.script_program.clone()),
            responses: Mutex::default(),
            jars: Mutex::default(),
            checker: Mutex::default(),
            reports: Mutex::default(),
            links: Mutex::default(),
            streams: Mutex::default(),
            tokens: Mutex::default(),
            renewing: tokio::sync::Mutex::default(),
            options,
            events: broadcast::channel(256).0,
            state: RwLock::default(),
            phase: watch::Sender::new(Phase::Empty),
            apply: tokio::sync::Mutex::default(),
            write: tokio::sync::Mutex::default(),
            open: RwLock::default(),
        });
        if inner.store.is_unlocked() {
            inner.build(false);
        }
        tokio::spawn(follow(Arc::downgrade(&inner), events));
        tokio::spawn(links::watch(Arc::downgrade(&inner)));
        Ok(Self(inner))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ApiChanged> {
        self.0.events.subscribe()
    }

    /// Cancelled when the vault is locked.
    pub(crate) fn until_locked(&self) -> CancellationToken {
        let open = self.0.open.read().unwrap_or_else(PoisonError::into_inner);
        open.child_token()
    }

    /// Waits for the index.
    pub(crate) async fn ready(&self) -> Result<()> {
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

    pub(crate) async fn read<T>(&self, f: impl FnOnce(&Index) -> Result<T>) -> Result<T> {
        self.ready().await?;
        f(self.0.read().index.as_ref().ok_or_else(locked)?)
    }

    pub(crate) async fn shelf(&self, collection_id: &str) -> Result<Arc<Shelf>> {
        self.read(|index| index.shelf(collection_id).cloned()).await
    }

    /// Starts changing a collection. Nobody else writes until it is dropped.
    pub(crate) async fn edit(&self, collection_id: &str) -> Result<Edit<'_>> {
        self.ready().await?;
        let guard = self.0.write.lock().await;
        self.edit_with(collection_id, Some(guard)).await
    }

    async fn edit_with<'a>(
        &'a self,
        collection_id: &str,
        guard: Option<MutexGuard<'a, ()>>,
    ) -> Result<Edit<'a>> {
        self.read(move |index| {
            let shelf = index.shelf(collection_id)?.clone();
            let local = index.local(collection_id);
            Ok(Edit {
                id: collection_id.to_owned(),
                linked: shelf.collection()?.link.is_some(),
                shelf,
                before: local.clone(),
                local,
                write: ApiWrite::default(),
                dropped: HashSet::new(),
                kept: HashSet::new(),
                force: false,
                _guard: guard,
            })
        })
        .await
    }

    /// Writes everything together, forgets the secrets nobody uses and updates the index.
    pub(crate) async fn commit(&self, mut edit: Edit<'_>) -> Result<()> {
        let files = Self::is_file(&edit);
        if files && let Err(e) = self.write_files(&mut edit).await {
            // Some of them may have been written.
            self.read_files(&edit.id).await;
            return Err(e);
        }
        let id = edit.id.clone();
        let guard = edit._guard.take();
        let result = self.commit_vault(edit).await;
        if files {
            self.read_files(&id).await;
        }
        drop(guard);
        result
    }

    async fn commit_vault(&self, edit: Edit<'_>) -> Result<()> {
        let Edit {
            id,
            before,
            local,
            mut write,
            mut dropped,
            mut kept,
            ..
        } = edit;
        let deleted = write
            .delete
            .iter()
            .any(|(kind, d)| *kind == EntityKind::ApiLocal && *d == id);
        dropped.extend(secrets::used(&ApiRecord::Local(before.clone())));
        if !deleted {
            kept.extend(secrets::used(&ApiRecord::Local(local.clone())));
            if local != before {
                write.save.push(ApiRecord::Local(local));
            }
        }
        write.forget.extend(dropped.difference(&kept).cloned());
        self.write(write).await
    }

    /// The caller holds `write`.
    pub(crate) async fn write(&self, write: ApiWrite) -> Result<()> {
        self.0.save(write).await
    }
}

impl Inner {
    async fn save(self: &Arc<Self>, write: ApiWrite) -> Result<()> {
        let inner = self;
        // Until the index has it, so that what arrives from the sync comes after.
        let guard = inner.apply.lock().await;
        if let Err(e) = inner.store.api_write(&write).await {
            drop(guard);
            let ids = write.save.iter().map(|r| (r.kind(), r.id().to_owned()));
            // What is in the index may be old.
            if let Err(e) = inner.refresh(ids.collect()).await {
                tracing::warn!(code = ?e.code, "could not update the collections");
            }
            return Err(e);
        }
        let mut changes = Changes::default();
        if let Some(index) = &mut inner.write().index {
            for record in write.save {
                index.apply(Fetched::from(record), &mut changes);
            }
            for (kind, id) in write.delete {
                if let Some(gone) = Fetched::gone(kind, id) {
                    index.apply(gone, &mut changes);
                }
            }
        }
        inner.emit(changes);
        Ok(())
    }
}
