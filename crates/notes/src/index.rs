//! Everything in memory: the records, what was parsed from the texts and who links to whom.
use crate::bases::Entry;
use crate::links::{Item, ItemId, Names, has_subpath, link_key};
use crate::parse::{Link, Parsed, parse, percent_decode, split_target};
use crate::text;
use portopus_core::notes::*;
use portopus_core::{Error, Result};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

pub struct NoteData {
    pub note: Note,
    pub parsed: Arc<Parsed>,
}

impl NoteData {
    pub fn new(note: Note) -> Self {
        let parsed = Arc::new(parse(note.format, &note.body));
        Self { note, parsed }
    }
    /// What the user reads and searches.
    pub fn text(&self) -> &str {
        self.parsed.text.as_deref().unwrap_or(&self.note.body)
    }
    pub fn is_trashed(&self) -> bool {
        self.note.trashed_at.is_some()
    }
}

/// Current state of a record; `None` if it does not exist any more.
pub enum Fetched {
    Notebook(String, Option<Notebook>),
    Folder(String, Option<NoteFolder>),
    Note(String, Option<Arc<NoteData>>),
    File(String, Option<NoteFile>),
}

#[derive(Default)]
pub struct Changes {
    pub trees: BTreeSet<String>,
    pub notes: BTreeSet<String>,
    pub notebooks: bool,
}

impl Changes {
    pub fn into_event(self) -> Option<NotesChanged> {
        (self.notebooks || !self.trees.is_empty() || !self.notes.is_empty()).then(|| NotesChanged {
            trees: self.trees.into_iter().collect(),
            notes: self.notes.into_iter().collect(),
            notebooks: self.notebooks,
        })
    }
}

/// Scope of the links of one notebook.
#[derive(Default)]
pub struct Book {
    pub names: Names,
    /// Last part of a link -> notes with such a link, so that backlinks do not read every note.
    refs: HashMap<String, HashSet<Arc<str>>>,
}

#[derive(Default)]
pub struct Index {
    /// Includes the ones in `recovered`.
    pub notebooks: HashMap<String, Notebook>,
    /// Notebooks that no longer exist in the store, but still have something: they were deleted on
    /// one device while another changed what is in them. The first write brings them back.
    recovered: HashSet<String>,
    pub folders: HashMap<String, NoteFolder>,
    pub notes: HashMap<Arc<str>, Arc<NoteData>>,
    pub files: HashMap<String, NoteFile>,
    books: HashMap<String, Book>,
}

fn link_keys(parsed: &Parsed) -> HashSet<String> {
    parsed
        .links
        .iter()
        .filter(|l| !l.path.is_empty())
        .map(|l| link_key(&l.path))
        .collect()
}

/// Only what `NoteMeta` shows in the tree; size and date alone do not reload it.
fn same_meta(a: &NoteData, b: &NoteData) -> bool {
    let of = |n: &NoteData| {
        (
            n.note.notebook_id.clone(),
            n.note.folder_id.clone(),
            n.note.name.clone(),
            n.note.format,
            n.note.created_at,
            n.note.trashed_at,
        )
    };
    of(a) == of(b) && a.parsed.tags == b.parsed.tags && a.parsed.aliases == b.parsed.aliases
}

impl Index {
    pub fn build(
        notebooks: Vec<Notebook>,
        folders: Vec<NoteFolder>,
        notes: Vec<Arc<NoteData>>,
        files: Vec<NoteFile>,
        deleted: Vec<Notebook>,
    ) -> Self {
        let mut index = Self {
            notebooks: notebooks.into_iter().map(|n| (n.id.clone(), n)).collect(),
            folders: folders.into_iter().map(|f| (f.id.clone(), f)).collect(),
            ..Self::default()
        };
        let books: HashSet<String> = index
            .folders
            .values()
            .map(|f| f.notebook_id.clone())
            .collect();
        for book in books {
            index.set_folders(&book);
        }
        for note in notes {
            index.set_note(&note.note.id.clone(), Some(note));
        }
        for file in files {
            index.set_file(&file.id.clone(), Some(file));
        }
        index.recover(deleted);
        index
    }

    /// Notebook ids of everything there is.
    fn used(&self) -> HashSet<&str> {
        let notes = self.notes.values().map(|n| n.note.notebook_id.as_str());
        let files = self.files.values().map(|f| f.notebook_id.as_str());
        let folders = self.folders.values().map(|f| f.notebook_id.as_str());
        notes.chain(files).chain(folders).collect()
    }

    /// Lists the notebooks that were lost while something is still in them. `deleted` has what is
    /// known about them. Returns whether the list changed.
    fn recover(&mut self, deleted: Vec<Notebook>) -> bool {
        let mut deleted: HashMap<String, Notebook> =
            deleted.into_iter().map(|n| (n.id.clone(), n)).collect();
        let lost: Vec<String> = self
            .used()
            .into_iter()
            .filter(|id| !id.is_empty() && self.live_notebook(id).is_none())
            .map(str::to_owned)
            .collect();
        let mut changed = false;
        for id in self.recovered.iter().filter(|id| !lost.contains(id)) {
            changed |= self.notebooks.remove(id).is_some();
        }
        self.recovered = lost.iter().cloned().collect();
        for id in lost {
            let known = deleted
                .remove(&id)
                .or_else(|| self.notebooks.get(&id).cloned())
                .unwrap_or_default();
            let notebook = Notebook {
                id: id.clone(),
                name: match known.name.trim() {
                    "" => "Recovered".to_owned(),
                    _ => known.name.clone(),
                },
                ..known
            };
            changed |= self.notebooks.get(&id) != Some(&notebook);
            self.notebooks.insert(id, notebook);
        }
        changed
    }

    /// As it is in the store.
    pub fn live_notebook(&self, id: &str) -> Option<&Notebook> {
        self.notebooks
            .get(id)
            .filter(|_| !self.recovered.contains(id))
    }
    /// The one to save again, if it is not in the store.
    pub fn recovered_notebook(&self, id: &str) -> Option<&Notebook> {
        self.notebooks
            .get(id)
            .filter(|_| self.recovered.contains(id))
    }

    /// What differs from `old`, after building everything again.
    pub fn changes_since(&self, old: &Self) -> Changes {
        let mut out = Changes {
            notebooks: self.notebooks != old.notebooks,
            ..Changes::default()
        };
        for (id, new) in &self.notes {
            match old.notes.get(id) {
                Some(old) => compare_notes(old, new, &mut out),
                None => {
                    out.trees.insert(new.note.notebook_id.clone());
                }
            }
        }
        for (id, note) in &old.notes {
            if !self.notes.contains_key(id) {
                out.trees.insert(note.note.notebook_id.clone());
                out.notes.insert(id.to_string());
            }
        }
        for (a, b) in [(self, old), (old, self)] {
            for (id, folder) in &a.folders {
                if b.folders.get(id) != Some(folder) {
                    out.trees.insert(folder.notebook_id.clone());
                }
            }
            for (id, file) in &a.files {
                if b.files.get(id) != Some(file) {
                    out.trees.insert(file.notebook_id.clone());
                }
            }
        }
        out
    }

    /// `deleted` is about notebooks of the records that are not in the store. The content of the
    /// attachments in `arrived` may have come, even if their records are the same.
    pub fn apply(
        &mut self,
        records: Vec<Fetched>,
        deleted: Vec<Notebook>,
        arrived: &HashSet<String>,
    ) -> Changes {
        let mut out = Changes::default();
        let mut folders = BTreeSet::new();
        for record in records {
            match record {
                Fetched::Notebook(id, new) => {
                    // `recover` takes care of the ones that are not in the store.
                    let recovered = self.recovered.contains(&id);
                    match new {
                        Some(new) => {
                            self.recovered.remove(&id);
                            out.notebooks |= self.notebooks.get(&id) != Some(&new);
                            self.notebooks.insert(id, new);
                        }
                        None if !recovered => {
                            out.notebooks |= self.notebooks.remove(&id).is_some();
                        }
                        None => {}
                    }
                }
                Fetched::Folder(id, new) => {
                    if self.folders.get(&id) != new.as_ref() {
                        let old = match new.clone() {
                            Some(new) => self.folders.insert(id, new),
                            None => self.folders.remove(&id),
                        };
                        folders.extend([old, new].into_iter().flatten().map(|f| f.notebook_id));
                    }
                }
                Fetched::File(id, new) => {
                    if let Some(file) = self.files.get(&id).filter(|_| arrived.contains(&id)) {
                        out.trees.insert(file.notebook_id.clone());
                    }
                    if self.files.get(&id) != new.as_ref() {
                        for file in [self.files.get(&id), new.as_ref()].into_iter().flatten() {
                            out.trees.insert(file.notebook_id.clone());
                        }
                        self.set_file(&id, new);
                    }
                }
                Fetched::Note(id, new) => {
                    let old = self.notes.get(id.as_str());
                    match (old, &new) {
                        (Some(old), Some(new)) if old.note == new.note => continue,
                        (Some(old), Some(new)) => compare_notes(old, new, &mut out),
                        (Some(old), None) => {
                            out.trees.insert(old.note.notebook_id.clone());
                            out.notes.insert(id.clone());
                        }
                        (None, Some(new)) => {
                            out.trees.insert(new.note.notebook_id.clone());
                        }
                        (None, None) => continue,
                    }
                    self.set_note(&id, new);
                }
            }
        }
        for book in &folders {
            self.set_folders(book);
        }
        out.trees.extend(folders);
        out.notebooks |= self.recover(deleted);
        out
    }

    fn set_folders(&mut self, notebook: &str) {
        let folders = self.folders.values().filter(|f| f.notebook_id == notebook);
        self.books
            .entry(notebook.to_owned())
            .or_default()
            .names
            .set_folders(folders);
    }

    fn set_note(&mut self, id: &str, new: Option<Arc<NoteData>>) {
        let item = ItemId::note(id);
        if let Some(old) = self.notes.remove(id)
            && let Some(book) = self.books.get_mut(&old.note.notebook_id)
        {
            book.names.set(item.clone(), None);
            for key in link_keys(&old.parsed) {
                if let Some(ids) = book.refs.get_mut(&key) {
                    ids.remove(id);
                    if ids.is_empty() {
                        book.refs.remove(&key);
                    }
                }
            }
        }
        let Some(new) = new else { return };
        let note = &new.note;
        let book = self.books.entry(note.notebook_id.clone()).or_default();
        if !new.is_trashed() {
            let place = Item::note(note.folder_id.as_deref(), &note.name, note.format);
            book.names.set(item.clone(), Some(place));
        }
        for key in link_keys(&new.parsed) {
            book.refs.entry(key).or_default().insert(item.id.clone());
        }
        self.notes.insert(item.id, new);
    }

    fn set_file(&mut self, id: &str, new: Option<NoteFile>) {
        let item = ItemId::file(id);
        if let Some(old) = self.files.remove(id)
            && let Some(book) = self.books.get_mut(&old.notebook_id)
        {
            book.names.set(item.clone(), None);
        }
        let Some(new) = new else { return };
        if new.trashed_at.is_none() {
            let place = Item::file(new.folder_id.as_deref(), &new.name);
            let book = self.books.entry(new.notebook_id.clone()).or_default();
            book.names.set(item, Some(place));
        }
        self.files.insert(id.to_owned(), new);
    }

    // Reading

    pub fn note(&self, id: &str) -> Result<&Arc<NoteData>> {
        self.notes.get(id).ok_or_else(|| Error::not_found("note"))
    }
    pub fn file(&self, id: &str) -> Result<&NoteFile> {
        self.files
            .get(id)
            .ok_or_else(|| Error::not_found("attachment"))
    }
    pub fn notebook(&self, id: &str) -> Result<&Notebook> {
        self.notebooks
            .get(id)
            .ok_or_else(|| Error::not_found("notebook"))
    }
    /// A folder of the notebook; `None` is the root.
    pub fn check_folder(&self, notebook: &str, id: Option<&str>) -> Result<()> {
        self.notebook(notebook)?;
        match id {
            Some(id)
                if self
                    .folders
                    .get(id)
                    .is_none_or(|f| f.notebook_id != notebook) =>
            {
                Err(Error::not_found("folder"))
            }
            _ => Ok(()),
        }
    }
    pub fn names(&self, notebook: &str) -> Cow<'_, Names> {
        match self.books.get(notebook) {
            Some(book) => Cow::Borrowed(&book.names),
            None => Cow::Owned(Names::default()),
        }
    }

    /// Outside the trash.
    pub fn notes_of<'a>(&'a self, notebook: &'a str) -> impl Iterator<Item = &'a Arc<NoteData>> {
        self.notes
            .values()
            .filter(move |n| n.note.notebook_id == notebook && !n.is_trashed())
    }

    pub fn meta(&self, data: &NoteData) -> NoteMeta {
        self.meta_in(&self.names(&data.note.notebook_id), data)
    }

    fn meta_in(&self, names: &Names, data: &NoteData) -> NoteMeta {
        let note = &data.note;
        let folder = names.folder(note.folder_id.as_deref());
        let path = names.folder_path(folder);
        NoteMeta {
            id: note.id.clone(),
            notebook_id: note.notebook_id.clone(),
            folder_id: folder.map(str::to_owned),
            name: note.name.clone(),
            path: if path.is_empty() {
                note.name.clone()
            } else {
                format!("{path}/{}", note.name)
            },
            format: note.format,
            created_at: note.created_at,
            updated_at: note.updated_at,
            trashed_at: note.trashed_at,
            size: note.body.len() as u64,
            tags: data.parsed.tags.clone(),
            aliases: data.parsed.aliases.clone(),
        }
    }

    /// Folders and files come with the parent where they are shown.
    pub fn tree(&self, notebook: &str) -> Result<NotesTree> {
        self.notebook(notebook)?;
        let names = self.names(notebook);
        let mut tree = NotesTree {
            folders: self
                .folders
                .values()
                .filter(|f| f.notebook_id == notebook)
                .map(|f| NoteFolder {
                    parent_id: names.parent(&f.id).map(str::to_owned),
                    ..f.clone()
                })
                .collect(),
            notes: self
                .notes
                .values()
                .filter(|n| n.note.notebook_id == notebook)
                .map(|n| self.meta_in(&names, n))
                .collect(),
            files: self
                .files
                .values()
                .filter(|f| f.notebook_id == notebook)
                .map(|f| NoteFile {
                    folder_id: names.folder(f.folder_id.as_deref()).map(str::to_owned),
                    ..f.clone()
                })
                .collect(),
        };
        tree.folders
            .sort_by_cached_key(|f| (f.name.to_lowercase(), f.id.clone()));
        tree.notes
            .sort_by_cached_key(|n| (n.path.to_lowercase(), n.id.clone()));
        tree.files
            .sort_by_cached_key(|f| (f.name.to_lowercase(), f.id.clone()));
        Ok(tree)
    }

    // Links

    /// `path` empty is the note itself.
    fn resolve_link(&self, names: &Names, from: &NoteData, path: &str) -> Option<ItemId> {
        if path.is_empty() {
            return Some(ItemId::note(&from.note.id));
        }
        names.resolve(from.note.folder_id.as_deref(), path).cloned()
    }

    fn target(
        &self,
        names: &Names,
        from: Option<&NoteData>,
        path: &str,
        subpath: Option<&str>,
    ) -> Option<NoteTarget> {
        let id = match from {
            Some(from) => self.resolve_link(names, from, path)?,
            None => names.resolve(None, path)?.clone(),
        };
        let subpath_found = match subpath {
            Some(subpath) if !id.file => {
                let note = self.notes.get(&id.id)?;
                note.note.format != NoteFormat::Markdown || has_subpath(&note.parsed, subpath)
            }
            // `#page=3` of a PDF and the like are up to who shows it.
            _ => true,
        };
        let path = match (names.get(&id), from) {
            (None, Some(from)) => self.meta_in(names, from).path,
            _ => names.path(&id),
        };
        Some(NoteTarget {
            item: id.to_ref(),
            path,
            subpath: subpath.map(str::to_owned),
            subpath_found,
        })
    }

    pub fn resolve(
        &self,
        notebook: &str,
        from: Option<&str>,
        targets: &[String],
    ) -> Result<Vec<Option<NoteTarget>>> {
        self.notebook(notebook)?;
        let names = self.names(notebook);
        // A note that was just deleted does not stop the others from resolving.
        let from = from
            .and_then(|id| self.notes.get(id))
            .filter(|n| n.note.notebook_id == notebook);
        let find = |target: &str| {
            let (path, subpath) = split_target(target);
            self.target(&names, from.map(|n| &**n), path.trim(), subpath)
        };
        Ok(targets
            .iter()
            .map(|t| {
                // Markdown links may come as written.
                find(t).or_else(|| t.contains('%').then(|| find(&percent_decode(t))).flatten())
            })
            .collect())
    }

    pub fn link_text(&self, from: Option<&str>, item: &NoteItemRef) -> Result<String> {
        let (id, notebook) = match item {
            NoteItemRef::Note { id } => (ItemId::note(id), &self.note(id)?.note.notebook_id),
            NoteItemRef::File { id } => (ItemId::file(id), &self.file(id)?.notebook_id),
            NoteItemRef::Folder { .. } => return Err(Error::invalid("a folder has no link")),
        };
        let names = self.names(notebook);
        let from = from
            .and_then(|id| self.notes.get(id))
            .filter(|n| n.note.notebook_id == *notebook)
            .and_then(|n| n.note.folder_id.as_deref());
        names
            .link_text(from, &id, 0, false)
            .or_else(|| names.link_text(from, &id, 0, true))
            .ok_or_else(|| Error::not_found("link"))
    }

    /// Notes with links to the item, and where those are.
    fn backlinks<'a>(
        &'a self,
        names: &Names,
        notebook: &str,
        target: &ItemId,
    ) -> Vec<(&'a Arc<NoteData>, Vec<Range<usize>>)> {
        let (Some(item), Some(book)) = (names.get(target), self.books.get(notebook)) else {
            return Vec::new();
        };
        book.refs
            .get(&link_key(&item.file_name))
            .into_iter()
            .flatten()
            .filter(|id| target.file || **id != target.id)
            .filter_map(|id| self.notes.get(id))
            .filter(|n| !n.is_trashed())
            .filter_map(|note| {
                let folder = note.note.folder_id.as_deref();
                let ranges: Vec<_> = note
                    .parsed
                    .links
                    .iter()
                    .filter(|l| {
                        !l.path.is_empty() && names.resolve(folder, &l.path) == Some(target)
                    })
                    .map(|l| l.range.clone())
                    .collect();
                (!ranges.is_empty()).then_some((note, ranges))
            })
            .collect()
    }

    pub fn links(&self, id: &str) -> Result<NoteLinks> {
        let note = self.note(id)?;
        let notebook = &note.note.notebook_id;
        let names = self.names(notebook);
        let mut outgoing: Vec<NoteOutgoing> = Vec::new();
        let mut positions: HashMap<(String, bool), usize> = HashMap::new();
        for link in &note.parsed.links {
            let key = (link.target(), link.embed);
            if let Some(seen) = positions.get(&key).and_then(|i| outgoing.get_mut(*i)) {
                seen.count += 1;
                continue;
            }
            outgoing.push(NoteOutgoing {
                target: key.0.clone(),
                resolved: self.target(&names, Some(note), &link.path, link.subpath.as_deref()),
                embed: link.embed,
                count: 1,
            });
            positions.insert(key, outgoing.len() - 1);
        }
        let mut backlinks = self.backlinks(&names, notebook, &ItemId::note(id));
        backlinks.sort_by_cached_key(|(n, _)| names.path(&ItemId::note(&n.note.id)));
        Ok(NoteLinks {
            outgoing,
            backlinks: backlinks
                .into_iter()
                .map(|(note, ranges)| {
                    let (matches, total) = text::lines(note.text(), ranges);
                    NoteMatches {
                        note_id: note.note.id.clone(),
                        matches,
                        total,
                    }
                })
                .collect(),
        })
    }

    pub fn anchors(&self, id: &str) -> Result<NoteAnchors> {
        let parsed = &self.note(id)?.parsed;
        Ok(NoteAnchors {
            headings: parsed
                .headings
                .iter()
                .map(|h| NoteHeading {
                    level: h.level,
                    text: h.text.clone(),
                    line: h.line,
                })
                .collect(),
            blocks: parsed
                .blocks
                .iter()
                .map(|b| NoteBlock {
                    id: b.id.clone(),
                    line: b.line,
                })
                .collect(),
        })
    }

    pub fn for_entity(&self, kind: &str, id: &str) -> Vec<NoteMeta> {
        let wanted = format!("{kind}/{id}");
        let mut out: Vec<_> = self
            .notes
            .values()
            .filter(|n| !n.is_trashed() && n.parsed.entities.contains(&wanted))
            .map(|n| self.meta(n))
            .collect();
        out.sort_by_cached_key(|n| (n.path.to_lowercase(), n.id.clone()));
        out
    }

    /// Every link of the notebook that leads somewhere, once for each pair.
    pub fn edges(&self, notebook: &str) -> HashMap<ItemId, BTreeSet<ItemId>> {
        let names = self.names(notebook);
        self.notes_of(notebook)
            .map(|note| {
                let to = note
                    .parsed
                    .links
                    .iter()
                    .filter_map(|l| self.resolve_link(&names, note, &l.path))
                    .collect();
                (ItemId::note(&note.note.id), to)
            })
            .collect()
    }

    // Bases

    /// All notes and attachments of the notebook.
    pub fn entries(&self, notebook: &str) -> Vec<Entry> {
        let names = self.names(notebook);
        let mut backlinks: HashMap<ItemId, Vec<String>> = HashMap::new();
        for (from, to) in self.edges(notebook) {
            let path = names.path(&from);
            for id in to.into_iter().filter(|to| *to != from) {
                backlinks.entry(id).or_default().push(path.clone());
            }
        }
        let mut out: Vec<Entry> = names
            .items()
            .filter_map(|(id, _)| {
                let mut entry = if id.file {
                    self.file_entry(&names, self.files.get(&*id.id)?)
                } else {
                    self.note_entry(&names, self.notes.get(&id.id)?)
                };
                entry.backlinks = backlinks.remove(id).unwrap_or_default();
                entry.backlinks.sort_unstable();
                Some(entry)
            })
            .collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    pub fn note_entry(&self, names: &Names, data: &NoteData) -> Entry {
        let note = &data.note;
        let id = ItemId::note(&note.id);
        let (embeds, links): (Vec<&Link>, Vec<&Link>) =
            data.parsed.links.iter().partition(|l| l.embed);
        let mut seen = HashSet::new();
        let resolved_links = links
            .iter()
            .filter(|l| !l.path.is_empty())
            .filter_map(|l| self.resolve_link(names, data, &l.path))
            .filter(|id| seen.insert(id.clone()))
            .map(|id| names.path(&id))
            .collect();
        let paths = |links: Vec<&Link>| {
            let mut seen = HashSet::new();
            links
                .into_iter()
                .filter(|l| !l.path.is_empty() && seen.insert(&l.path))
                .map(|l| l.path.clone())
                .collect()
        };
        Entry {
            item: id.to_ref(),
            path: match names.get(&id) {
                Some(_) => names.path(&id),
                None => format!(
                    "{}.{}",
                    self.meta_in(names, data).path,
                    note.format.extension()
                ),
            },
            size: note.body.len() as u64,
            created_at: note.created_at,
            updated_at: note.updated_at,
            tags: data.parsed.tags.clone(),
            resolved_links,
            links: paths(links),
            embeds: paths(embeds),
            backlinks: Vec::new(),
            properties: data.parsed.properties.clone(),
        }
    }

    fn file_entry(&self, names: &Names, file: &NoteFile) -> Entry {
        let id = ItemId::file(&file.id);
        Entry {
            item: id.to_ref(),
            path: names.path(&id),
            size: file.size,
            created_at: file.created_at,
            updated_at: file.created_at,
            tags: Vec::new(),
            links: Vec::new(),
            resolved_links: Vec::new(),
            embeds: Vec::new(),
            backlinks: Vec::new(),
            properties: BTreeMap::new(),
        }
    }
}

fn compare_notes(old: &NoteData, new: &NoteData, out: &mut Changes) {
    if !same_meta(old, new) {
        out.trees.insert(old.note.notebook_id.clone());
        out.trees.insert(new.note.notebook_id.clone());
    }
    if old.note.body != new.note.body {
        out.notes.insert(new.note.id.clone());
    }
}
