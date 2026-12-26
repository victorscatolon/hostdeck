//! Reading of the folder, which is never changed.
use super::{Issues, check, folder_name, join, key, split_extension};
use portopus_core::notes::{NoteFormat, ObsidianIssueKind};
use portopus_core::{Error, Result};
use std::fs::{File, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;

pub struct Folder {
    /// Position of the parent, which comes before. `None` is the root.
    pub parent: Option<usize>,
    pub name: String,
    pub path: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Note(NoteFormat),
    File,
}

pub struct Item {
    pub kind: Kind,
    pub folder: Option<usize>,
    /// As Portopus keeps it: without extension in the notes.
    pub name: String,
    /// Relative to the vault, with extension.
    pub path: String,
    pub disk: PathBuf,
    pub size: u64,
    pub created: u64,
    pub modified: u64,
}

impl Item {
    pub fn is_note(&self) -> bool {
        self.kind != Kind::File
    }
}

pub struct Vault {
    pub root: PathBuf,
    pub name: String,
    pub is_vault: bool,
    pub folders: Vec<Folder>,
    pub items: Vec<Item>,
    pub issues: Issues,
}

fn millis(time: std::io::Result<SystemTime>) -> Option<u64> {
    let since = time.ok()?.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(since.as_millis()).ok()
}

/// Creation and modification. Not every file system has the first.
fn times(meta: &Metadata) -> (u64, u64) {
    let modified = millis(meta.modified()).unwrap_or(0);
    (millis(meta.created()).unwrap_or(modified), modified)
}

/// `None` when it is larger than `limit`. Does not follow links.
pub fn read_file(path: &Path, limit: u64) -> std::io::Result<Option<Vec<u8>>> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let mut data = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut data)?;
    Ok((data.len() as u64 <= limit).then_some(data))
}

/// Names starting with a dot are skipped, as Obsidian does: settings, trash, version control.
pub fn walk(root: &Path, cancel: &CancellationToken) -> Result<Vault> {
    let root = std::path::absolute(root)?;
    if !std::fs::metadata(&root)?.is_dir() {
        return Err(Error::invalid("the path is not a folder"));
    }
    let mut vault = Vault {
        name: folder_name(&root),
        is_vault: std::fs::symlink_metadata(root.join(".obsidian")).is_ok_and(|m| m.is_dir()),
        folders: Vec::new(),
        items: Vec::new(),
        issues: Issues::default(),
        root: root.clone(),
    };
    // The chosen folder itself has to be readable; the others become an issue.
    std::fs::read_dir(&root)?;
    let mut pending = vec![(root, None)];
    while let Some((dir, folder)) = pending.pop() {
        vault.read_dir(&dir, folder, &mut pending, cancel)?;
    }
    Ok(vault)
}

impl Vault {
    fn read_dir(
        &mut self,
        dir: &Path,
        folder: Option<usize>,
        pending: &mut Vec<(PathBuf, Option<usize>)>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        use ObsidianIssueKind as K;
        let above = folder
            .and_then(|f| self.folders.get(f))
            .map_or(String::new(), |f| f.path.clone());
        let Ok(entries) = std::fs::read_dir(dir) else {
            self.issues.add(K::Unreadable, &above, "");
            return Ok(());
        };
        let mut found = Vec::new();
        for entry in entries {
            check(cancel)?;
            match entry {
                Ok(entry) => found.push(entry),
                Err(_) => self.issues.add(K::Unreadable, &above, ""),
            }
        }
        // The order of the system changes between computers.
        found.sort_by_cached_key(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (key(&name), name)
        });
        for entry in found {
            check(cancel)?;
            let raw = entry.file_name();
            let name = raw.to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = join(&above, &name);
            // Does not follow links; on Windows, junctions count as links.
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                self.issues.add(K::Unreadable, &path, "");
                continue;
            };
            let kind = meta.file_type();
            if kind.is_symlink() {
                self.issues.add(K::Symlink, &path, "");
                continue;
            }
            if raw.to_str().is_none() {
                self.issues.add(K::Renamed, &path, name.clone());
            }
            if kind.is_dir() {
                pending.push((entry.path(), Some(self.folders.len())));
                self.folders.push(Folder {
                    parent: folder,
                    name,
                    path,
                });
            } else if !kind.is_file() {
                self.issues.add(K::Unreadable, &path, "");
            } else if meta.len() > portopus_store::NOTE_FILE_LIMIT {
                self.issues.add(K::TooLarge, &path, meta.len().to_string());
            } else {
                let (stem, ext) = split_extension(&name);
                let format = NoteFormat::from_extension(ext.trim_start_matches('.'));
                let (created, modified) = times(&meta);
                self.items.push(Item {
                    kind: format.map_or(Kind::File, Kind::Note),
                    folder,
                    name: match format {
                        Some(_) => stem.to_owned(),
                        None => name,
                    },
                    path,
                    disk: entry.path(),
                    size: meta.len(),
                    created,
                    modified,
                });
            }
        }
        Ok(())
    }
}
