//! Collections linked to a folder: opening, following the files and writing to them.
use super::send::lock;
use super::{Api, Edit, Inner, blocking};
use crate::folder::{self, Folder, Loaded, Writer, secret_key};
use crate::index::{ASK, Changes, Node, Shelf};
use crate::secrets::{self, Owner, Settler};
use portopus_core::api::*;
use portopus_core::model::EntityKind;
use portopus_core::{Error, ErrorCode, Result};
use portopus_store::{ApiRecord, ApiWrite};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// Unlocking waits this long for the linked folders. A slow one, on the network, comes later.
const OPENING: Duration = Duration::from_secs(2);
/// A change is read once the files are quiet for this long: a `git pull` writes many.
const QUIET: Duration = Duration::from_millis(250);
const QUIET_ROUNDS: u32 = 40;
/// Looking takes at most this part of the time.
const REST: u32 = 20;

fn is_file_kind(kind: EntityKind) -> bool {
    matches!(
        kind,
        EntityKind::ApiCollection
            | EntityKind::ApiFolder
            | EntityKind::ApiRequest
            | EntityKind::ApiExample
    )
}

fn conflict() -> Error {
    Error::new(
        ErrorCode::Conflict,
        "the files changed since they were read",
    )
}

/// What is shown of a folder that cannot be read.
fn unreadable(local: &ApiLocal, before: Option<&Shelf>, error: Option<Error>) -> Shelf {
    let path = local.link_path.clone().unwrap_or_default();
    let old = before.and_then(|s| s.collection.as_ref());
    let name = match old {
        Some(c) => c.name.clone(),
        None => Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone()),
    };
    let own = local.link.clone().unwrap_or_default().collection;
    Shelf {
        collection: Some(Arc::new(folder::own_fields(
            &own,
            local.link_group_id.clone(),
            ApiCollection {
                id: local.id.clone(),
                name,
                link: Some(ApiLink { path, error }),
                ..ApiCollection::default()
            },
        ))),
        ..Shelf::default()
    }
}

/// Where the path really leads, to compare it with the ones the user chose.
fn canonical(path: &str) -> String {
    std::fs::canonicalize(path)
        .map_or_else(|_| path.to_owned(), |p| p.to_string_lossy().into_owned())
}

/// The files the user chose on this computer, to compare others with them.
struct Chosen(HashSet<String>);

impl Chosen {
    fn new(paths: Vec<String>) -> Self {
        let real: Vec<String> = paths.iter().map(|p| canonical(p)).collect();
        Self(paths.into_iter().chain(real).collect())
    }

    /// `path` may have been written by someone else. On Windows, only looking at `\\server\share`
    /// already sends credentials, so one that is not in a drive has to be written as it was chosen.
    fn has(&self, path: &str) -> bool {
        let in_drive = path.as_bytes().get(1) == Some(&b':');
        self.0.contains(path) || ((!cfg!(windows) || in_drive) && self.0.contains(&canonical(path)))
    }
}

/// Refuses a request that names a file the user did not choose on this computer.
pub(super) async fn check_files(files: Vec<String>, allowed: Vec<String>) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    blocking(move || {
        let chosen = Chosen::new(allowed);
        match files.iter().all(|f| chosen.has(f)) {
            true => Ok(()),
            false => Err(folder::not_chosen()),
        }
    })
    .await
}

/// Requests that leave a linked folder for the vault, where the paths are not checked anymore: only
/// the files the user chose go with them.
pub(super) async fn only_chosen(
    mut requests: Vec<ApiRequest>,
    allowed: Vec<String>,
) -> Result<Vec<ApiRequest>> {
    if requests.iter().all(|r| folder::local_files(r).is_empty()) {
        return Ok(requests);
    }
    blocking(move || {
        let chosen = Chosen::new(allowed);
        for request in &mut requests {
            for field in &mut request.body.form {
                field.files.retain(|f| chosen.has(f));
            }
            let body = &mut request.body.file_path;
            *body = body.take().filter(|f| chosen.has(f));
            request.grpc.proto_paths.retain(|f| chosen.has(f));
            request.grpc.include_paths.retain(|f| chosen.has(f));
        }
        Ok(requests)
    })
    .await
}

impl Inner {
    fn known(&self, id: &str) -> Result<(ApiLocal, Option<Arc<Shelf>>)> {
        let state = self.read();
        let index = state.index.as_ref().ok_or_else(super::locked)?;
        let local = index.locals.get(id);
        let local = local.ok_or_else(|| Error::not_found("collection"))?;
        Ok((local.as_ref().clone(), index.shelves.get(id).cloned()))
    }

    fn show(&self, id: &str, shelf: Shelf) {
        let mut changes = Changes::default();
        if let Some(index) = &mut self.write().index
            && index.shelves.get(id).is_none_or(|old| !old.same(&shelf))
        {
            index.set_linked(id, Some(shelf), &mut changes);
        }
        self.emit(changes);
    }

    /// Reads the folder again. The caller holds `write`.
    pub(super) async fn rescan(self: &Arc<Self>, id: &str) -> Result<()> {
        let (local, before) = self.known(id)?;
        let Some(path) = local.link_path.clone().map(PathBuf::from) else {
            return Err(Error::not_found("folder of the collection"));
        };
        let (l, b, p) = (local.clone(), before.clone(), path.clone());
        let loaded = blocking(move || folder::load(&p, &l, b.as_deref())).await;
        let Loaded {
            mut shelf,
            folder,
            mut link,
        } = match loaded {
            Ok(loaded) => loaded,
            Err(e) => {
                let gone = Folder {
                    root: path,
                    ..Folder::default()
                };
                lock(&self.links).insert(id.to_owned(), Arc::new(gone));
                self.show(id, unreadable(&local, before.as_deref(), Some(e.clone())));
                return Err(e);
            }
        };
        // Someone wrote a secret in a file: the interface must not get it.
        let mut settler = Settler::new(&self.store);
        macro_rules! hide {
            ($record:expr, $variant:ident) => {{
                let mut record = ApiRecord::$variant($record.as_ref().clone());
                if self.hide(&mut record, &mut link, &mut settler).await? {
                    if let ApiRecord::$variant(r) = record {
                        *$record = Arc::new(r);
                    }
                }
            }};
        }
        for collection in shelf.collection.iter_mut() {
            hide!(collection, Collection);
        }
        for folder in shelf.folders.values_mut() {
            hide!(folder, Folder);
        }
        for request in shelf.requests.values_mut() {
            hide!(request, Request);
        }
        if local.link.as_ref() != Some(&link) || !settler.secrets.is_empty() {
            let write = ApiWrite {
                save: vec![ApiRecord::Local(ApiLocal {
                    link: Some(link),
                    ..local
                })],
                secrets: settler.secrets,
                ..ApiWrite::default()
            };
            self.save(write).await?;
        }
        if !self.store.is_unlocked() {
            return Err(super::locked());
        }
        lock(&self.links).insert(id.to_owned(), Arc::new(folder));
        self.show(id, shelf);
        Ok(())
    }

    /// Moves the literal secrets of a record that was read to the vault. The file is left as it is
    /// until the next time it is saved.
    async fn hide(
        &self,
        record: &mut ApiRecord,
        link: &mut ApiLinkLocal,
        settler: &mut Settler<'_>,
    ) -> Result<bool> {
        let id = record.id().to_owned();
        let mut any = false;
        for slot in secrets::slots(record) {
            let literal = slot.secret
                && !slot.value.value.is_empty()
                && !secrets::has_variable(&slot.value.value);
            if !literal {
                continue;
            }
            any = true;
            let key = secret_key(&id, &slot.place);
            let known = link.secrets.get(&key).and_then(|v| v.secret_id.clone());
            // The same one as in the last reading.
            if let Some(known) = &known
                && let Ok(old) = self.store.secret_get(known).await
                && old.expose() == slot.value.value
            {
                *slot.value = ApiValue {
                    secret_id: Some(known.clone()),
                    ..ApiValue::default()
                };
                continue;
            }
            let (none, mut taken) = (HashSet::new(), HashSet::new());
            settler
                .value(slot.value, true, known, &none, &mut taken, Owner::Local)
                .await?;
            link.secrets.insert(key, slot.value.clone());
        }
        Ok(any)
    }

    fn linked(&self) -> Vec<String> {
        let state = self.read();
        let locals = state.index.iter().flat_map(|i| i.locals.values());
        locals
            .filter(|l| l.link_path.is_some())
            .map(|l| l.id.clone())
            .collect()
    }

    /// After reading the vault: the folders appear at once, and their files in a moment.
    pub(super) async fn open_links(self: &Arc<Self>) {
        let waiting: Vec<String> = {
            let ids = self.linked();
            let links = lock(&self.links);
            let mut state = self.write();
            let Some(index) = &mut state.index else {
                return;
            };
            ids.into_iter()
                .filter(|id| {
                    let local = index.locals.get(id).cloned();
                    let read = links.contains_key(id) && index.shelves.contains_key(id);
                    if let Some(local) = local.filter(|_| !read) {
                        let shelf = unreadable(&local, None, None);
                        index.set_linked(id, Some(shelf), &mut Changes::default());
                    }
                    !read
                })
                .collect()
        };
        if waiting.is_empty() {
            return;
        }
        let inner = self.clone();
        let task = tokio::spawn(async move {
            for id in waiting {
                let _guard = inner.write.lock().await;
                if let Err(e) = inner.rescan(&id).await {
                    tracing::debug!(code = ?e.code, "linked folder not read");
                }
            }
        });
        let _ = tokio::time::timeout(OPENING, task).await;
    }

    /// Reads again the folder whose files changed.
    async fn look(self: &Arc<Self>, id: &str, folder: &Arc<Folder>) {
        let look = |root: PathBuf| blocking(move || Ok(folder::stamps(&root).ok()));
        let Ok(mut now) = look(folder.root.clone()).await else {
            return;
        };
        if now == folder.stamps {
            return;
        }
        for _ in 0..QUIET_ROUNDS {
            tokio::time::sleep(QUIET).await;
            let Ok(later) = look(folder.root.clone()).await else {
                return;
            };
            if std::mem::replace(&mut now, later) == now {
                break;
            }
        }
        let _guard = self.write.lock().await;
        // The app may have written to it meanwhile, and read it again.
        let same = lock(&self.links)
            .get(id)
            .is_some_and(|f| Arc::ptr_eq(f, folder));
        if same
            && let Err(e) = self.rescan(id).await
            && e.code != ErrorCode::VaultLocked
        {
            tracing::debug!(code = ?e.code, "linked folder not read");
        }
    }
}

/// Looks at the size and time of the files from time to time. The notices of the system do not
/// arrive from network drives or from the folders of WSL, which is where many repositories are.
pub(super) async fn watch(inner: Weak<Inner>) {
    let mut next: HashMap<String, Instant> = HashMap::new();
    loop {
        let every = match inner.upgrade() {
            Some(inner) => inner.options.link_poll,
            None => return,
        };
        tokio::time::sleep(every).await;
        let Some(inner) = inner.upgrade() else { return };
        let links: Vec<(String, Arc<Folder>)> = lock(&inner.links)
            .iter()
            .map(|(id, f)| (id.clone(), f.clone()))
            .collect();
        next.retain(|id, _| links.iter().any(|(l, _)| l == id));
        for (id, folder) in links {
            let started = Instant::now();
            if next.get(&id).is_some_and(|at| *at > started) {
                continue;
            }
            inner.look(&id, &folder).await;
            next.insert(
                id,
                Instant::now() + started.elapsed().min(folder.took * 4) * REST,
            );
        }
    }
}

/// Same content, for what is in the files.
fn unchanged(record: (EntityKind, &str), before: &Shelf, now: &Shelf) -> bool {
    let (kind, id) = record;
    match kind {
        EntityKind::ApiCollection => before.collection == now.collection,
        EntityKind::ApiFolder => before.folders.get(id) == now.folders.get(id),
        EntityKind::ApiRequest => before.requests.get(id) == now.requests.get(id),
        EntityKind::ApiExample => before.examples.get(id) == now.examples.get(id),
        _ => true,
    }
}

/// The collection as it should be after a change, to know which scripts the user wrote.
fn after(shelf: &Shelf, save: &[ApiRecord], gone: &[(EntityKind, String)]) -> Shelf {
    let mut shelf = shelf.clone();
    for (_, id) in gone {
        shelf.folders.remove(id);
        shelf.requests.remove(id);
    }
    for record in save {
        match record {
            ApiRecord::Collection(c) => shelf.collection = Some(Arc::new(c.clone())),
            ApiRecord::Folder(f) => {
                shelf.folders.insert(f.id.clone(), Arc::new(f.clone()));
            }
            ApiRecord::Request(r) => {
                shelf.requests.insert(r.id.clone(), Arc::new(r.clone()));
            }
            _ => {}
        }
    }
    shelf
}

/// Keeps here what a record has and its file does not.
fn keep(link: &mut ApiLinkLocal, record: &ApiRecord) {
    let id = record.id().to_owned();
    drop_values(link, &id);
    let mut copy = record.clone();
    for slot in secrets::slots(&mut copy) {
        let stored = slot.value.secret_id.is_some() || slot.value.credential.is_some();
        if stored && !slot.place.starts_with("cert:") {
            link.secrets
                .insert(secret_key(&id, &slot.place), slot.value.clone());
        }
    }
    match record {
        ApiRecord::Collection(c) => {
            link.collection = folder::own_fields(c, None, ApiCollection::default());
        }
        ApiRecord::Folder(f) if f.settings == ApiSettings::default() => {
            link.settings.remove(&id);
        }
        ApiRecord::Folder(f) => {
            link.settings.insert(id, f.settings.clone());
        }
        _ => {}
    }
}

fn drop_values(link: &mut ApiLinkLocal, id: &str) {
    let mark = secret_key(id, "");
    link.secrets.retain(|key, _| !key.starts_with(&mark));
}

impl Api {
    fn link(&self, id: &str) -> Result<Arc<Folder>> {
        let found = lock(&self.0.links).get(id).cloned();
        let found = found.filter(|f| f.stamps.is_some());
        found.ok_or_else(|| {
            Error::not_found("the folder of the collection cannot be read")
                .with_detail("linkMissing")
        })
    }

    pub(super) fn is_file(edit: &Edit<'_>) -> bool {
        edit.linked
            && (edit.write.save.iter().any(|r| is_file_kind(r.kind()))
                || edit.write.delete.iter().any(|(k, _)| is_file_kind(*k)))
    }

    /// Writes the files of a change. What stays in the vault is still to be written by the caller.
    pub(super) async fn write_files(&self, edit: &mut Edit<'_>) -> Result<()> {
        let id = edit.id.clone();
        let mut folder = self.link(&id)?;
        let root = folder.root.clone();
        let now = blocking(move || folder::stamps(&root)).await?;
        if Some(&now) != folder.stamps.as_ref() {
            self.0.rescan(&id).await?;
            folder = self.link(&id)?;
        }
        let (current, shelf) = self.0.known(&id)?;
        let shelf = shelf.ok_or_else(|| Error::not_found("collection"))?;
        let (save, others): (Vec<_>, Vec<_>) = std::mem::take(&mut edit.write.save)
            .into_iter()
            .partition(|r| is_file_kind(r.kind()));
        let (gone, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut edit.write.delete)
            .into_iter()
            .partition(|(k, _)| is_file_kind(*k));
        edit.write.save = others;
        edit.write.delete = rest;
        edit.write.expected = None;
        let touched = save
            .iter()
            .map(|r| (r.kind(), r.id()))
            .chain(gone.iter().map(|(k, id)| (*k, id.as_str())));
        if !edit.force
            && !touched
                .into_iter()
                .all(|record| unchanged(record, &edit.shelf, &shelf))
        {
            return Err(conflict());
        }

        // The values go to the vault first: a file only says where they are.
        let mut link = current.link.clone().unwrap_or_default();
        save.iter().for_each(|r| keep(&mut link, r));
        for (_, id) in &gone {
            drop_values(&mut link, id);
            link.settings.remove(id);
        }
        let mut first = current.clone();
        first.link = Some(ApiLinkLocal {
            // The old values stay until the files are written.
            secrets: (current.link.iter())
                .flat_map(|l| l.secrets.clone())
                .chain(link.secrets.clone())
                .collect(),
            ..link.clone()
        });
        self.write(ApiWrite {
            save: vec![ApiRecord::Local(first)],
            secrets: std::mem::take(&mut edit.write.secrets),
            ..ApiWrite::default()
        })
        .await?;

        let expected = after(&shelf, &save, &gone);
        let ids = link.ids.clone();
        let (ids, result) = blocking(move || {
            let mut writer = Writer::new(&folder.root, &shelf, &folder, ids);
            let result = writer.apply(&save, &gone);
            Ok((writer.ids, result))
        })
        .await?;
        link.ids = ids;
        let trusted = edit.shelf.access(true, Some(&edit.before)) == ApiScriptAccess::Allowed;
        if trusted && edit.local.allowed_scripts == edit.before.allowed_scripts {
            // Written here. Anything else that changed meanwhile gives another hash.
            edit.local.allowed_scripts = expected.scripts_hash();
        }
        edit.local.link_path = current.link_path.clone();
        edit.local.link = Some(link);
        edit.before = current;
        result
    }

    /// Reads the files as they were left. The caller holds `write`.
    pub(super) async fn read_files(&self, id: &str) {
        if let Err(e) = self.0.rescan(id).await {
            tracing::warn!(code = ?e.code, "the linked folder was not read after writing to it");
        }
    }

    pub(super) async fn unlink(&self, id: &str) {
        lock(&self.0.links).remove(id);
        let mut changes = Changes::default();
        if let Some(index) = &mut self.0.write().index {
            index.set_linked(id, None, &mut changes);
        }
        self.0.emit(changes);
        self.forget_cookies(id);
    }

    pub(super) async fn linked_example(&self, collection_id: &str, id: &str) -> Result<ApiExample> {
        let folder = self.link(collection_id)?;
        let found = folder.examples.get(id);
        Ok(found
            .ok_or_else(|| Error::not_found("example"))?
            .as_ref()
            .clone())
    }

    /// Moves a collection of the vault to a new or empty folder.
    pub async fn link_create(&self, collection_id: &str, path: &Path) -> Result<ApiCollection> {
        let mut edit = self.edit(collection_id).await?;
        if edit.linked {
            return Err(Error::invalid("the collection is already in a folder"));
        }
        self.free_path(path, None).await?;
        let shelf = edit.shelf.clone();
        let examples = self.all_examples(collection_id, &shelf).await?;
        let mut records = vec![ApiRecord::Collection(shelf.collection()?.as_ref().clone())];
        for (parent, nodes) in shelf.children() {
            let parent = parent.map(str::to_owned);
            for (node, i) in nodes.into_iter().zip(1u32..) {
                let sort = f64::from(i) * folder::STEP;
                records.push(match node {
                    Node::Folder(f) => ApiRecord::Folder(ApiFolder {
                        parent_id: parent.clone(),
                        sort,
                        ..f.clone()
                    }),
                    Node::Request(r) => ApiRecord::Request(ApiRequest {
                        folder_id: parent.clone(),
                        sort,
                        ..r.clone()
                    }),
                });
            }
        }
        records.extend(examples.into_iter().map(ApiRecord::Example));
        records.iter().for_each(|r| edit.delete(r));

        let mut settler = Settler::new(&self.0.store);
        let mut link = ApiLinkLocal::default();
        for record in &mut records {
            settler
                .record(record, None, HashSet::new(), Owner::Local)
                .await?;
            keep(&mut link, record);
        }
        for request in shelf.requests.values() {
            // They were chosen here, when the collection was in the vault.
            link.files.extend(folder::local_files(request));
        }
        link.files.sort();
        link.files.dedup();
        let root = path.to_path_buf();
        let access = shelf.access(false, Some(&edit.before));
        let (ids, files) = blocking(move || {
            if !crate::disk::is_free(&root)? {
                return Err(not_empty());
            }
            let root = std::path::absolute(&root)?;
            std::fs::create_dir_all(&root)?;
            let (none, folder) = (Shelf::default(), Folder::default());
            let mut writer = Writer::new(&root, &none, &folder, Default::default());
            if let Err(e) = writer.apply(&records, &[]) {
                writer.undo();
                return Err(e);
            }
            Ok((writer.ids, writer.created))
        })
        .await?;
        link.ids = ids;
        edit.local.link_path = Some(path_text(path));
        edit.local.link_group_id = shelf.collection()?.group_id.clone();
        edit.local.link = Some(link);
        edit.local.allowed_scripts = match access {
            ApiScriptAccess::Allowed => shelf.scripts_hash(),
            ApiScriptAccess::Ask => None,
            ApiScriptAccess::Refused => Some(String::new()),
        };
        edit.write.secrets.append(&mut settler.secrets);
        let id = edit.id.clone();
        let _guard = edit._guard.take();
        if let Err(e) = self.commit(edit).await {
            // The collection is still in the vault.
            let undone = blocking(move || {
                files.iter().rev().for_each(|f| {
                    let _ = std::fs::remove_file(f);
                });
                Ok(())
            });
            let _ = undone.await;
            return Err(e);
        }
        self.0.rescan(&id).await?;
        self.collection(&id).await
    }

    /// Checks that a folder is not used by another collection.
    async fn free_path(&self, path: &Path, own: Option<&str>) -> Result<Option<String>> {
        if !path.is_absolute() {
            return Err(Error::invalid("the folder needs its whole path"));
        }
        let used: Vec<(String, String)> = self
            .read(|index| {
                let locals = index.locals.values().filter(|l| Some(l.id.as_str()) != own);
                let used = locals.filter_map(|l| Some((l.id.clone(), l.link_path.clone()?)));
                Ok(used.collect())
            })
            .await?;
        let path = path_text(path);
        blocking(move || {
            let path = PathBuf::from(canonical(&path));
            for (id, other) in used {
                let other = PathBuf::from(canonical(&other));
                if other == path {
                    return Ok(Some(id));
                }
                if path.starts_with(&other) || other.starts_with(&path) {
                    return Err(Error::new(
                        ErrorCode::AlreadyExists,
                        "the folder is inside the one of another collection, or has it inside",
                    )
                    .with_detail("linkOverlaps"));
                }
            }
            Ok(None)
        })
        .await
    }

    async fn must_have_collection(&self, path: &Path) -> Result<()> {
        let root = path.to_path_buf();
        blocking(move || match folder::has_collection(&root)? {
            true => Ok(()),
            false => {
                Err(Error::invalid("there is no collection in the folder")
                    .with_detail("noCollection"))
            }
        })
        .await
    }

    /// Opens a folder that already has a collection. Its scripts wait for permission.
    pub async fn link_open(&self, path: &Path) -> Result<ApiCollection> {
        self.ready().await?;
        let _guard = self.0.write.lock().await;
        if let Some(id) = self.free_path(path, None).await? {
            return self.collection(&id).await;
        }
        self.must_have_collection(path).await?;
        let id = portopus_core::new_id();
        let local = ApiLocal {
            id: id.clone(),
            link_path: Some(path_text(path)),
            link: Some(ApiLinkLocal::default()),
            ..ApiLocal::default()
        };
        self.write(ApiWrite {
            save: vec![ApiRecord::Local(local)],
            ..ApiWrite::default()
        })
        .await?;
        self.0.rescan(&id).await?;
        self.collection(&id).await
    }

    /// The folder was moved, or is somewhere else on this computer.
    pub async fn link_locate(&self, collection_id: &str, path: &Path) -> Result<ApiCollection> {
        let mut edit = self.edit(collection_id).await?;
        if !edit.linked {
            return Err(Error::invalid("the collection is not in a folder"));
        }
        if self.free_path(path, Some(collection_id)).await?.is_some() {
            return Err(Error::new(
                ErrorCode::AlreadyExists,
                "the folder is already open",
            ));
        }
        self.must_have_collection(path).await?;
        edit.local.link_path = Some(path_text(path));
        let _guard = edit._guard.take();
        self.commit(edit).await?;
        self.0.rescan(collection_id).await?;
        self.collection(collection_id).await
    }

    /// Brings the collection to the vault. The files stay.
    pub async fn link_detach(&self, collection_id: &str) -> Result<ApiCollection> {
        let mut edit = self.edit(collection_id).await?;
        if !edit.linked {
            return Err(Error::invalid("the collection is not in a folder"));
        }
        self.link(collection_id)?;
        self.0.rescan(collection_id).await?;
        let folder = self.link(collection_id)?;
        let (current, shelf) = self.0.known(collection_id)?;
        let shelf = shelf.ok_or_else(|| Error::not_found("collection"))?;
        let draft_ids = edit.local.drafts.clone();
        edit.before = current.clone();
        edit.local = ApiLocal {
            drafts: draft_ids,
            ..current
        };
        // Files copied from another computer may have ids that the vault already has.
        let mut ids: HashMap<String, String> = HashMap::new();
        self.read(|index| {
            let all = (shelf.folders.keys())
                .chain(shelf.requests.keys())
                .chain(shelf.examples.keys());
            for id in all.filter(|id| index.is_known(id)) {
                ids.insert(id.clone(), portopus_core::new_id());
            }
            Ok(())
        })
        .await?;
        let new = |id: &String| ids.get(id).unwrap_or(id).clone();
        let access = shelf.access(true, Some(&edit.before));
        let mut records = vec![ApiRecord::Collection(ApiCollection {
            link: None,
            ..shelf.collection()?.as_ref().clone()
        })];
        records.extend(shelf.folders.values().map(|f| {
            ApiRecord::Folder(ApiFolder {
                id: new(&f.id),
                parent_id: f.parent_id.as_ref().map(new),
                ..f.as_ref().clone()
            })
        }));
        let files = (edit.before.link.as_ref()).map_or_else(Vec::new, |l| l.files.clone());
        let requests = shelf.requests.values().map(|r| r.as_ref().clone());
        for request in only_chosen(requests.collect(), files.clone()).await? {
            records.push(ApiRecord::Request(ApiRequest {
                id: new(&request.id),
                folder_id: request.folder_id.as_ref().map(new),
                ..request
            }));
        }
        records.extend(folder.examples.values().map(|e| {
            ApiRecord::Example(ApiExample {
                id: new(&e.id),
                request_id: new(&e.request_id),
                ..e.as_ref().clone()
            })
        }));
        let mut settler = Settler::new(&self.0.store);
        for record in &mut records {
            settler
                .record(record, None, HashSet::new(), Owner::Shared)
                .await?;
        }
        edit.write.secrets.append(&mut settler.secrets);
        edit.write.save = records;
        edit.linked = false;
        edit.local.link_path = None;
        edit.local.link_group_id = None;
        edit.local.link = None;
        let (draft_ids, drafts): (Vec<_>, Vec<_>) =
            std::mem::take(&mut edit.local.drafts).into_iter().unzip();
        let drafts = only_chosen(drafts, files).await?;
        edit.local.drafts = (draft_ids.iter().map(new).zip(drafts))
            .map(|(id, draft)| {
                let draft = ApiRequest {
                    id: id.clone(),
                    folder_id: draft.folder_id.as_ref().map(new),
                    ..draft
                };
                (id, draft)
            })
            .collect();
        edit.local.allowed_scripts = match access {
            ApiScriptAccess::Allowed => None,
            ApiScriptAccess::Ask => Some(ASK.into()),
            ApiScriptAccess::Refused => Some(String::new()),
        };
        let _guard = edit._guard.take();
        // The index refuses records of a linked collection, so it goes away first.
        lock(&self.0.links).remove(collection_id);
        if let Some(index) = &mut self.0.write().index {
            index.set_linked(collection_id, None, &mut Changes::default());
        }
        if let Err(e) = self.commit(edit).await {
            if let Err(e) = self.0.rescan(collection_id).await {
                tracing::warn!(code = ?e.code, "linked folder not read");
            }
            return Err(e);
        }
        self.collection(collection_id).await
    }

    /// The user chose these files in a dialog of the system. Nothing else lets a linked collection
    /// send a file, because the paths in it may have come from someone else.
    pub async fn files_allow(&self, collection_id: &str, paths: Vec<String>) -> Result<()> {
        let mut edit = self.edit(collection_id).await?;
        if !edit.linked {
            return Ok(());
        }
        let paths = blocking(move || {
            let real: Vec<String> = paths.iter().map(|p| canonical(p)).collect();
            Ok([paths, real].concat())
        });
        let paths = paths.await?;
        let link = edit.local.link.get_or_insert_default();
        link.files.extend(paths);
        link.files.sort();
        link.files.dedup();
        self.commit(edit).await
    }
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn not_empty() -> Error {
    Error::new(ErrorCode::AlreadyExists, "the folder is not empty").with_detail("folderNotEmpty")
}
