//! Editing a remote file in an external program, uploading on save.
use crate::copy::{Copied, CopyJob, Counters, Partials, Progress, budget};
use crate::endpoint::{Endpoint, blocking, path_text};
use crate::files::{Files, cancellable};
use crate::names::local_name;
use crate::sftp::lock;
use crate::text::discard;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use portopus_core::files::{FileKind, FileRef, FileSide, FileVersion};
use portopus_core::{Error, ErrorCode, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::{CancellationToken, DropGuard};

const PREFIX: &str = "portopus-edit-";
/// Prefix from before the app was renamed: such a folder may hold a change that was not uploaded.
const OLD_PREFIX: &str = "hostdeck-edit-";
const LOCK_FILE: &str = ".lock";
/// Marks a change that was saved but not uploaded; a folder containing it is never deleted.
const UNSENT: &str = ".unsent";
/// Silence expected after the editor's last write.
const DEBOUNCE: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ExternalEditStatus {
    Uploaded,
    /// Changed on the server; nothing was uploaded. See [`ExternalEditor::upload`].
    RemoteChanged,
    Failed,
}

/// Same format as the UI's `files:external-edit` event.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalEditEvent {
    pub file: FileRef,
    pub status: ExternalEditStatus,
    pub message: Option<String>,
}

struct Baseline {
    /// Server version the user is editing on top of.
    remote: FileVersion,
    /// Local content that is already on the server.
    sent: String,
    /// Content whose upload was already reported as refused, so the warning is not repeated.
    refused: Option<String>,
}

struct Open {
    file: FileRef,
    dir: PathBuf,
    path: PathBuf,
    baseline: tokio::sync::Mutex<Baseline>,
    // Stop the watcher and the task together with the edit.
    _watcher: RecommendedWatcher,
    _stop: DropGuard,
}

struct Inner {
    files: Files,
    root: PathBuf,
    // Open while the session lives: tells a folder in use from the leftovers of a crash.
    lock: Mutex<Option<File>>,
    open: tokio::sync::Mutex<HashMap<FileRef, Arc<Open>>>,
    events: mpsc::UnboundedSender<ExternalEditEvent>,
}

/// Remote files open in external programs.
#[derive(Clone)]
pub struct ExternalEditor {
    inner: Arc<Inner>,
}

impl ExternalEditor {
    /// Creates the session's private folder in `base` (or in the system's temporary one) and
    /// deletes the leftovers of crashed runs, except those with a change not yet uploaded.
    pub fn new(
        files: Files,
        base: Option<PathBuf>,
    ) -> Result<(Self, mpsc::UnboundedReceiver<ExternalEditEvent>)> {
        let base = base.unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&base)?;
        remove_stale(&base);
        let mut builder = tempfile::Builder::new();
        builder.prefix(PREFIX);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let root = builder.tempdir_in(&base)?.keep();
        let lock = File::create(root.join(LOCK_FILE))?;
        lock.try_lock()
            .map_err(|e| Error::new(ErrorCode::Io, format!("could not lock: {e}")))?;
        let (events, receiver) = mpsc::unbounded_channel();
        let editor = Self {
            inner: Arc::new(Inner {
                files,
                root,
                lock: Mutex::new(Some(lock)),
                open: tokio::sync::Mutex::default(),
                events,
            }),
        };
        Ok((editor, receiver))
    }

    /// Downloads the file and starts watching it. Returns the local path, which the caller opens in
    /// the editor. A file already open returns the same path, without downloading again.
    pub async fn open(&self, file: &FileRef, cancel: &CancellationToken) -> Result<PathBuf> {
        if file.side == FileSide::Local {
            return Err(Error::invalid(
                "local files do not need a copy to be edited",
            ));
        }
        let mut open = self.inner.open.lock().await;
        if let Some(known) = open.get(file) {
            return Ok(known.path.clone());
        }
        let endpoint = self.inner.files.endpoint(&file.side).await?;
        let meta = cancellable(cancel, endpoint.stat(&file.path)).await?;
        if meta.kind != FileKind::File {
            return Err(Error::invalid(format!("not a file: {}", file.path)));
        }
        // One folder per file keeps the original name, which the editor uses to recognise the type.
        let dir = self.inner.root.join(portopus_core::new_id());
        let path = dir.join(local_name(endpoint.style().file_name(&file.path)));
        let made = dir.clone();
        blocking(move || Ok(std::fs::create_dir(made)?)).await?;
        let started = self.start(file, &endpoint, &dir, &path, cancel).await;
        match started {
            Ok(started) => {
                open.insert(file.clone(), started);
                Ok(path)
            }
            Err(e) => {
                remove_dir(dir).await;
                Err(e)
            }
        }
    }

    async fn start(
        &self,
        file: &FileRef,
        endpoint: &Endpoint,
        dir: &Path,
        path: &Path,
        cancel: &CancellationToken,
    ) -> Result<Arc<Open>> {
        let reader = cancellable(cancel, endpoint.open_read(&file.path)).await?;
        let copied = copy(
            reader,
            &Endpoint::Local,
            &path_text(path),
            None,
            false,
            cancel,
        )
        .await?;
        let sha256 = copied.sha256.unwrap_or_default();
        let touched = Arc::new(Notify::new());
        let signal = touched.clone();
        let failed = |e: notify::Error| Error::new(ErrorCode::Io, format!("file watcher: {e}"));
        // Watches the folder, not the file: editors that save by renaming replace the file.
        let mut watcher = notify::recommended_watcher(move |_: notify::Result<notify::Event>| {
            signal.notify_one();
        })
        .map_err(failed)?;
        watcher
            .watch(dir, RecursiveMode::NonRecursive)
            .map_err(failed)?;
        let stop = CancellationToken::new();
        let opened = Arc::new(Open {
            file: file.clone(),
            dir: dir.to_owned(),
            path: path.to_owned(),
            baseline: tokio::sync::Mutex::new(Baseline {
                remote: FileVersion {
                    size: copied.source.size,
                    modified: copied.source.modified,
                    sha256: sha256.clone(),
                },
                sent: sha256,
                refused: None,
            }),
            _watcher: watcher,
            _stop: stop.clone().drop_guard(),
        });
        tokio::spawn(watch(
            Arc::downgrade(&self.inner),
            Arc::downgrade(&opened),
            touched,
            stop,
        ));
        Ok(opened)
    }

    /// Uploads now whatever is saved. `overwrite` writes even if the file changed on the server: it
    /// is the user's answer to `RemoteChanged`.
    pub async fn upload(&self, file: &FileRef, overwrite: bool) -> Result<()> {
        let open = self.inner.open.lock().await.get(file).cloned();
        let open = open.ok_or_else(|| Error::not_found("external edit"))?;
        self.inner.send(&open, overwrite).await.map(drop)
    }

    /// Ends the edit: uploads what is pending and deletes the local copy. If the upload fails, the
    /// copy is kept and the error returned.
    pub async fn close(&self, file: &FileRef) -> Result<()> {
        let open = self.inner.open.lock().await.get(file).cloned();
        let Some(open) = open else {
            return Ok(());
        };
        self.inner.send(&open, false).await?;
        self.inner.open.lock().await.remove(file);
        let dir = open.dir.clone();
        drop(open);
        remove_dir(dir).await;
        Ok(())
    }

    /// Uploads what is pending and deletes the temporaries. Returns the local files kept because
    /// their change could not be uploaded.
    pub async fn shutdown(&self) -> Vec<PathBuf> {
        let open: Vec<_> = self.inner.open.lock().await.drain().collect();
        let mut kept = Vec::new();
        for (_, open) in open {
            if self.inner.send(&open, false).await.is_err() {
                kept.push(open.path.clone());
                continue;
            }
            let dir = open.dir.clone();
            drop(open);
            remove_dir(dir).await;
        }
        if kept.is_empty() {
            // On Windows, an open file would prevent deleting the folder.
            drop(lock(&self.inner.lock).take());
            remove_dir(self.inner.root.clone()).await;
        }
        kept
    }
}

/// Waits for the editor to finish writing, then uploads.
async fn watch(
    inner: Weak<Inner>,
    open: Weak<Open>,
    touched: Arc<Notify>,
    stop: CancellationToken,
) {
    loop {
        tokio::select! {
            () = stop.cancelled() => return,
            () = touched.notified() => {}
        }
        while tokio::time::timeout(DEBOUNCE, touched.notified())
            .await
            .is_ok()
        {}
        let (Some(inner), Some(open)) = (inner.upgrade(), open.upgrade()) else {
            return;
        };
        // The result has already been published as an event.
        let _ = inner.send(&open, false).await;
    }
}

impl Inner {
    /// Uploads if the local content changed. Returns whether there was an upload.
    async fn send(&self, open: &Open, overwrite: bool) -> Result<bool> {
        let mut baseline = open.baseline.lock().await;
        let Some(local) = hash_file(&open.path).await? else {
            // Deleted, or in the middle of a rename: another event will come.
            return Ok(false);
        };
        if local == baseline.sent && !overwrite {
            mark_unsent(&open.dir, false).await;
            baseline.refused = None;
            return Ok(false);
        }
        mark_unsent(&open.dir, true).await;
        let expected = (!overwrite).then(|| baseline.remote.clone());
        let sent = self.transfer(open, expected.as_ref()).await;
        let (status, message) = match &sent {
            Ok(version) => {
                baseline.remote = version.clone();
                baseline.sent = version.sha256.clone();
                baseline.refused = None;
                mark_unsent(&open.dir, false).await;
                (ExternalEditStatus::Uploaded, None)
            }
            Err(e) => {
                let repeated = baseline.refused.replace(local.clone()) == Some(local);
                if repeated {
                    return Err(e.clone());
                }
                let status = match e.code {
                    ErrorCode::RemoteChanged => ExternalEditStatus::RemoteChanged,
                    _ => ExternalEditStatus::Failed,
                };
                (status, Some(e.message.clone()))
            }
        };
        let _ = self.events.send(ExternalEditEvent {
            file: open.file.clone(),
            status,
            message,
        });
        sent.map(|_| true)
    }

    async fn transfer(&self, open: &Open, expected: Option<&FileVersion>) -> Result<FileVersion> {
        let endpoint = self.files.endpoint(&open.file.side).await?;
        let reader = Endpoint::Local.open_read(&path_text(&open.path)).await?;
        let never = CancellationToken::new();
        let path = &open.file.path;
        let copied = copy(reader, &endpoint, path, expected, true, &never).await?;
        let now = endpoint.stat(path).await?;
        Ok(FileVersion {
            size: copied.source.size,
            modified: now.modified,
            sha256: copied.sha256.unwrap_or_default(),
        })
    }
}

async fn copy(
    reader: crate::endpoint::Reader,
    target: &Endpoint,
    path: &str,
    expected: Option<&FileVersion>,
    replace: bool,
    cancel: &CancellationToken,
) -> Result<Copied> {
    let (partials, counters, file) = (
        Partials::default(),
        Counters::default(),
        AtomicU64::default(),
    );
    let job = CopyJob {
        reader,
        source_key: &portopus_core::new_id(),
        target,
        path,
        replace,
        resume: false,
        keep_time: false,
        mode: None,
        hash: true,
        expected,
        durable: replace,
        budget: &budget(),
        partials: &partials,
        progress: Progress {
            file: &file,
            task: &counters,
        },
        cancel,
    };
    let result = job.run().await;
    if result.is_err() {
        discard(target, &partials).await;
    }
    result
}

/// Hash of the local file; `None` if it does not exist. On Windows the editor may keep it locked
/// for a moment while saving.
async fn hash_file(path: &Path) -> Result<Option<String>> {
    use sha2::{Digest, Sha256};
    let mut attempt = 0;
    loop {
        let path = path.to_owned();
        let result = blocking(move || {
            let mut file = match File::open(&path) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.into()),
            };
            let mut hasher = Sha256::new();
            let mut buf = vec![0; 256 * 1024];
            loop {
                match std::io::Read::read(&mut file, &mut buf)? {
                    0 => return Ok(Some(crate::copy::hex(&hasher.finalize()))),
                    n => hasher.update(&buf[..n]),
                }
            }
        })
        .await;
        if result.is_ok() || attempt == 5 {
            return result;
        }
        attempt += 1;
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

async fn mark_unsent(dir: &Path, unsent: bool) {
    let marker = dir.join(UNSENT);
    let done = blocking(move || {
        match (unsent, marker.exists()) {
            (true, false) => drop(File::create(marker)?),
            (false, true) => std::fs::remove_file(marker)?,
            _ => {}
        }
        Ok(())
    })
    .await;
    if let Err(e) = done {
        tracing::warn!(code = ?e.code, "could not update the pending edit marker");
    }
}

async fn remove_dir(dir: PathBuf) {
    // An antivirus or the editor itself may hold the file for a moment.
    for wait in [0, 100, 500] {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        let target = dir.clone();
        let removed = blocking(move || Ok(std::fs::remove_dir_all(target)?)).await;
        match removed {
            Err(e) if e.code != ErrorCode::NotFound => {}
            _ => return,
        }
    }
    tracing::warn!("a temporary edit folder could not be removed; it will be on the next start");
}

fn remove_stale(base: &Path) {
    let Ok(items) = std::fs::read_dir(base) else {
        return;
    };
    for item in items.flatten() {
        let name = item.file_name();
        let name = name.to_string_lossy();
        let is_session = (name.starts_with(PREFIX) || name.starts_with(OLD_PREFIX))
            && item.file_type().is_ok_and(|t| t.is_dir());
        if !is_session {
            continue;
        }
        let root = item.path();
        // Without the lock file, the session may be starting right now in another instance.
        let free = File::open(root.join(LOCK_FILE)).is_ok_and(|f| f.try_lock().is_ok());
        if !free {
            continue;
        }
        let Ok(edits) = std::fs::read_dir(&root) else {
            continue;
        };
        let mut pending = false;
        for edit in edits.flatten() {
            if edit.path().join(UNSENT).exists() {
                pending = true;
            } else if edit.file_type().is_ok_and(|t| t.is_dir()) {
                let _ = std::fs::remove_dir_all(edit.path());
            }
        }
        if !pending {
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_sessions_keep_unsent_edits() {
        let base = tempfile::tempdir().unwrap();
        let session = |name: &str| {
            let root = base.path().join(name);
            std::fs::create_dir_all(root.join("x")).unwrap();
            std::fs::write(root.join("x/a.txt"), "contént").unwrap();
            std::fs::write(root.join(LOCK_FILE), "").unwrap();
            root
        };
        let (stale, unsent, live) = (
            session("portopus-edit-a"),
            session("hostdeck-edit-b"),
            session("portopus-edit-c"),
        );
        let old = session("hostdeck-edit-d");
        std::fs::write(unsent.join("x").join(UNSENT), "").unwrap();
        let held = File::open(live.join(LOCK_FILE)).unwrap();
        held.try_lock().unwrap();
        let other = base.path().join("other");
        std::fs::create_dir(&other).unwrap();
        remove_stale(base.path());
        assert!(!stale.exists() && !old.exists());
        assert!(unsent.join("x/a.txt").exists());
        assert!(live.join("x/a.txt").exists());
        assert!(other.exists());
    }
}
