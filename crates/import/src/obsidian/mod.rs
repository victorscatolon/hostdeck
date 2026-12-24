//! Obsidian vaults: a folder of `.md`, `.canvas` and `.base` files with attachments.
mod content;
mod export;
mod import;
mod settings;
mod walk;

pub use export::export;
pub use import::{import, preview};

use hostdeck_core::db::JobProgress;
use hostdeck_core::notes::{
    Note, NoteFile, NoteFolder, Notebook, ObsidianIssue, ObsidianIssueKind, ObsidianVault,
};
use hostdeck_core::{Error, ErrorCode, Result};
use hostdeck_store::Store;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const ISSUE_LIMIT: usize = 200;
const REGISTRY_LIMIT: u64 = 4 * 1024 * 1024;
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// The notebook, and whether it has to be saved to exist again: another device may have deleted it
/// while something was still being added to it here, and the app goes on listing it.
async fn find_notebook(store: &Store, id: &str) -> Result<(Notebook, bool)> {
    let missing = match store.get::<Notebook>(id).await {
        Ok(notebook) => return Ok((notebook, false)),
        Err(e) if e.code == ErrorCode::NotFound => e,
        Err(e) => return Err(e),
    };
    let Some(notebook) = store.deleted_notebooks(&[id.to_owned()]).await?.pop() else {
        return Err(missing);
    };
    let used = store
        .list::<Note>()
        .await?
        .iter()
        .any(|n| n.notebook_id == id)
        || store
            .list::<NoteFolder>()
            .await?
            .iter()
            .any(|f| f.notebook_id == id)
        || store
            .list::<NoteFile>()
            .await?
            .iter()
            .any(|f| f.notebook_id == id);
    if used {
        Ok((notebook, true))
    } else {
        Err(missing)
    }
}

/// Vaults registered in the Obsidian of this computer. Empty when there is none.
pub async fn vaults() -> Result<Vec<ObsidianVault>> {
    vaults_in(registry_dirs()).await
}

/// Reads the `obsidian.json` of each folder. Vaults whose folder no longer exists are left out.
pub async fn vaults_in(dirs: Vec<PathBuf>) -> Result<Vec<ObsidianVault>> {
    blocking(move || {
        let mut found: Vec<(u64, ObsidianVault)> = Vec::new();
        for dir in dirs {
            let Some(registry) = read_json(&dir.join("obsidian.json"), REGISTRY_LIMIT) else {
                continue;
            };
            for vault in registry
                .get("vaults")
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|v| v.values())
            {
                let Some(path) = vault.get("path").and_then(Value::as_str) else {
                    continue;
                };
                let folder = Path::new(path);
                if !folder.is_absolute()
                    || !folder.is_dir()
                    || found.iter().any(|(_, v)| v.path == path)
                {
                    continue;
                }
                let vault_info = ObsidianVault {
                    name: folder_name(folder),
                    path: path.to_owned(),
                };
                let opened = vault.get("ts").and_then(Value::as_u64).unwrap_or(0);
                found.push((opened, vault_info));
            }
        }
        // The most recently opened first.
        found.sort_by_key(|(opened, _)| std::cmp::Reverse(*opened));
        Ok(found.into_iter().map(|(_, v)| v).collect())
    })
    .await
}

fn registry_dirs() -> Vec<PathBuf> {
    let var = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    if cfg!(windows) {
        return var("APPDATA")
            .map(|d| d.join("obsidian"))
            .into_iter()
            .collect();
    }
    let Some(home) = var("HOME") else {
        return Vec::new();
    };
    if cfg!(target_os = "macos") {
        return vec![home.join("Library/Application Support/obsidian")];
    }
    vec![
        var("XDG_CONFIG_HOME")
            .unwrap_or_else(|| home.join(".config"))
            .join("obsidian"),
        home.join(".var/app/md.obsidian.Obsidian/config/obsidian"),
        home.join("snap/obsidian/current/.config/obsidian"),
    ]
}

/// `None` when it is missing, too large, not a regular file or not JSON.
fn read_json(path: &Path, limit: u64) -> Option<Value> {
    let bytes = walk::read_file(path, limit).ok().flatten()?;
    serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).ok()
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Obsidian compares paths without case.
fn key(path: &str) -> String {
    path.to_lowercase()
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// Name (or path) and extension, which stays with the dot. Something too long is not an extension.
fn split_extension(name: &str) -> (&str, &str) {
    let start = name.rfind('/').map_or(0, |i| i + 1);
    match name.rfind('.') {
        Some(at) if at > start && name.len() - at <= 32 => name.split_at(at),
        _ => (name, ""),
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| Error::internal("the work on the folder was interrupted"))?
}

fn check(cancel: &CancellationToken) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    Ok(())
}

/// Folder with its position in the tree; the parents come before the children.
struct Placed {
    folder: NoteFolder,
    /// Position of the parent in the list. `None` is the root.
    parent: Option<usize>,
    path: String,
}

/// Missing parents become the root, and so does each folder of a cycle, as in the index.
fn place(folders: Vec<NoteFolder>) -> Vec<Placed> {
    let at: HashMap<&str, usize> = folders
        .iter()
        .enumerate()
        .map(|(i, f)| (f.id.as_str(), i))
        .collect();
    let parents: Vec<Option<usize>> = folders
        .iter()
        .map(|f| at.get(f.parent_id.as_deref()?).copied())
        .collect();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); folders.len()];
    let mut queue = VecDeque::new();
    for (i, parent) in parents.iter().enumerate() {
        match parent.and_then(|p| children.get_mut(p)) {
            Some(siblings) => siblings.push(i),
            None => queue.push_back((i, None)),
        }
    }
    let mut left: Vec<Option<NoteFolder>> = folders.into_iter().map(Some).collect();
    let mut out: Vec<Placed> = Vec::with_capacity(left.len());
    loop {
        while let Some((i, parent)) = queue.pop_front() {
            let Some(folder) = left.get_mut(i).and_then(Option::take) else {
                continue;
            };
            let above = parent.and_then(|p: usize| out.get(p));
            let path = join(above.map_or("", |p| &p.path), &folder.name);
            let here = Some(out.len());
            let below = children.get_mut(i).map(std::mem::take).unwrap_or_default();
            queue.extend(below.into_iter().map(|c| (c, here)));
            out.push(Placed {
                folder,
                parent,
                path,
            });
        }
        // What is left is in a cycle or hangs from one: going up always reaches it.
        let Some(start) = left.iter().position(Option::is_some) else {
            return out;
        };
        let up = |i: usize| parents.get(i).copied().flatten().unwrap_or(i);
        let inside = (0..left.len()).fold(start, |i, _| up(i));
        let mut i = inside;
        loop {
            queue.push_back((i, None));
            i = up(i);
            if i == inside {
                break;
            }
        }
    }
}

/// Bounded list. What was lost comes before what is only a remark.
#[derive(Default)]
struct Issues {
    lost: Vec<ObsidianIssue>,
    notes: Vec<ObsidianIssue>,
    total: u32,
}

impl Issues {
    fn add(&mut self, kind: ObsidianIssueKind, path: &str, detail: impl Into<String>) {
        use ObsidianIssueKind as K;
        let list = match kind {
            K::Encoding | K::TooLarge | K::Symlink | K::Unreadable | K::Renamed => &mut self.lost,
            K::BrokenLink | K::PluginSyntax | K::Setting => &mut self.notes,
        };
        if list.len() < ISSUE_LIMIT {
            list.push(ObsidianIssue {
                kind,
                path: path.to_owned(),
                detail: detail.into(),
            });
        }
        self.total = self.total.saturating_add(1);
    }

    /// The list and how many did not fit.
    fn finish(mut self) -> (Vec<ObsidianIssue>, u32) {
        self.lost.append(&mut self.notes);
        self.lost.truncate(ISSUE_LIMIT);
        let more = self.total.saturating_sub(self.lost.len() as u32);
        (self.lost, more)
    }
}

/// Rate-limited progress in bytes; whoever does not keep up misses steps.
struct Progress {
    sender: mpsc::Sender<JobProgress>,
    total: u64,
    done: u64,
    last: Option<Instant>,
}

impl Progress {
    fn new(sender: mpsc::Sender<JobProgress>, total: u64) -> Self {
        Self {
            sender,
            total,
            done: 0,
            last: None,
        }
    }
    fn add(&mut self, bytes: u64) {
        self.done += bytes;
        if self.done >= self.total || self.last.is_none_or(|t| t.elapsed() >= PROGRESS_EVERY) {
            self.last = Some(Instant::now());
            let _ = self.sender.try_send(JobProgress {
                done: self.done.min(self.total),
                total: Some(self.total),
                unit: "bytes".into(),
            });
        }
    }
}
