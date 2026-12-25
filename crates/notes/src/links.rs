//! Names of a notebook and how links find them, as Obsidian does.
use crate::parse::{self, Heading, Parsed};
use hostdeck_core::notes::{NoteFolder, NoteFormat, NoteItemRef};
use hostdeck_core::{Error, Result};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId {
    pub file: bool,
    pub id: Arc<str>,
}

impl ItemId {
    pub fn note(id: &str) -> Self {
        Self {
            file: false,
            id: id.into(),
        }
    }
    pub fn file(id: &str) -> Self {
        Self {
            file: true,
            id: id.into(),
        }
    }
    pub fn to_ref(&self) -> NoteItemRef {
        let id = self.id.to_string();
        if self.file {
            NoteItemRef::File { id }
        } else {
            NoteItemRef::Note { id }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub folder: Option<String>,
    /// With extension, also for notes.
    pub file_name: String,
    /// `file_name` in lowercase.
    lower: String,
    /// Without the extension that links may leave out.
    stem: usize,
}

impl Item {
    pub fn note(folder: Option<&str>, name: &str, format: NoteFormat) -> Self {
        let file_name = format!("{name}.{}", format.extension());
        let stem = match format {
            NoteFormat::Markdown => name.len(),
            NoteFormat::Canvas | NoteFormat::Base => file_name.len(),
        };
        Self::new(folder, file_name, stem)
    }
    pub fn file(folder: Option<&str>, name: &str) -> Self {
        Self::new(folder, name.to_owned(), name.len())
    }
    fn new(folder: Option<&str>, file_name: String, stem: usize) -> Self {
        Self {
            folder: folder.map(str::to_owned),
            lower: file_name.to_lowercase(),
            file_name,
            stem,
        }
    }
    /// What a link to it needs to say.
    pub fn link_name(&self) -> &str {
        &self.file_name[..self.stem]
    }
    fn is_markdown(&self) -> bool {
        self.stem < self.file_name.len()
    }
}

#[derive(Debug, Clone, Default)]
struct Folder {
    /// `None` also when the parent is missing or part of a cycle.
    parent: Option<String>,
    name: String,
    path: String,
    lower: String,
}

/// Where everything outside the trash is.
#[derive(Debug, Clone, Default)]
pub struct Names {
    folders: HashMap<String, Folder>,
    items: HashMap<ItemId, Item>,
    by_key: HashMap<String, Vec<ItemId>>,
}

/// Last part of a link or name, as both are compared.
pub fn key(name: &str) -> String {
    let mut key = name.to_lowercase();
    if key.ends_with(".md") {
        key.truncate(key.len() - 3);
    }
    key
}

/// The same for the path of a link.
pub fn link_key(path: &str) -> String {
    key(path.rsplit('/').next().unwrap_or(path).trim())
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

fn is_suffix(path: &str, suffix: &str) -> bool {
    path.strip_suffix(suffix)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('/') || suffix.is_empty())
}

impl Names {
    pub fn set_folders<'a>(&mut self, folders: impl Iterator<Item = &'a NoteFolder>) {
        let raw: HashMap<&str, &NoteFolder> = folders.map(|f| (f.id.as_str(), f)).collect();
        let parent = |id: &str| -> Option<&str> {
            raw.get(id)
                .and_then(|f| f.parent_id.as_deref())
                .filter(|p| raw.contains_key(p))
        };
        // Folders of a cycle go to the root; the ones that hang from it stay where they are.
        let mut cyclic: HashSet<&str> = HashSet::new();
        let mut done: HashSet<&str> = HashSet::new();
        for start in raw.keys().copied() {
            let mut path = Vec::new();
            let mut on_path = HashSet::new();
            let mut at = Some(start);
            while let Some(id) = at.filter(|id| !done.contains(id)) {
                if !on_path.insert(id) {
                    let from = path.iter().position(|p| *p == id).unwrap_or(0);
                    cyclic.extend(&path[from..]);
                    break;
                }
                path.push(id);
                at = parent(id);
            }
            done.extend(path);
        }
        let parent = |id: &str| parent(id).filter(|_| !cyclic.contains(id));
        self.folders.clear();
        for start in raw.keys().copied() {
            let mut chain = Vec::new();
            let mut at = Some(start);
            while let Some(id) = at.filter(|id| !self.folders.contains_key(*id)) {
                chain.push(id);
                at = parent(id);
            }
            for id in chain.into_iter().rev() {
                let Some(folder) = raw.get(id) else { continue };
                let above = parent(id);
                let path = join(self.folder_path(above), &folder.name);
                let folder = Folder {
                    parent: above.map(str::to_owned),
                    name: folder.name.clone(),
                    lower: path.to_lowercase(),
                    path,
                };
                self.folders.insert(id.to_owned(), folder);
            }
        }
    }

    pub fn set(&mut self, id: ItemId, item: Option<Item>) {
        if let Some(old) = self.items.remove(&id) {
            let key = key(&old.file_name);
            if let Some(ids) = self.by_key.get_mut(&key) {
                ids.retain(|i| *i != id);
                if ids.is_empty() {
                    self.by_key.remove(&key);
                }
            }
        }
        if let Some(item) = item {
            self.by_key
                .entry(key(&item.file_name))
                .or_default()
                .push(id.clone());
            self.items.insert(id, item);
        }
    }

    pub fn get(&self, id: &ItemId) -> Option<&Item> {
        self.items.get(id)
    }
    pub fn items(&self) -> impl Iterator<Item = (&ItemId, &Item)> {
        self.items.iter()
    }

    /// The folder where it is shown: `None` if it does not exist.
    pub fn folder<'a>(&self, id: Option<&'a str>) -> Option<&'a str> {
        id.filter(|id| self.folders.contains_key(*id))
    }
    pub fn folder_path(&self, id: Option<&str>) -> &str {
        id.and_then(|id| self.folders.get(id))
            .map_or("", |f| f.path.as_str())
    }
    fn folder_lower(&self, id: Option<&str>) -> &str {
        id.and_then(|id| self.folders.get(id))
            .map_or("", |f| f.lower.as_str())
    }
    pub fn parent(&self, id: &str) -> Option<&str> {
        self.folders.get(id)?.parent.as_deref()
    }
    /// The folder itself or one above it. There are no cycles here.
    pub fn is_inside(&self, folder: Option<&str>, ancestor: &str) -> bool {
        let mut at = folder;
        while let Some(id) = at {
            if id == ancestor {
                return true;
            }
            at = self.parent(id);
        }
        false
    }

    /// With extension.
    pub fn path(&self, id: &ItemId) -> String {
        self.items.get(id).map_or_else(String::new, |item| {
            join(self.folder_path(item.folder.as_deref()), &item.file_name)
        })
    }

    pub fn is_taken(&self, folder: Option<&str>, file_name: &str, except: Option<&ItemId>) -> bool {
        let folder = self.folder(folder);
        let lower = file_name.to_lowercase();
        self.by_key.get(&key(file_name)).is_some_and(|ids| {
            ids.iter().filter(|id| Some(*id) != except).any(|id| {
                self.items
                    .get(id)
                    .is_some_and(|i| i.lower == lower && self.folder(i.folder.as_deref()) == folder)
            })
        })
    }
    pub fn child_folder(&self, parent: Option<&str>, name: &str) -> Option<&str> {
        let parent = self.folder(parent);
        let lower = name.to_lowercase();
        self.folders
            .iter()
            .filter(|(_, f)| f.parent.as_deref() == parent && f.name.to_lowercase() == lower)
            .map(|(id, _)| id.as_str())
            .min()
    }
    /// `name`, or `name 1`, `name 2`... `extension` has the dot.
    pub fn free_name(&self, folder: Option<&str>, name: &str, extension: &str) -> String {
        let mut free = name.to_owned();
        let mut n = 0_u32;
        while self.is_taken(folder, &format!("{free}{extension}"), None) {
            n += 1;
            free = format!("{name} {n}");
        }
        free
    }

    /// Finds the destination of a link written in a file of the folder `from`. The exact path comes
    /// first, then the same folder, then the shortest path. An empty path finds nothing.
    pub fn resolve(&self, from: Option<&str>, path: &str) -> Option<&ItemId> {
        let from = self.folder_lower(from);
        let path = path.trim().to_lowercase();
        let first = path.split('/').next().unwrap_or("");
        let relative = matches!(first, "." | "..");
        let fixed = relative || path.starts_with('/');
        let mut parts: Vec<&str> = Vec::new();
        if relative {
            parts.extend(from.split('/').filter(|s| !s.is_empty()));
        }
        for part in path.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop()?;
                }
                part => parts.push(part),
            }
        }
        let name = parts.pop()?.trim();
        let folder = parts.join("/");
        let near = if folder.is_empty() {
            from.to_owned()
        } else {
            join(from, &folder)
        };
        self.by_key
            .get(&key(name))?
            .iter()
            .filter_map(|id| {
                let item = self.items.get(id)?;
                let at = self.folder_lower(item.folder.as_deref());
                let exact = at == folder;
                if !exact && (fixed || !is_suffix(at, &folder)) {
                    return None;
                }
                // `[[a.canvas]]` prefers the canvas to a note called `a.canvas`; `[[a]]`, the note.
                // With the exact path the whole name decides, so that every item can be reached.
                let good = if exact || name.contains('.') {
                    item.lower == name
                } else {
                    item.is_markdown()
                };
                let rank = (
                    Reverse(exact),
                    Reverse(good),
                    Reverse(at == near),
                    at.len() + item.lower.len(),
                    at,
                    id,
                );
                Some((rank, id))
            })
            .min_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, id)| id)
    }

    /// Shortest text that resolves to the item, with at least `folders` folders in it.
    pub fn link_text(
        &self,
        from: Option<&str>,
        id: &ItemId,
        folders: usize,
        extension: bool,
    ) -> Option<String> {
        let item = self.items.get(id)?;
        let name = if extension {
            &item.file_name
        } else {
            item.link_name()
        };
        let folder = self.folder_path(item.folder.as_deref());
        let parts: Vec<&str> = folder.split('/').filter(|s| !s.is_empty()).collect();
        (folders.min(parts.len())..=parts.len())
            .map(|n| join(&parts[parts.len() - n..].join("/"), name))
            .chain([format!("/{}", join(folder, name))])
            .find(|text| self.resolve(from, text) == Some(id))
    }

    /// `./x`, `../x`, from the folder `from`.
    pub fn relative_text(
        &self,
        from: Option<&str>,
        id: &ItemId,
        extension: bool,
    ) -> Option<String> {
        let item = self.items.get(id)?;
        let split = |id: Option<&str>| -> Vec<&str> {
            self.folder_path(id)
                .split('/')
                .filter(|s| !s.is_empty())
                .collect()
        };
        let (from, to) = (split(from), split(item.folder.as_deref()));
        let common = from
            .iter()
            .zip(&to)
            .take_while(|(a, b)| a.to_lowercase() == b.to_lowercase())
            .count();
        let up = from.len() - common;
        let mut out = if up == 0 {
            "./".to_owned()
        } else {
            "../".repeat(up)
        };
        for part in &to[common..] {
            out.push_str(part);
            out.push('/');
        }
        out.push_str(if extension {
            &item.file_name
        } else {
            item.link_name()
        });
        Some(out)
    }
}

/// Obsidian ignores punctuation and case when it compares headings.
pub fn normalize_heading(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| match c {
            '-' | '_' | '\'' => c,
            c if c.is_ascii_punctuation() => ' ',
            c => c,
        })
        .collect();
    clean
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// `#heading`, `#heading#nested` or `#^block`.
pub fn has_subpath(parsed: &Parsed, subpath: &str) -> bool {
    let target = subpath.trim_start_matches('#').trim();
    if let Some(id) = target.strip_prefix('^') {
        return parsed.blocks.iter().any(|b| b.id.eq_ignore_ascii_case(id));
    }
    let parts: Vec<String> = target
        .split('#')
        .map(normalize_heading)
        .filter(|p| !p.is_empty())
        .collect();
    !parts.is_empty() && find_heading(&parsed.headings, &parts).is_some()
}

fn find_heading<'a>(headings: &'a [Heading], parts: &[String]) -> Option<&'a Heading> {
    // For each open heading, how many parts it and the ones above it match.
    let mut open: Vec<(u8, usize)> = Vec::new();
    for heading in headings {
        while open
            .last()
            .is_some_and(|(level, _)| *level >= heading.level)
        {
            open.pop();
        }
        let mut matched = open.last().map_or(0, |(_, n)| *n);
        if parts.get(matched) == Some(&normalize_heading(&heading.text)) {
            matched += 1;
        }
        if matched == parts.len() {
            return Some(heading);
        }
        open.push((heading.level, matched));
    }
    None
}

/// Refuses names that links or other systems could not handle.
pub fn check_name(name: &str) -> Result<()> {
    let bad = |c: char| c.is_control() || "/\\:*?\"<>|#^[]".contains(c);
    if name.trim().is_empty() {
        return Err(Error::invalid("the name is empty").with_detail("nameEmpty"));
    }
    if name.contains(bad) {
        return Err(Error::invalid("the name has invalid characters").with_detail("nameCharacters"));
    }
    if name.starts_with('.') || name.ends_with('.') || name.trim() != name {
        return Err(Error::invalid("the name has a dot or space at an end").with_detail("nameEnds"));
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    let numbered = |prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|n: &str| matches!(n.as_bytes(), [b'1'..=b'9']))
    };
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
    {
        return Err(Error::invalid("the name is reserved by Windows").with_detail("nameReserved"));
    }
    Ok(())
}

/// Closest name that [`check_name`] accepts, for files that come from outside.
pub fn clean_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| match c {
            c if c.is_control() || "/\\:*?\"<>|#^[]".contains(c) => '-',
            c => c,
        })
        .collect();
    let end = |c: char| c == '.' || c.is_whitespace();
    let clean = clean.trim_end_matches(end).trim_start();
    // `.png` is an extension without a name; `.gitignore` is a name.
    let only_extension = clean.starts_with('.')
        && clean.rfind('.') == Some(0)
        && crate::text::mime(clean) != crate::text::mime("");
    let mut clean = if only_extension {
        format!("file{clean}")
    } else {
        clean.trim_start_matches(end).to_owned()
    };
    if clean.is_empty() {
        clean.push_str("file");
    }
    if check_name(&clean).is_err() {
        // Only the reserved ones are left.
        clean.insert(0, '_');
    }
    clean
}

/// Files of a vault that is not in the store, to find its broken links before importing it.
#[derive(Debug, Default)]
pub struct VaultPaths(Names);

impl VaultPaths {
    /// Paths relative to the vault, with `/` and extension.
    pub fn new<S: AsRef<str>>(paths: impl IntoIterator<Item = S>) -> Self {
        let mut names = Names::default();
        let mut folders: HashMap<String, NoteFolder> = HashMap::new();
        for path in paths {
            let path = path.as_ref();
            let (folder, name) = split_path(path);
            let mut at = folder;
            while let Some(id) = at.filter(|id| !folders.contains_key(*id)) {
                let (parent, name) = split_path(id);
                folders.insert(
                    id.to_owned(),
                    NoteFolder {
                        id: id.to_owned(),
                        parent_id: parent.map(str::to_owned),
                        name: name.to_owned(),
                        ..NoteFolder::default()
                    },
                );
                at = parent;
            }
            let item = match note_name(name) {
                Some((name, format)) => Item::note(folder, name, format),
                None => Item::file(folder, name),
            };
            names.set(ItemId::file(path), Some(item));
        }
        names.set_folders(folders.values());
        Self(names)
    }

    /// Paths, as written in the file `path`, that lead nowhere. Without repetition.
    pub fn broken_links(&self, path: &str, body: &str) -> Vec<String> {
        let (folder, name) = split_path(path);
        let Some((_, format)) = note_name(name) else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        parse::parse(format, body)
            .links
            .into_iter()
            .map(|l| l.path)
            .filter(|p| !p.is_empty() && self.0.resolve(folder, p).is_none())
            .filter(|p| seen.insert(p.clone()))
            .collect()
    }
}

fn split_path(path: &str) -> (Option<&str>, &str) {
    match path.rsplit_once('/') {
        Some((folder, name)) => (Some(folder), name),
        None => (None, path),
    }
}

fn note_name(file_name: &str) -> Option<(&str, NoteFormat)> {
    let (name, extension) = file_name.rsplit_once('.')?;
    Some((name, NoteFormat::from_extension(extension)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for name in ["Note", "a.b", "ação 🎉", "COM10", "console", "it's (1)"] {
            assert!(check_name(name).is_ok(), "{name}");
        }
        for name in [
            "", " a", "a ", "a.", ".a", "a|b", "a?", "a[b", "a^", "nul", "Com1.txt", "LPT9", "a\tb",
        ] {
            assert!(check_name(name).is_err(), "{name}");
        }
    }

    #[test]
    fn names_from_outside_are_cleaned() {
        for (name, wanted) in [
            ("pic.png", "pic.png"),
            ("a/b:c?.png", "a-b-c-.png"),
            ("notes #1 [x]^.pdf", "notes -1 -x--.pdf"),
            ("end. . ", "end"),
            (" .. .hidden", "hidden"),
            (".gitignore", "gitignore"),
            (".PNG", "file.PNG"),
            ("", "file"),
            (" ... ", "file"),
            ("con.txt", "_con.txt"),
            ("LPT1", "_LPT1"),
            ("a\tb\0.txt", "a-b-.txt"),
            ("ação 🎉.tar.gz", "ação 🎉.tar.gz"),
        ] {
            assert_eq!(clean_name(name), wanted, "{name:?}");
            assert!(check_name(wanted).is_ok(), "{wanted:?}");
        }
    }

    #[test]
    fn headings_ignore_punctuation() {
        assert_eq!(
            normalize_heading("**Bold**: [[Link|x]],  done!"),
            "bold link x done"
        );
    }

    #[test]
    fn broken_links_of_a_vault() {
        let vault = VaultPaths::new(["a/Note.md", "a/b/Board.canvas", "pic.png", "From.md"]);
        let body = "[[note]] [[b/board.canvas]] ![[PIC.png]] [[#here]] [x](a/Note.md#y) \
            [[Missing]] [[missing#z]] [[Missing]] [y](https://x.y)";
        assert_eq!(vault.broken_links("From.md", body), ["Missing", "missing"]);
        assert_eq!(vault.broken_links("a/Note.md", "[[../From]]"), [""; 0]);
        let canvas =
            r#"{"nodes":[{"type":"file","file":"pic.png"},{"type":"file","file":"no.png"}]}"#;
        assert_eq!(vault.broken_links("a/b/Board.canvas", canvas), ["no.png"]);
    }
}
