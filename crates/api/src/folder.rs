//! A collection whose only source is a folder of files: reading it, and writing only the files that
//! change. Nothing here touches the vault.
use crate::disk;
use crate::index::{ExampleRef, Shelf};
use crate::secrets;
use hostdeck_core::api::*;
use hostdeck_core::model::EntityKind;
use hostdeck_core::{Error, ErrorCode, Result};
use hostdeck_formats::postman::v3::{self, Existing, Names};
use hostdeck_store::ApiRecord;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

const MAX_FILES: usize = 50_000;
const MAX_DEPTH: usize = 40;
/// Aliases of ids and local files remembered.
const MAX_KEPT: usize = 50_000;
/// Between the `order` of two files, so that another one fits without touching them.
pub const STEP: f64 = 1000.0;

/// Size and time of each file, to notice changes without reading.
pub type Stamps = BTreeMap<String, (u64, u128)>;

/// Collection as its files were at the last reading.
#[derive(Default)]
pub struct Folder {
    pub root: PathBuf,
    /// `None` when the folder could not be read.
    pub stamps: Option<Stamps>,
    /// Of a scan, to choose how often to look.
    pub took: Duration,
    /// Id of each record to its file, or to its folder.
    pub paths: HashMap<String, String>,
    pub examples: HashMap<String, Arc<ApiExample>>,
}

fn is_ours(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".yaml") || name.ends_with(".yml")
}

/// Only names, sizes and times. Links are not followed.
pub fn stamps(root: &Path) -> Result<Stamps> {
    let mut out = Stamps::new();
    let mut pending = vec![(root.to_path_buf(), String::new(), 0)];
    let mut seen = 0;
    while let Some((folder, relative, depth)) = pending.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            // Deleted meanwhile, or without permission: the reading tells about it.
            Err(_) if depth > 0 => continue,
            Err(e) => return Err(e.into()),
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > MAX_FILES {
                return Err(Error::invalid("the folder has too many files").with_detail("tooLarge"));
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Ok(meta) = entry.metadata() else { continue };
            if disk::is_link(&meta) {
                continue;
            }
            let path = match relative.as_str() {
                "" => name.clone(),
                at => format!("{at}/{name}"),
            };
            if meta.is_dir() {
                // `.git` and the like. The format has one hidden folder of its own.
                if depth < MAX_DEPTH && (name == ".resources" || !name.starts_with('.')) {
                    pending.push((entry.path(), path, depth + 1));
                }
            } else if is_ours(&name) {
                let time = meta.modified().ok();
                let time = time.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
                out.insert(path, (meta.len(), time.map_or(0, |t| t.as_nanos())));
            }
        }
    }
    Ok(out)
}

/// Id of a file that does not have one, the same at each reading.
fn id_of(collection: &str, path: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(collection);
    hash.update([0]);
    hash.update(path);
    let hex = crate::hex(&hash.finalize());
    format!(
        "{}-{}-8{}-8{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..32]
    )
}

/// The reader makes a version 5 id, from the full path, when the file has none.
fn is_made(id: &str) -> bool {
    id.len() == 36 && id.as_bytes().get(14) == Some(&b'5')
}

/// Name of a value of a record in [`ApiLinkLocal::secrets`].
pub fn secret_key(id: &str, place: &str) -> String {
    format!("{id}#{place}")
}

/// Fields that only this computer has.
pub fn own_fields(
    from: &ApiCollection,
    group_id: Option<String>,
    to: ApiCollection,
) -> ApiCollection {
    ApiCollection {
        group_id,
        color: from.color.clone(),
        favorite: from.favorite,
        sort: from.sort,
        environment: from.environment,
        host_id: from.host_id.clone(),
        settings: from.settings.clone(),
        proxy: from.proxy.clone(),
        ca_certs: from.ca_certs.clone(),
        client_certs: from.client_certs.clone(),
        ..to
    }
}

/// A record without what changes when its file is moved, to recognise it elsewhere.
fn essence(mut record: ApiRecord) -> ApiRecord {
    for slot in secrets::slots(&mut record) {
        if slot.secret || slot.value.secret_id.is_some() || slot.value.credential.is_some() {
            *slot.value = ApiValue::default();
        }
    }
    match &mut record {
        ApiRecord::Folder(f) => {
            f.id.clear();
            f.collection_id.clear();
            f.parent_id = None;
            f.sort = 0.0;
            f.settings = ApiSettings::default();
        }
        ApiRecord::Request(r) => {
            r.id.clear();
            r.collection_id.clear();
            r.folder_id = None;
            r.sort = 0.0;
        }
        _ => {}
    }
    record
}

/// What a reading of the folder gives.
pub struct Loaded {
    pub shelf: Shelf,
    pub folder: Folder,
    /// `ids` completed with what was renamed outside.
    pub link: ApiLinkLocal,
}

/// Ids of the files whose record already had another: moved by git or by an editor. Only when there
/// is no doubt about which one it was.
fn moved(before: &Shelf, now: &HashMap<String, ApiRecord>) -> HashMap<String, String> {
    let known = |id: &str| before.folders.contains_key(id) || before.requests.contains_key(id);
    let gone = |id: &str| !now.contains_key(id);
    let mut old: Vec<(ApiRecord, String)> = Vec::new();
    for f in before.folders.values().filter(|f| gone(&f.id)) {
        let record = ApiRecord::Folder(f.as_ref().clone());
        old.push((essence(record), f.id.clone()));
    }
    for r in before.requests.values().filter(|r| gone(&r.id)) {
        let record = ApiRecord::Request(r.as_ref().clone());
        old.push((essence(record), r.id.clone()));
    }
    let mut out = HashMap::new();
    if old.is_empty() || old.len() > 2000 {
        return out;
    }
    let new: Vec<(ApiRecord, &String)> = now
        .iter()
        .filter(|(id, _)| !known(id))
        .map(|(id, r)| (essence(r.clone()), id))
        .collect();
    for (record, id) in &old {
        let mut same = new.iter().filter(|(r, _)| r == record);
        if let (Some((_, to)), None) = (same.next(), same.next())
            && old.iter().filter(|(r, _)| r == record).count() == 1
        {
            out.insert((*to).clone(), id.clone());
        }
    }
    out
}

/// Reads everything. `before` is what was known of it.
pub fn load(root: &Path, local: &ApiLocal, before: Option<&Shelf>) -> Result<Loaded> {
    let started = Instant::now();
    // First, so that a change made during the reading is seen in the next look.
    let stamps = stamps(root)?;
    let scan = v3::scan(root)?;
    let mut link = local.link.clone().unwrap_or_default();
    let mut doc = scan.document;
    // Id given by the reader to the one that stays.
    let mut ids: HashMap<String, String> = HashMap::new();
    let mut used: HashSet<String> = HashSet::new();
    for (given, path) in &scan.paths {
        if let Some(id) = link.ids.get(path)
            && used.insert(id.clone())
        {
            ids.insert(given.clone(), id.clone());
        }
    }
    let mut rest: Vec<(&String, &String)> = scan.paths.iter().collect();
    rest.sort_by_key(|(_, path)| *path);
    for (given, path) in rest {
        if path.is_empty() {
            ids.insert(given.clone(), local.id.clone());
        } else if !ids.contains_key(given) {
            let mut id = match is_made(given) {
                true => id_of(&local.id, path),
                false => given.clone(),
            };
            if !used.insert(id.clone()) {
                // A new file where one that was moved used to be.
                id = hostdeck_core::new_id();
                used.insert(id.clone());
                link.ids.insert(path.clone(), id.clone());
            }
            ids.insert(given.clone(), id);
        }
    }
    let rename = |doc: &mut hostdeck_formats::Document, ids: &HashMap<String, String>| {
        let change = |id: &mut String| {
            if let Some(new) = ids.get(id) {
                id.clone_from(new);
            }
        };
        for f in &mut doc.folders {
            change(&mut f.id);
            f.parent_id.iter_mut().for_each(change);
            f.collection_id.clone_from(&local.id);
        }
        for r in &mut doc.requests {
            change(&mut r.id);
            r.folder_id.iter_mut().for_each(change);
            r.collection_id.clone_from(&local.id);
        }
        for e in &mut doc.examples {
            change(&mut e.id);
            change(&mut e.request_id);
            e.collection_id.clone_from(&local.id);
        }
    };
    rename(&mut doc, &ids);
    let mut paths: HashMap<String, String> = scan
        .paths
        .into_iter()
        .map(|(given, path)| (ids.get(&given).cloned().unwrap_or(given), path))
        .collect();
    if let Some(before) = before {
        let mut now: HashMap<String, ApiRecord> = HashMap::new();
        for f in &doc.folders {
            now.insert(f.id.clone(), ApiRecord::Folder(f.clone()));
        }
        for r in &doc.requests {
            now.insert(r.id.clone(), ApiRecord::Request(r.clone()));
        }
        let moved = moved(before, &now);
        if !moved.is_empty() {
            rename(&mut doc, &moved);
            for (new, old) in &moved {
                if let Some(path) = paths.remove(new) {
                    link.ids.insert(path.clone(), old.clone());
                    paths.insert(old.clone(), path);
                }
            }
        }
    }
    if link.ids.len() > MAX_KEPT {
        link.ids.retain(|path, _| paths.values().any(|p| p == path));
    }

    let name = doc.collection.as_ref().map(|c| c.name.clone());
    let collection = own_fields(
        &link.collection,
        local.link_group_id.clone(),
        ApiCollection {
            id: local.id.clone(),
            link: Some(ApiLink {
                path: root.to_string_lossy().into_owned(),
                error: None,
            }),
            name: name.filter(|n| !n.trim().is_empty()).unwrap_or_default(),
            ..doc.collection.take().unwrap_or_default()
        },
    );
    let mut shelf = Shelf {
        problems: scan.problems,
        ..Shelf::default()
    };
    let fill = |mut record: ApiRecord| {
        let id = record.id().to_owned();
        for slot in secrets::slots(&mut record) {
            // Those of a certificate are not in the files.
            if slot.value.value.is_empty() && !slot.place.starts_with("cert:") {
                let known = link.secrets.get(&secret_key(&id, &slot.place));
                if let Some(known) = known {
                    slot.value.clone_from(known);
                }
            }
        }
        record
    };
    if let ApiRecord::Collection(c) = fill(ApiRecord::Collection(collection)) {
        shelf.collection = Some(Arc::new(c));
    }
    for mut folder in doc.folders {
        folder.settings = link.settings.get(&folder.id).cloned().unwrap_or_default();
        if let ApiRecord::Folder(f) = fill(ApiRecord::Folder(folder)) {
            shelf.folders.insert(f.id.clone(), Arc::new(f));
        }
    }
    for request in doc.requests {
        if let ApiRecord::Request(r) = fill(ApiRecord::Request(request)) {
            shelf.requests.insert(r.id.clone(), Arc::new(r));
        }
    }
    let mut examples = HashMap::new();
    for example in doc.examples {
        shelf.examples.insert(
            example.id.clone(),
            ExampleRef {
                request_id: example.request_id.clone(),
                name: example.name.clone(),
                sort: example.sort,
            },
        );
        examples.insert(example.id.clone(), Arc::new(example));
    }
    Ok(Loaded {
        shelf,
        folder: Folder {
            root: root.to_path_buf(),
            stamps: Some(stamps),
            took: started.elapsed(),
            paths,
            examples,
        },
        link,
    })
}

/// Whether there is a collection of this format in `root` itself.
pub fn has_collection(root: &Path) -> Result<bool> {
    let scan = v3::scan(root)?;
    let definition = v3::definition_path("");
    Ok(!scan.document.requests.is_empty()
        || existing(root, &definition).is_some_and(|p| root.join(p).is_file()))
}

/// The file, or the one with the other extension.
fn existing(root: &Path, path: &str) -> Option<String> {
    if root.join(path).is_file() {
        return Some(path.to_owned());
    }
    let other = format!("{}.yml", path.strip_suffix(".yaml")?);
    root.join(&other).is_file().then_some(other)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Folder,
    Request,
    Example,
}

/// Writes changes to the files of a collection.
pub struct Writer<'a> {
    root: &'a Path,
    shelf: &'a Shelf,
    /// As they are now, during the changes.
    pub paths: HashMap<String, String>,
    /// Path to the id of its record, as in [`ApiLinkLocal::ids`].
    pub ids: BTreeMap<String, String>,
    names: HashMap<(String, Kind), Names>,
    /// Files created, to undo.
    pub created: Vec<PathBuf>,
}

impl<'a> Writer<'a> {
    pub fn new(
        root: &'a Path,
        shelf: &'a Shelf,
        folder: &'a Folder,
        ids: BTreeMap<String, String>,
    ) -> Self {
        Self {
            root,
            shelf,
            paths: folder.paths.clone(),
            ids,
            names: HashMap::new(),
            created: Vec::new(),
        }
    }

    fn at(&self, path: &str) -> Result<PathBuf> {
        let full = disk::join(self.root, path)?;
        disk::check_links(self.root, &full)?;
        Ok(full)
    }

    fn read(&self, path: &str) -> Result<Option<String>> {
        let full = self.at(path)?;
        match std::fs::metadata(&full) {
            Ok(meta) if meta.len() > hostdeck_formats::MAX_FILE => {
                return Err(Error::invalid("the file is too large").with_detail("tooLarge"));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        let text = String::from_utf8(std::fs::read(&full)?);
        Ok(Some(text.map_err(|_| {
            Error::invalid("the file is not UTF-8 text")
        })?))
    }

    fn write(&mut self, path: &str, text: &str) -> Result<()> {
        let full = self.at(path)?;
        let new = !full.exists();
        // What did not change keeps its time, for git and for the editors.
        if !new && std::fs::read(&full).is_ok_and(|old| old == text.as_bytes()) {
            return Ok(());
        }
        disk::write(&full, text.as_bytes())?;
        if new {
            self.created.push(full);
        }
        Ok(())
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        let (from, to) = (self.at(from)?, self.at(to)?);
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::rename(from, to)?;
        Ok(())
    }

    /// Names in use in a folder, by what is on the disk. `own` is the item that is changing name.
    fn names(&mut self, folder: &str, kind: Kind, own: Option<&str>) -> Result<&mut Names> {
        let key = (folder.to_owned(), kind);
        if own.is_some() || !self.names.contains_key(&key) {
            let mut names = Names::default();
            let place = match folder {
                "" => self.root.to_path_buf(),
                at => self.at(at)?,
            };
            let entries = std::fs::read_dir(place).into_iter().flatten().flatten();
            for entry in entries {
                let name = entry.file_name().to_string_lossy().into_owned();
                if own == Some(name.as_str()) {
                    continue;
                }
                names.taken(match kind {
                    Kind::Folder => &name,
                    Kind::Request | Kind::Example => v3::stem(&name),
                });
            }
            self.names.insert(key.clone(), names);
        }
        Ok(self.names.entry(key).or_default())
    }

    /// Path of an item with this name in this folder. An item keeps the file it has while its name
    /// and place are the same.
    fn place(
        &mut self,
        kind: Kind,
        id: &str,
        folder: &str,
        name: &str,
        renamed: bool,
        request: &str,
    ) -> Result<String> {
        let now = self.paths.get(id).cloned();
        let dir = match kind {
            Kind::Example => format!("{}/examples", v3::resources_path(request)),
            _ => folder.to_owned(),
        };
        let own = match &now {
            Some(now) if parent(now) == dir && !renamed => return Ok(now.clone()),
            Some(now) if parent(now) == dir => now.rsplit('/').next(),
            _ => None,
        };
        let names = self.names(&dir, kind, own)?;
        Ok(match kind {
            Kind::Folder => v3::folder_path(folder, name, names),
            Kind::Request => v3::request_path(folder, name, names),
            Kind::Example => v3::example_path(request, name, names),
        })
    }

    /// Everything that was under a path is now under another.
    fn carry(&mut self, from: &str, to: &str) {
        let inside = |path: &str| -> Option<String> {
            let rest = path.strip_prefix(from)?;
            (rest.is_empty() || rest.starts_with('/')).then(|| format!("{to}{rest}"))
        };
        for path in self.paths.values_mut() {
            if let Some(new) = inside(path) {
                *path = new;
            }
        }
        self.ids = std::mem::take(&mut self.ids)
            .into_iter()
            .map(|(path, id)| (inside(&path).unwrap_or(path), id))
            .collect();
        self.names.clear();
    }

    /// The id stays the same although the path is another.
    fn keep_id(&mut self, id: &str, path: &str) {
        self.paths.insert(id.to_owned(), path.to_owned());
        self.ids.insert(path.to_owned(), id.to_owned());
    }

    pub fn collection(&mut self, record: &ApiCollection) -> Result<()> {
        let path = v3::definition_path("");
        let path = existing(self.root, &path).unwrap_or(path);
        let old = self.read(&path)?;
        let name = self.root.file_name().unwrap_or_default().to_string_lossy();
        let text = v3::write_collection(record, &name, old.as_deref())?;
        self.write(&path, &text)
    }

    fn folder(&mut self, record: &ApiFolder) -> Result<()> {
        let inside = match &record.parent_id {
            Some(id) => self.paths.get(id).cloned().unwrap_or_default(),
            None => String::new(),
        };
        let now = self.paths.get(&record.id).cloned();
        let old = self.shelf.folders.get(&record.id);
        let renamed = old.is_none_or(|f| f.name != record.name);
        let path = self.place(Kind::Folder, &record.id, &inside, &record.name, renamed, "")?;
        let mut before = None;
        if let Some(now) = &now {
            before = existing(self.root, &v3::definition_path(now));
            if *now != path {
                self.rename(now, &path)?;
                self.carry(now, &path);
            }
        }
        if now.as_ref() != Some(&path) {
            self.keep_id(&record.id, &path);
        }
        let file = match &before {
            // Moved together with the folder.
            Some(old) => old.replacen(now.as_deref().unwrap_or_default(), &path, 1),
            None => v3::definition_path(&path),
        };
        let text = self.read(&file)?;
        let existing = before.as_deref().zip(text.as_deref());
        let existing = existing.map(|(path, text)| Existing { path, text });
        let text = v3::write_folder(record, &path, existing)?;
        self.write(&file, &text)
    }

    fn request(&mut self, record: &ApiRequest, examples: bool) -> Result<()> {
        let inside = match &record.folder_id {
            Some(id) => self.paths.get(id).cloned().unwrap_or_default(),
            None => String::new(),
        };
        let now = self.paths.get(&record.id).cloned();
        let old = self.shelf.requests.get(&record.id);
        let renamed = old.is_none_or(|r| r.name != record.name);
        let path = self.place(
            Kind::Request,
            &record.id,
            &inside,
            &record.name,
            renamed,
            "",
        )?;
        let text = match &now {
            Some(now) => self.read(now)?,
            None => None,
        };
        let existing = now.as_deref().zip(text.as_deref());
        let existing = existing.map(|(path, text)| Existing { path, text });
        let text = v3::write_request(record, &path, existing, examples)?;
        if let Some(now) = now.as_ref().filter(|n| **n != path) {
            self.rename(now, &path)?;
            let (from, to) = (v3::resources_path(now), v3::resources_path(&path));
            if self.at(&from)?.is_dir() {
                self.rename(&from, &to)?;
                self.tidy(parent(&from));
            }
            self.carry(&from, &to);
            self.ids.remove(now);
        }
        if now.as_ref() != Some(&path) {
            self.keep_id(&record.id, &path);
        }
        self.write(&path, &text)
    }

    fn example(&mut self, record: &ApiExample, request: &ApiRequest) -> Result<()> {
        let Some(of) = self.paths.get(&record.request_id).cloned() else {
            return Err(Error::not_found("request"));
        };
        let old = self.shelf.examples.get(&record.id);
        let renamed = old.is_none_or(|e| e.name != record.name);
        let now = self.paths.get(&record.id).cloned();
        // It may be in a folder of examples that is not the usual one.
        let path = match &now {
            Some(now) if !renamed => now.clone(),
            _ => self.place(Kind::Example, &record.id, "", &record.name, renamed, &of)?,
        };
        let text = match &now {
            Some(now) => self.read(now)?,
            None => None,
        };
        let existing = now.as_deref().zip(text.as_deref());
        let existing = existing.map(|(path, text)| Existing { path, text });
        let text = v3::write_example(record, request, &path, existing)?;
        if let Some(now) = now.as_ref().filter(|n| **n != path) {
            self.rename(now, &path)?;
            self.ids.remove(now);
        }
        if now.as_ref() != Some(&path) {
            self.keep_id(&record.id, &path);
        }
        self.write(&path, &text)
    }

    /// Removes a folder that was left empty.
    fn tidy(&self, folder: &str) {
        if !folder.is_empty()
            && let Ok(path) = self.at(folder)
        {
            // Fails if there is something in it, and then it stays.
            let _ = std::fs::remove_dir(path);
        }
    }

    fn remove(&mut self, path: &str) -> Result<()> {
        match std::fs::remove_file(self.at(path)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Only the files of the format: what else there is in the folders stays.
    fn delete(&mut self, gone: &[(EntityKind, String)]) -> Result<()> {
        let mut folders = Vec::new();
        for (kind, id) in gone {
            let Some(path) = self.paths.remove(id) else {
                continue;
            };
            self.ids.remove(&path);
            match kind {
                EntityKind::ApiRequest => {
                    let resources = v3::resources_path(&path);
                    for (example, _) in self
                        .shelf
                        .examples
                        .iter()
                        .filter(|(_, e)| e.request_id == *id)
                    {
                        if let Some(path) = self.paths.remove(example) {
                            self.ids.remove(&path);
                            self.remove(&path)?;
                        }
                    }
                    self.remove(&path)?;
                    self.tidy(&format!("{resources}/examples"));
                    self.tidy(&resources);
                    self.tidy(parent(&resources));
                }
                EntityKind::ApiExample => {
                    self.remove(&path)?;
                    self.tidy(parent(&path));
                }
                EntityKind::ApiFolder => folders.push(path),
                _ => {}
            }
        }
        // The deepest first.
        folders.sort_by_key(|p| std::cmp::Reverse(p.matches('/').count()));
        for path in folders {
            if let Some(file) = existing(self.root, &v3::definition_path(&path)) {
                self.remove(&file)?;
                self.tidy(parent(&file));
            }
            self.tidy(&path);
        }
        self.names.clear();
        Ok(())
    }

    /// Everything of one command. Parents go before what is inside them.
    pub fn apply(&mut self, save: &[ApiRecord], gone: &[(EntityKind, String)]) -> Result<()> {
        self.delete(gone)?;
        let mut folders = Vec::new();
        let mut requests: HashMap<&str, ApiRequest> = HashMap::new();
        let mut order: Vec<&str> = Vec::new();
        let mut examples = Vec::new();
        for record in save {
            match record {
                ApiRecord::Collection(c) => self.collection(c)?,
                ApiRecord::Folder(f) => folders.push(f),
                ApiRecord::Request(r) => {
                    order.push(&r.id);
                    requests.insert(&r.id, r.clone());
                }
                ApiRecord::Example(e) => examples.push(e),
                ApiRecord::Environment(_) | ApiRecord::Spec(_) | ApiRecord::Local(_) => {}
            }
        }
        // A new parent may come after its children, and one may move into another.
        let mut left = folders;
        while !left.is_empty() {
            let waiting: HashSet<&str> = left.iter().map(|f| f.id.as_str()).collect();
            let ready = |f: &&ApiFolder| {
                (f.parent_id.as_deref()).is_none_or(|p| !waiting.contains(p) || p == f.id)
            };
            let (now, later): (Vec<_>, Vec<_>) = left.into_iter().partition(ready);
            if now.is_empty() {
                return Err(Error::invalid("a folder cannot be inside itself"));
            }
            for folder in now {
                self.folder(folder)?;
            }
            left = later;
        }
        // How many examples each request has in the end: its file says whether there are any.
        let deleted: HashSet<&str> = gone.iter().map(|(_, id)| id.as_str()).collect();
        let mut with: HashSet<&str> = HashSet::new();
        for (id, example) in &self.shelf.examples {
            if !deleted.contains(id.as_str()) {
                with.insert(&example.request_id);
            }
        }
        let had: HashSet<&str> = (self.shelf.examples.values())
            .map(|e| e.request_id.as_str())
            .collect();
        with.extend(examples.iter().map(|e| e.request_id.as_str()));
        for id in had.symmetric_difference(&with) {
            if !requests.contains_key(id)
                && !deleted.contains(id)
                && let Some(request) = self.shelf.requests.get(*id)
            {
                order.push(id);
                requests.insert(id, request.as_ref().clone());
            }
        }
        for id in &order {
            if let Some(request) = requests.get(id) {
                self.request(request, with.contains(id))?;
            }
        }
        for example in examples {
            let id = example.request_id.as_str();
            let request = requests.get(id).cloned();
            let request = request.or_else(|| Some(self.shelf.requests.get(id)?.as_ref().clone()));
            let request = request.ok_or_else(|| Error::not_found("request"))?;
            self.example(example, &request)?;
        }
        Ok(())
    }

    /// Deletes what this writer created, after a failure.
    pub fn undo(&self) {
        for file in self.created.iter().rev() {
            let _ = std::fs::remove_file(file);
            let mut folder = file.parent();
            while let Some(at) = folder.filter(|f| *f != self.root) {
                if std::fs::remove_dir(at).is_err() {
                    break;
                }
                folder = at.parent();
            }
        }
    }
}

/// Paths of local files a request would send.
pub fn local_files(request: &ApiRequest) -> Vec<String> {
    let mut out: Vec<String> = request
        .body
        .form
        .iter()
        .filter(|f| f.file)
        .flat_map(|f| f.files.iter().cloned())
        .chain(request.body.file_path.clone())
        .chain(request.grpc.proto_paths.iter().cloned())
        .chain(request.grpc.include_paths.iter().cloned())
        .filter(|p| !p.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

pub fn not_chosen() -> Error {
    Error::new(
        ErrorCode::PermissionDenied,
        "the file was chosen on another computer: choose it again to send it",
    )
    .with_detail("fileNotChosen")
}
