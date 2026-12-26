//! From the notebook to a folder that Obsidian opens.
use super::{
    Issues, Progress, blocking, check, find_notebook, join, key, place, settings, split_extension,
};
use portopus_core::db::JobProgress;
use portopus_core::notes::{
    Note, NoteBookmark, NoteFile, NoteFolder, Notebook, ObsidianIssueKind, ObsidianReport,
};
use portopus_core::{Error, ErrorCode, Result};
use portopus_store::Store;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::{File, FileTimes, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Limit of the common file systems, in bytes or UTF-16 units: bytes satisfy both.
const NAME_BYTES: usize = 255;

/// Writes the notebook to a new or empty folder, which Obsidian can open. Without the end of the
/// export, what was written is deleted.
pub async fn export(
    store: &Store,
    notebook_id: &str,
    path: &Path,
    progress: mpsc::Sender<JobProgress>,
    cancel: &CancellationToken,
) -> Result<ObsidianReport> {
    let (notebook, _) = find_notebook(store, notebook_id).await?;
    let mut folders: Vec<NoteFolder> = store.list().await?;
    folders.retain(|f| f.notebook_id == notebook_id);
    let mut notes: Vec<Note> = store.list().await?;
    notes.retain(|n| n.notebook_id == notebook_id && n.trashed_at.is_none());
    let mut files: Vec<NoteFile> = store.list().await?;
    files.retain(|f| f.notebook_id == notebook_id && f.trashed_at.is_none());

    let bytes = notes.iter().map(|n| n.body.len() as u64).sum::<u64>()
        + files.iter().map(|f| f.size).sum::<u64>();
    let mut progress = Progress::new(progress, bytes);
    let mut report = ObsidianReport {
        notebook_id: notebook_id.to_owned(),
        notes: notes.len() as u32,
        folders: folders.len() as u32,
        ..ObsidianReport::default()
    };

    let (root, token) = (path.to_owned(), cancel.clone());
    let (mut out, mut progress) = blocking(move || {
        let mut out = Output::create(&root)?;
        out.folders(folders)?;
        for note in notes {
            check(&token)?;
            out.note(&note)?;
            progress.add(note.body.len() as u64);
        }
        Ok((out, progress))
    })
    .await?;

    for file in files {
        check(cancel)?;
        let size = file.size;
        let data = match store.blob(&file.content_id).await {
            Ok(data) => data,
            Err(e) if e.code == ErrorCode::Corrupted => None,
            Err(e) => return Err(e),
        };
        match data {
            Some(data) => {
                out = blocking(move || {
                    out.file(&file, &data)?;
                    Ok(out)
                })
                .await?;
                report.files += 1;
            }
            None => {
                let path = join(&out.original(file.folder_id.as_deref()), &file.name);
                out.issues
                    .add(ObsidianIssueKind::Unreadable, &path, "contentPending");
            }
        }
        progress.add(size);
    }
    check(cancel)?;

    let now = store.now();
    let issues = blocking(move || {
        out.settings(&notebook, now)?;
        Ok(out.finish())
    })
    .await?;
    (report.issues, report.more_issues) = issues.finish();
    Ok(report)
}

struct ExportedFolder {
    original: String,
    path: String,
}

/// Only creates; never overwrites, so nothing outside the folder can be reached through a link.
/// Dropping it before [`Output::finish`] deletes what was created.
struct Output {
    root: PathBuf,
    /// Lower-case path -> next number to try.
    used: HashMap<String, u32>,
    /// By id.
    folders: HashMap<String, ExportedFolder>,
    /// Lower-case original path (notes without extension) -> exported path.
    folder_paths: HashMap<String, String>,
    note_paths: HashMap<String, String>,
    notes: HashMap<String, String>,
    created: Vec<(PathBuf, bool)>,
    issues: Issues,
}

impl Drop for Output {
    fn drop(&mut self) {
        // One by one: something else written meanwhile stays.
        for (path, dir) in self.created.iter().rev() {
            let _ = if *dir {
                std::fs::remove_dir(path)
            } else {
                std::fs::remove_file(path)
            };
        }
    }
}

impl Output {
    fn create(root: &Path) -> Result<Self> {
        let root = std::path::absolute(root)?;
        let mut created = Vec::new();
        match std::fs::read_dir(&root) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    return Err(Error::invalid("the folder is not empty"));
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if let Some(parent) = root.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::create_dir(&root)?;
                created.push((root.clone(), true));
            }
            Err(e) if e.kind() == ErrorKind::NotADirectory => {
                return Err(Error::invalid("the path is not a folder"));
            }
            Err(e) => return Err(e.into()),
        }
        Ok(Self {
            root,
            used: HashMap::new(),
            folders: HashMap::new(),
            folder_paths: HashMap::new(),
            note_paths: HashMap::new(),
            notes: HashMap::new(),
            created,
            issues: Issues::default(),
        })
    }

    fn finish(mut self) -> Issues {
        self.created.clear();
        std::mem::take(&mut self.issues)
    }

    fn original(&self, folder: Option<&str>) -> String {
        folder
            .and_then(|f| self.folders.get(f))
            .map_or(String::new(), |f| f.original.clone())
    }

    /// Creates `name` in `folder` under the first free valid name. Returns the exported path.
    fn place<T>(
        &mut self,
        folder: Option<&str>,
        name: &str,
        make: impl Fn(&Path) -> std::io::Result<T>,
    ) -> Result<(String, T)> {
        let above = folder
            .and_then(|f| self.folders.get(f))
            .map_or(String::new(), |f| f.path.clone());
        let valid = valid_name(name);
        let base = key(&join(&above, &valid));
        let mut number = self.used.get(&base).copied().unwrap_or(0);
        loop {
            let candidate = numbered(&valid, number);
            number += 1;
            let path = join(&above, &candidate);
            if number > 1 && self.used.contains_key(&key(&path)) {
                continue;
            }
            // The path only has valid names, so it stays inside the root.
            let disk = path.split('/').fold(self.root.clone(), |p, n| p.join(n));
            match make(&disk) {
                Ok(made) => {
                    self.used.insert(key(&path), 1);
                    self.used.insert(base, number);
                    if candidate != name {
                        let original = join(&self.original(folder), name);
                        self.issues
                            .add(ObsidianIssueKind::Renamed, &original, candidate);
                    }
                    let dir = disk.is_dir();
                    self.created.push((disk, dir));
                    return Ok((path, made));
                }
                // The file system knows about equalities that lower case does not.
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn folders(&mut self, folders: Vec<NoteFolder>) -> Result<()> {
        let placed = place(folders);
        for f in &placed {
            let parent = f.parent.and_then(|p| placed.get(p));
            let parent = parent.map(|p| p.folder.id.as_str());
            let (path, ()) = self.place(parent, &f.folder.name, |p| std::fs::create_dir(p))?;
            self.folder_paths
                .entry(key(&f.path))
                .or_insert_with(|| path.clone());
            let exported = ExportedFolder {
                original: f.path.clone(),
                path,
            };
            self.folders.insert(f.folder.id.clone(), exported);
        }
        Ok(())
    }

    fn write(
        &mut self,
        folder: Option<&str>,
        name: &str,
        data: &[u8],
        times: (u64, u64),
    ) -> Result<String> {
        let (path, mut file) = self.place(folder, name, |p| {
            OpenOptions::new().write(true).create_new(true).open(p)
        })?;
        file.write_all(data)?;
        set_times(&file, times);
        Ok(path)
    }

    fn note(&mut self, note: &Note) -> Result<()> {
        let folder = note.folder_id.as_deref();
        let name = format!("{}.{}", note.name, note.format.extension());
        let times = (note.created_at, note.updated_at);
        let path = self.write(folder, &name, note.body.as_bytes(), times)?;
        let original = key(&join(&self.original(folder), &note.name));
        let bare = split_extension(&path).0.to_owned();
        self.note_paths.entry(original).or_insert(bare);
        self.notes.insert(note.id.clone(), path);
        Ok(())
    }

    fn file(&mut self, file: &NoteFile, data: &[u8]) -> Result<()> {
        let times = (file.created_at, file.created_at);
        self.write(file.folder_id.as_deref(), &file.name, data, times)
            .map(drop)
    }

    fn settings(&mut self, notebook: &Notebook, now: u64) -> Result<()> {
        let mut bookmarks = Vec::new();
        for mark in &notebook.bookmarks {
            let mut item = match mark {
                NoteBookmark::Note { id, subpath, title } => self.notes.get(id).map(|path| {
                    let mut item = json!({ "type": "file", "path": path });
                    for (field, value) in [("subpath", subpath), ("title", title)] {
                        if let (Some(value), Some(map)) = (value, item.as_object_mut()) {
                            map.insert(field.into(), value.as_str().into());
                        }
                    }
                    item
                }),
                NoteBookmark::Folder { id } => self
                    .folders
                    .get(id)
                    .map(|f| json!({ "type": "folder", "path": f.path })),
                NoteBookmark::Search { query } => Some(json!({ "type": "search", "query": query })),
            };
            match item.as_mut().and_then(Value::as_object_mut) {
                Some(map) => {
                    map.insert("ctime".into(), now.into());
                    bookmarks.extend(item);
                }
                None => {
                    let title = match mark {
                        NoteBookmark::Note { title, .. } => title.as_deref().unwrap_or_default(),
                        _ => "",
                    };
                    let file = ".obsidian/bookmarks.json";
                    self.issues.add(ObsidianIssueKind::Setting, file, title);
                }
            }
        }
        let find = |paths: &HashMap<String, String>, path: &str| {
            let found = paths.get(&key(path));
            found.map_or_else(|| path.to_owned(), Clone::clone)
        };
        let files = settings::files(
            notebook,
            |path| find(&self.folder_paths, path),
            |path| find(&self.note_paths, path),
            bookmarks,
        );
        let dir = self.root.join(".obsidian");
        std::fs::create_dir(&dir)?;
        self.created.push((dir.clone(), true));
        for (name, value) in files {
            let path = dir.join(name);
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            self.created.push((path, false));
            file.write_all(&serde_json::to_vec_pretty(&value)?)?;
        }
        Ok(())
    }
}

/// Best effort: a date the file system refuses does not stop the export.
fn set_times(file: &File, (created, modified): (u64, u64)) {
    let at = |ms| -> Option<SystemTime> { UNIX_EPOCH.checked_add(Duration::from_millis(ms)) };
    let mut times = FileTimes::new();
    if let Some(modified) = at(modified) {
        times = times.set_modified(modified);
    }
    #[cfg(any(windows, target_os = "macos"))]
    if let Some(created) = at(created) {
        #[cfg(target_os = "macos")]
        use std::os::macos::fs::FileTimesExt;
        #[cfg(windows)]
        use std::os::windows::fs::FileTimesExt;
        times = times.set_created(created);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = created;
    let _ = file.set_times(times);
}

fn cut(text: &str, bytes: usize) -> &str {
    let mut end = text.len().min(bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn numbered(name: &str, number: u32) -> String {
    if number == 0 {
        return name.to_owned();
    }
    let (stem, ext) = split_extension(name);
    let suffix = format!(" {number}{ext}");
    format!("{}{suffix}", cut(stem, NAME_BYTES - suffix.len()))
}

/// Valid on every system, whatever this one is: the folder may be copied to another.
fn valid_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    // Windows drops them, and a dot in front hides the file from Obsidian.
    out.truncate(out.trim_end_matches([' ', '.']).len());
    if out.starts_with('.') {
        out.replace_range(..1, "_");
    }
    let device = out.split('.').next().unwrap_or_default().trim_end();
    if out.is_empty() || is_device(device) {
        out.insert(0, '_');
    }
    if out.len() > NAME_BYTES {
        let (stem, ext) = split_extension(&out);
        out = format!("{}{ext}", cut(stem, NAME_BYTES - ext.len()));
        out.truncate(out.trim_end_matches([' ', '.']).len());
    }
    out
}

fn is_device(stem: &str) -> bool {
    let stem = stem.to_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    let mut rest = port.unwrap_or_default().chars();
    // Windows also reserves the superscript digits.
    matches!(rest.next(), Some('0'..='9' | '¹' | '²' | '³')) && rest.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for (name, expected) in [
            ("normal ção 🚀.md", "normal ção 🚀.md"),
            ("a/b\\c:d*?.md", "a_b_c_d__.md"),
            ("..", "_"),
            ("../../x.md", "_._.._x.md"),
            (".obsidian", "_obsidian"),
            ("end. .", "end"),
            ("", "_"),
            ("con", "_con"),
            ("NUL.tar.gz", "_NUL.tar.gz"),
            ("com¹.md", "_com¹.md"),
            ("COM10.md", "COM10.md"),
            ("a\0b", "a_b"),
        ] {
            assert_eq!(valid_name(name), expected, "{name:?}");
        }
        let long = valid_name(&format!("{}.md", "é".repeat(300)));
        assert!(long.len() <= NAME_BYTES && long.ends_with("é.md"));
        assert_eq!(numbered("a.md", 2), "a 2.md");
        assert!(numbered(&long, 12).len() <= NAME_BYTES);
    }
}
