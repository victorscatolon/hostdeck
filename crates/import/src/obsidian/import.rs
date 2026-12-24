//! From the folder to a notebook, new or existing.
use super::content;
use super::settings::{self, Mark, Settings};
use super::walk::{Item, Kind, Vault, read_file, walk};
use super::{Issues, Progress, blocking, check, find_notebook, join, key, place, split_extension};
use hostdeck_core::db::JobProgress;
use hostdeck_core::notes::{
    Note, NoteBookmark, NoteFile, NoteFolder, NoteFormat, NoteRecord, Notebook, ObsidianConflict,
    ObsidianImport, ObsidianIssueKind, ObsidianPreview, ObsidianReport,
};
use hostdeck_core::{Error, Result, new_id};
use hostdeck_notes::VaultPaths;
use hostdeck_store::{NOTE_FILE_LIMIT, Store, note_revision};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const BATCH_NOTES: usize = 200;
const BATCH_BYTES: u64 = 8 * 1024 * 1024;

/// Path in the notebook and what is there.
type ByPath<T> = HashMap<String, Vec<(String, T)>>;

enum Existing {
    Note { id: String, revision: String },
    File(NoteFile),
}

/// What the notebook already has, outside the trash.
#[derive(Default)]
struct Known {
    folders: ByPath<String>,
    items: ByPath<Existing>,
}

fn insert<T>(map: &mut ByPath<T>, path: String, value: T) {
    map.entry(key(&path)).or_default().push((path, value));
}

impl Known {
    async fn load(store: &Store, notebook_id: &str) -> Result<Self> {
        let mut folders: Vec<NoteFolder> = store.list().await?;
        folders.retain(|f| f.notebook_id == notebook_id);
        let mut known = Self::default();
        let mut paths = HashMap::new();
        for f in place(folders) {
            insert(&mut known.folders, f.path.clone(), f.folder.id.clone());
            paths.insert(f.folder.id, f.path);
        }
        let path = |folder: Option<&String>, name: &str| {
            join(folder.and_then(|f| paths.get(f)).map_or("", |p| p), name)
        };
        for n in store.list::<Note>().await? {
            if n.notebook_id == notebook_id && n.trashed_at.is_none() {
                let name = format!("{}.{}", n.name, n.format.extension());
                let revision = note_revision(&n.body);
                let path = path(n.folder_id.as_ref(), &name);
                insert(
                    &mut known.items,
                    path,
                    Existing::Note { id: n.id, revision },
                );
            }
        }
        for f in store.list::<NoteFile>().await? {
            if f.notebook_id == notebook_id && f.trashed_at.is_none() {
                let path = path(f.folder_id.as_ref(), &f.name);
                insert(&mut known.items, path, Existing::File(f));
            }
        }
        Ok(known)
    }
}

/// Takes from the map the one that corresponds to each path. A file system may have names that
/// differ only in case, so the exact ones choose first.
fn claim<'a, T>(
    known: &mut ByPath<T>,
    paths: impl Iterator<Item = &'a str> + Clone,
) -> Vec<Option<T>> {
    let mut out: Vec<Option<T>> = paths
        .clone()
        .map(|path| {
            let same = known.get_mut(&key(path))?;
            let at = same.iter().position(|(p, _)| p == path)?;
            Some(same.remove(at).1)
        })
        .collect();
    for (slot, path) in out.iter_mut().zip(paths) {
        if slot.is_none() {
            let same = known.get_mut(&key(path)).filter(|s| !s.is_empty());
            *slot = same.map(|s| s.remove(0).1);
        }
    }
    out
}

fn sha256(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Text of a note, with what is reported about it.
struct Text {
    body: String,
    plugins: BTreeSet<&'static str>,
    broken: Vec<String>,
}

/// `Err` has the reason why it is not imported.
fn read_note(
    item: &Item,
    format: NoteFormat,
    paths: &VaultPaths,
) -> std::result::Result<Text, ObsidianIssueKind> {
    let data = read(item)?;
    let body = String::from_utf8(data).map_err(|_| ObsidianIssueKind::Encoding)?;
    Ok(Text {
        plugins: content::plugins(&item.name, format, &body),
        broken: paths.broken_links(&item.path, &body),
        body,
    })
}

fn read(item: &Item) -> std::result::Result<Vec<u8>, ObsidianIssueKind> {
    read_file(&item.disk, NOTE_FILE_LIMIT)
        .map_err(|_| ObsidianIssueKind::Unreadable)?
        .ok_or(ObsidianIssueKind::TooLarge)
}

fn remarks(issues: &mut Issues, item: &Item, text: &mut Text) {
    for plugin in std::mem::take(&mut text.plugins) {
        issues.add(ObsidianIssueKind::PluginSyntax, &item.path, plugin);
    }
    for target in std::mem::take(&mut text.broken) {
        issues.add(ObsidianIssueKind::BrokenLink, &item.path, target);
    }
}

fn vault_paths(vault: &Vault) -> VaultPaths {
    VaultPaths::new(vault.items.iter().map(|i| i.path.as_str()))
}

async fn open(path: &Path, cancel: &CancellationToken) -> Result<Vault> {
    let (path, cancel) = (path.to_owned(), cancel.clone());
    blocking(move || walk(&path, &cancel)).await
}

/// Reads the folder without changing it. With a notebook, compares with what is in it.
pub async fn preview(
    store: &Store,
    path: &Path,
    notebook_id: Option<&str>,
    cancel: &CancellationToken,
) -> Result<ObsidianPreview> {
    let mut known = match notebook_id {
        Some(id) => {
            find_notebook(store, id).await?;
            Known::load(store, id).await?
        }
        None => Known::default(),
    };
    let mut vault = open(path, cancel).await?;
    let cancel = cancel.clone();
    blocking(move || {
        let mut issues = std::mem::take(&mut vault.issues);
        settings::read(&vault.root, &mut issues);
        let paths = vault_paths(&vault);
        let claimed = claim(
            &mut known.items,
            vault.items.iter().map(|i| i.path.as_str()),
        );
        let mut out = ObsidianPreview {
            path: vault.root.display().to_string(),
            name: vault.name,
            is_vault: vault.is_vault,
            folders: vault.folders.len() as u32,
            ..ObsidianPreview::default()
        };
        for (item, existing) in vault.items.iter().zip(claimed) {
            check(&cancel)?;
            let same = match item.kind {
                Kind::Note(format) => {
                    let mut text = match read_note(item, format, &paths) {
                        Ok(text) => text,
                        Err(kind) => {
                            issues.add(kind, &item.path, "");
                            continue;
                        }
                    };
                    remarks(&mut issues, item, &mut text);
                    match format {
                        NoteFormat::Markdown => out.notes += 1,
                        NoteFormat::Canvas => out.canvases += 1,
                        NoteFormat::Base => out.bases += 1,
                    }
                    existing.map(|e| is_text(&e, &text.body))
                }
                Kind::File => {
                    out.files += 1;
                    match existing {
                        Some(Existing::File(f)) if f.size == item.size => match read(item) {
                            Ok(data) => Some(f.sha256 == sha256(&data)),
                            Err(kind) => {
                                issues.add(kind, &item.path, "");
                                continue;
                            }
                        },
                        other => other.map(|_| false),
                    }
                }
            };
            out.bytes += item.size;
            match same {
                None => out.added += 1,
                Some(true) => out.unchanged += 1,
                Some(false) => out.changed += 1,
            }
        }
        (out.issues, out.more_issues) = issues.finish();
        Ok(out)
    })
    .await
}

fn is_text(existing: &Existing, body: &str) -> bool {
    matches!(existing, Existing::Note { revision, .. } if *revision == note_revision(body))
}

fn is_file(existing: &Existing, size: u64, sha: &str) -> bool {
    matches!(existing, Existing::File(f) if f.size == size && f.sha256 == sha)
}

/// What to do with an item of the vault.
enum Action {
    /// With the name in the notebook.
    Create(String),
    Replace(Existing),
    /// It is already there, or the one there stays. With its id.
    Keep(String),
}

/// Stops at the first batch after `cancel`: what was imported stays, and importing again into the
/// same notebook completes it.
pub async fn import(
    store: &Store,
    options: &ObsidianImport,
    progress: mpsc::Sender<JobProgress>,
    cancel: &CancellationToken,
) -> Result<ObsidianReport> {
    let existing = match &options.notebook_id {
        Some(id) => Some(find_notebook(store, id).await?),
        None => None,
    };
    let mut vault = open(Path::new(&options.path), cancel).await?;
    let mut issues = std::mem::take(&mut vault.issues);
    let settings = if options.settings {
        settings::read(&vault.root, &mut issues)
    } else {
        Settings::default()
    };
    check(cancel)?;
    let (notebook_id, known) = match existing {
        Some((notebook, deleted)) => {
            if deleted {
                store.save(&notebook).await?;
            }
            let known = Known::load(store, &notebook.id).await?;
            (notebook.id, known)
        }
        None => (create(store, options, &vault).await?, Known::default()),
    };
    let total = vault
        .items
        .iter()
        .filter(|i| i.is_note() || options.attachments)
        .map(|i| i.size)
        .sum();
    let mut job = Job {
        store,
        options,
        cancel,
        report: ObsidianReport {
            notebook_id,
            ..ObsidianReport::default()
        },
        issues,
        progress: Progress::new(progress, total),
        folders: Vec::new(),
        names: vault.items.iter().map(|i| key(&i.path)).collect(),
        left: HashMap::new(),
        ids: HashMap::new(),
    };
    job.folders(&vault, known.folders).await?;
    let mut items = known.items;
    let claimed = claim(&mut items, vault.items.iter().map(|i| i.path.as_str()));
    job.left = items;
    let vault = Arc::new(vault);
    let mut notes = Vec::new();
    let mut files = Vec::new();
    for (i, (item, existing)) in vault.items.iter().zip(claimed).enumerate() {
        match item.kind {
            Kind::Note(_) => notes.push((i, existing)),
            Kind::File => files.push((i, existing)),
        }
    }
    job.notes(&vault, notes).await?;
    if options.attachments {
        for (i, existing) in files {
            check(cancel)?;
            if let Some(item) = vault.items.get(i) {
                job.file(item, existing).await?;
            }
        }
    }
    if options.settings {
        check(cancel)?;
        job.settings(&vault, &settings).await?;
    }
    let mut report = job.report;
    (report.issues, report.more_issues) = job.issues.finish();
    Ok(report)
}

async fn create(store: &Store, options: &ObsidianImport, vault: &Vault) -> Result<String> {
    let all: Vec<Notebook> = store.list().await?;
    let last = all.iter().map(|n| n.sort).fold(0.0, f64::max);
    let name = match options.name.trim() {
        "" => &vault.name,
        name => name,
    };
    let mut notebook = Notebook {
        name: name.to_owned(),
        sort: last + 1.0,
        ..Notebook::default()
    };
    if options.settings && vault.is_vault {
        // What Obsidian does while the vault says nothing.
        notebook.attachments_folder = String::new();
    }
    Ok(store.save(&notebook).await?.id)
}

struct Job<'a> {
    store: &'a Store,
    options: &'a ObsidianImport,
    cancel: &'a CancellationToken,
    report: ObsidianReport,
    issues: Issues,
    progress: Progress,
    /// Id of each folder of the vault.
    folders: Vec<String>,
    /// Lower-case paths taken by the vault or by this import.
    names: HashSet<String>,
    /// Items of the notebook that the vault does not have.
    left: ByPath<Existing>,
    /// Path in the vault -> id of the note, for the bookmarks.
    ids: HashMap<String, String>,
}

impl Job<'_> {
    fn folder(&self, folder: Option<usize>) -> Option<String> {
        folder.and_then(|f| self.folders.get(f)).cloned()
    }

    async fn folders(&mut self, vault: &Vault, mut known: ByPath<String>) -> Result<()> {
        let claimed = claim(&mut known, vault.folders.iter().map(|f| f.path.as_str()));
        let mut records = Vec::new();
        for (folder, existing) in vault.folders.iter().zip(claimed) {
            let id = existing.unwrap_or_else(|| {
                let id = new_id();
                records.push(NoteRecord::Folder(NoteFolder {
                    id: id.clone(),
                    notebook_id: self.report.notebook_id.clone(),
                    // The parents come first, so theirs is already there.
                    parent_id: self.folder(folder.parent),
                    name: folder.name.clone(),
                }));
                id
            });
            self.folders.push(id);
        }
        for batch in records.chunks(BATCH_NOTES) {
            check(self.cancel)?;
            self.store.notes_save(batch).await?;
            self.report.folders += batch.len() as u32;
        }
        Ok(())
    }

    /// `same` compares an existing item with the one of the vault.
    fn decide(
        &mut self,
        item: &Item,
        existing: Option<Existing>,
        same: impl Fn(&Existing) -> bool,
    ) -> Action {
        let id = |e: &Existing| match e {
            Existing::Note { id, .. } => id.clone(),
            Existing::File(f) => f.id.clone(),
        };
        // An attachment may have been called `x.md` in Hostdeck; it does not give way to a note.
        let existing = existing.filter(|e| matches!(e, Existing::Note { .. }) == item.is_note());
        let Some(existing) = existing else {
            return Action::Create(item.name.clone());
        };
        if same(&existing) {
            return Action::Keep(id(&existing));
        }
        match self.options.conflict {
            ObsidianConflict::Skip => Action::Keep(id(&existing)),
            ObsidianConflict::Replace => Action::Replace(existing),
            ObsidianConflict::KeepBoth => {
                let (stem, ext) = split_extension(&item.path);
                let mut number = 1;
                loop {
                    let path = key(&format!("{stem} {number}{ext}"));
                    let there = self.left.get(&path).filter(|l| !l.is_empty());
                    // From a previous import of the same thing.
                    if let Some((_, e)) = there.and_then(|l| l.iter().find(|(_, e)| same(e))) {
                        return Action::Keep(id(e));
                    }
                    if there.is_none() && self.names.insert(path) {
                        break;
                    }
                    number += 1;
                }
                Action::Create(if item.is_note() {
                    format!("{} {number}", item.name)
                } else {
                    let (stem, ext) = split_extension(&item.name);
                    format!("{stem} {number}{ext}")
                })
            }
        }
    }

    async fn notes(
        &mut self,
        vault: &Arc<Vault>,
        notes: Vec<(usize, Option<Existing>)>,
    ) -> Result<()> {
        let paths = Arc::new(vault_paths(vault));
        let mut notes = notes.into_iter().peekable();
        while notes.peek().is_some() {
            check(self.cancel)?;
            let mut batch = Vec::new();
            let mut bytes = 0;
            while let Some((i, existing)) = notes.next_if(|(i, _)| {
                let size = vault.items.get(*i).map_or(0, |i| i.size);
                batch.is_empty() || (batch.len() < BATCH_NOTES && bytes + size <= BATCH_BYTES)
            }) {
                bytes += vault.items.get(i).map_or(0, |i| i.size);
                batch.push((i, existing));
            }
            let (from, paths) = (vault.clone(), paths.clone());
            let read = blocking(move || {
                Ok(batch
                    .into_iter()
                    .filter_map(|(i, existing)| {
                        let item = from.items.get(i)?;
                        let Kind::Note(format) = item.kind else {
                            return None;
                        };
                        Some((i, format, existing, read_note(item, format, &paths)))
                    })
                    .collect::<Vec<_>>())
            })
            .await?;
            let mut records = Vec::new();
            for (i, format, existing, text) in read {
                let Some(item) = vault.items.get(i) else {
                    continue;
                };
                match text {
                    Ok(mut text) => {
                        remarks(&mut self.issues, item, &mut text);
                        let note = self.note(item, format, existing, text.body).await?;
                        records.extend(note.map(NoteRecord::Note));
                    }
                    Err(kind) => self.issues.add(kind, &item.path, ""),
                }
            }
            check(self.cancel)?;
            self.store.notes_save(&records).await?;
            self.report.notes += records.len() as u32;
            self.progress.add(bytes);
        }
        Ok(())
    }

    /// The record to write, if any.
    async fn note(
        &mut self,
        item: &Item,
        format: NoteFormat,
        existing: Option<Existing>,
        body: String,
    ) -> Result<Option<Note>> {
        let note = match self.decide(item, existing, |e| is_text(e, &body)) {
            Action::Keep(id) => {
                self.report.skipped += 1;
                self.ids.insert(item.path.clone(), id);
                return Ok(None);
            }
            Action::Replace(Existing::Note { id, .. }) => Note {
                body,
                updated_at: item.modified,
                ..self.store.get::<Note>(&id).await?
            },
            Action::Replace(Existing::File(_)) => {
                return Err(Error::internal("an attachment in the place of a note"));
            }
            Action::Create(name) => Note {
                id: new_id(),
                notebook_id: self.report.notebook_id.clone(),
                folder_id: self.folder(item.folder),
                name,
                format,
                body,
                created_at: item.created,
                updated_at: item.modified,
                trashed_at: None,
            },
        };
        self.ids.insert(item.path.clone(), note.id.clone());
        Ok(Some(note))
    }

    async fn file(&mut self, item: &Item, existing: Option<Existing>) -> Result<()> {
        let disk = item.disk.clone();
        let data = blocking(move || {
            Ok(match read_file(&disk, NOTE_FILE_LIMIT) {
                Ok(Some(data)) => {
                    let sha = sha256(&data);
                    Ok((data, sha))
                }
                Ok(None) => Err(ObsidianIssueKind::TooLarge),
                Err(_) => Err(ObsidianIssueKind::Unreadable),
            })
        })
        .await?;
        self.progress.add(item.size);
        let (data, sha) = match data {
            Ok(read) => read,
            Err(kind) => {
                self.issues.add(kind, &item.path, "");
                return Ok(());
            }
        };
        let size = data.len() as u64;
        let mut file = match self.decide(item, existing, |e| is_file(e, size, &sha)) {
            Action::Keep(_) => {
                self.report.skipped += 1;
                return Ok(());
            }
            Action::Create(name) => NoteFile {
                notebook_id: self.report.notebook_id.clone(),
                folder_id: self.folder(item.folder),
                mime: hostdeck_notes::mime(&name).into(),
                name,
                ..NoteFile::default()
            },
            Action::Replace(Existing::File(old)) => old,
            Action::Replace(Existing::Note { .. }) => {
                return Err(Error::internal("a note in the place of an attachment"));
            }
        };
        // There is a single date; a copy of the file has the original one as modification.
        file.created_at = item.created.min(item.modified);
        self.store.note_file_add(file, &data).await?;
        self.report.files += 1;
        Ok(())
    }

    async fn settings(&mut self, vault: &Vault, settings: &Settings) -> Result<()> {
        let mut notebook: Notebook = self.store.get(&self.report.notebook_id).await?;
        settings.apply(&mut notebook);
        let folders = vault.folders.iter().map(|f| f.path.clone());
        let folders = lookup(folders.zip(self.folders.iter().cloned()).collect());
        let notes = lookup(std::mem::take(&mut self.ids).into_iter().collect());
        let find = |map: &HashMap<String, String>, path: &str| {
            map.get(path).or_else(|| map.get(&key(path))).cloned()
        };
        for mark in &settings.bookmarks {
            let (path, new) = match mark {
                Mark::Search { query } => {
                    let query = query.clone();
                    ("", Some(NoteBookmark::Search { query }))
                }
                Mark::Folder { path } => (
                    path.as_str(),
                    find(&folders, path).map(|id| NoteBookmark::Folder { id }),
                ),
                Mark::File {
                    path,
                    subpath,
                    title,
                } => (
                    path.as_str(),
                    find(&notes, path).map(|id| NoteBookmark::Note {
                        id,
                        subpath: subpath.clone(),
                        title: title.clone(),
                    }),
                ),
            };
            match new {
                Some(new) if !notebook.bookmarks.contains(&new) => notebook.bookmarks.push(new),
                Some(_) => {}
                None => {
                    let file = ".obsidian/bookmarks.json";
                    self.issues.add(ObsidianIssueKind::Setting, file, path);
                }
            }
        }
        self.store.save(&notebook).await?;
        Ok(())
    }
}

/// By the exact path and, for what is not exact, without case.
fn lookup(pairs: Vec<(String, String)>) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = pairs.iter().cloned().collect();
    for (path, id) in pairs {
        map.entry(key(&path)).or_insert(id);
    }
    map
}
