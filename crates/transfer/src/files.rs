//! File operations for the UI, the same for the local disk and for hosts.
use crate::endpoint::{Endpoint, Listed, META_PARALLEL, exists_error, is_connection};
use crate::names::Style;
use crate::sftp::{Lease, Pool, RemoteProvider, spawned};
use crate::text;
use futures::stream::{FuturesUnordered, StreamExt};
use hostdeck_core::files::{
    DirListing, FileEntry, FileKind, FileRef, FileSide, FileVersion, TextFile,
};
use hostdeck_core::{Error, ErrorCode, Result};
use std::cmp::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Access to local and remote files. Cloning is cheap; clones share the SFTP sessions.
#[derive(Clone)]
pub struct Files {
    pub(crate) pool: Arc<Pool>,
}

/// Endpoint reserved for a transfer.
pub(crate) struct Leased {
    pub endpoint: Endpoint,
    _lease: Option<Lease>,
}

pub(crate) async fn cancellable<T>(
    cancel: &CancellationToken,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Error::cancelled()),
        out = work => out,
    }
}

pub(crate) fn style_of(side: &FileSide) -> Style {
    match side {
        FileSide::Local => Style::LOCAL,
        FileSide::Remote { .. } => Style::Posix,
    }
}

impl Files {
    pub fn new(provider: Arc<dyn RemoteProvider>) -> Self {
        Self {
            pool: Arc::new(Pool::new(provider)),
        }
    }

    /// Forgets the host's sessions. Call on disconnect, to release the SSH connection.
    pub fn close_host(&self, host_id: &str) {
        self.pool.forget(host_id);
    }

    pub(crate) async fn endpoint(&self, side: &FileSide) -> Result<Endpoint> {
        Ok(match side {
            FileSide::Local => Endpoint::Local,
            FileSide::Remote { host_id } => self.pool.browse(host_id).await?,
        })
    }

    pub(crate) async fn lease(&self, side: &FileSide) -> Result<Leased> {
        Ok(match side {
            FileSide::Local => Leased {
                endpoint: Endpoint::Local,
                _lease: None,
            },
            FileSide::Remote { host_id } => {
                let (endpoint, _lease) = self.pool.transfer(host_id).await?;
                Leased { endpoint, _lease }
            }
        })
    }

    /// Repeats a read if the stored session had dropped unnoticed.
    async fn reading<T, F: Future<Output = Result<T>>>(
        &self,
        side: &FileSide,
        work: impl Fn(Endpoint) -> F,
    ) -> Result<T> {
        let endpoint = self.endpoint(side).await?;
        match work(endpoint).await {
            Err(e) if e.code == ErrorCode::Network => work(self.endpoint(side).await?).await,
            other => other,
        }
    }

    /// An empty path opens the initial folder. On local Windows, "/" lists the drives.
    pub async fn list(&self, dir: &FileRef) -> Result<DirListing> {
        #[cfg(windows)]
        if dir.side == FileSide::Local && dir.path == "/" {
            return Ok(DirListing {
                path: "/".into(),
                parent: None,
                entries: crate::endpoint::list_drives().await,
            });
        }
        self.reading(&dir.side, |endpoint| async move {
            let path = match (&endpoint, dir.path.is_empty()) {
                (Endpoint::Local, true) => local_home()?,
                (Endpoint::Remote(_) | Endpoint::Ftp(_), true) => ".".to_owned(),
                _ => dir.path.clone(),
            };
            let path = endpoint.realpath(&path).await?;
            let mut entries: Vec<FileEntry> = endpoint
                .list(&path)
                .await?
                .into_iter()
                .map(|l| l.entry)
                .collect();
            entries.sort_by(by_kind_and_name);
            Ok(DirListing {
                parent: endpoint.style().parent(&path),
                path,
                entries,
            })
        })
        .await
    }

    pub async fn stat(&self, target: &FileRef) -> Result<FileEntry> {
        self.reading(&target.side, |endpoint| async move {
            endpoint.entry(&target.path).await
        })
        .await
    }

    pub async fn create_dir(&self, target: &FileRef) -> Result<()> {
        style_of(&target.side).check_target(&target.path)?;
        self.endpoint(&target.side).await?.mkdir(&target.path).await
    }

    pub async fn create_file(&self, target: &FileRef) -> Result<()> {
        style_of(&target.side).check_target(&target.path)?;
        let endpoint = self.endpoint(&target.side).await?;
        let writer = endpoint.create_new(&target.path, false).await?;
        writer.finish(Default::default(), false).await
    }

    /// Does not replace: fails with `AlreadyExists` if `to_path` exists.
    pub async fn rename(&self, from: &FileRef, to_path: &str) -> Result<()> {
        style_of(&from.side).check_target(to_path)?;
        style_of(&from.side).check_target(&from.path)?;
        let endpoint = self.endpoint(&from.side).await?;
        endpoint.rename_new(&from.path, to_path).await
    }

    /// Deletes files and whole folders. Symlinks are removed, never followed.
    pub async fn delete(&self, targets: &[FileRef], cancel: &CancellationToken) -> Result<()> {
        for target in targets {
            style_of(&target.side).check_target(&target.path)?;
        }
        cancellable(cancel, async {
            for target in targets {
                let endpoint = self.endpoint(&target.side).await?;
                delete_tree(&endpoint, &target.path).await?;
            }
            Ok(())
        })
        .await
    }

    /// In recursive mode, folders gain execute wherever there is read; otherwise applying 644 to a
    /// tree would make it inaccessible. Inner symlinks are ignored.
    pub async fn chmod(
        &self,
        target: &FileRef,
        mode: u32,
        recursive: bool,
        cancel: &CancellationToken,
    ) -> Result<()> {
        if mode > 0o7777 {
            return Err(Error::invalid("invalid permission bits"));
        }
        if cfg!(windows) && target.side == FileSide::Local {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "Windows files have no POSIX permissions",
            ));
        }
        cancellable(cancel, async {
            let endpoint = self.endpoint(&target.side).await?;
            let meta = endpoint.stat(&target.path).await?;
            if recursive && meta.kind == FileKind::Dir {
                return chmod_tree(&endpoint, &target.path, meta.mode, mode).await;
            }
            set_mode(&endpoint, &target.path, mode).await
        })
        .await
    }

    /// Searches for `text` in names, case-insensitively, in the whole tree. Folders without
    /// permission are skipped and symlinks are not followed. `on_found` receives batches.
    pub async fn search(
        &self,
        dir: &FileRef,
        text: &str,
        cancel: &CancellationToken,
        mut on_found: impl FnMut(Vec<FileEntry>) + Send,
    ) -> Result<()> {
        let text = text.trim().to_lowercase();
        if text.is_empty() {
            return Err(Error::invalid("empty search text"));
        }
        cancellable(cancel, async {
            let endpoint = self.endpoint(&dir.side).await?;
            let root = match (&endpoint, dir.path.is_empty()) {
                (Endpoint::Local, true) => local_home()?,
                (Endpoint::Remote(_) | Endpoint::Ftp(_), true) => ".".to_owned(),
                _ => dir.path.clone(),
            };
            let root = endpoint.realpath(&root).await?;
            let mut batch = Vec::new();
            let mut sent = Instant::now();
            let mut first = true;
            let mut queue = vec![root];
            let mut running = FuturesUnordered::new();
            loop {
                while running.len() < META_PARALLEL / 2
                    && let Some(dir) = queue.pop()
                {
                    let endpoint = &endpoint;
                    running.push(async move { endpoint.list(&dir).await });
                }
                let Some(listed) = running.next().await else {
                    break;
                };
                match listed {
                    Ok(items) => {
                        for Listed { entry, .. } in items {
                            if entry.kind == FileKind::Dir {
                                queue.push(entry.path.clone());
                            }
                            if entry.name.to_lowercase().contains(&text) {
                                batch.push(entry);
                            }
                        }
                    }
                    Err(e) if first || is_connection(&e) => return Err(e),
                    Err(_) => {}
                }
                first = false;
                if batch.len() >= 200
                    || (!batch.is_empty() && sent.elapsed() > Duration::from_millis(100))
                {
                    on_found(std::mem::take(&mut batch));
                    sent = Instant::now();
                }
            }
            if !batch.is_empty() {
                on_found(batch);
            }
            Ok(())
        })
        .await
    }

    /// Refuses binaries, encodings other than UTF-8 and files above `MAX_TEXT_BYTES` with
    /// `Unsupported`; the reason goes in `detail`.
    pub async fn read_text(&self, target: &FileRef) -> Result<TextFile> {
        self.reading(&target.side, |endpoint| async move {
            text::read(&endpoint, &target.path).await
        })
        .await
    }

    /// Fails with `RemoteChanged` if the file is no longer the `expected` version; `None` forces
    /// it.
    pub async fn write_text(
        &self,
        target: &FileRef,
        content: String,
        expected: Option<&FileVersion>,
    ) -> Result<FileVersion> {
        style_of(&target.side).check_target(&target.path)?;
        let endpoint = self.endpoint(&target.side).await?;
        let (path, expected) = (target.path.clone(), expected.cloned());
        // Runs to the end even if the window closes halfway.
        spawned(async move { text::write(&endpoint, &path, content, expected.as_ref()).await })
            .await
    }
}

fn local_home() -> Result<String> {
    std::env::home_dir()
        .map(|p| crate::endpoint::path_text(&p))
        .filter(|p| !p.is_empty())
        .ok_or_else(|| Error::not_found("home folder"))
}

fn by_kind_and_name(a: &FileEntry, b: &FileEntry) -> Ordering {
    let is_dir = |e: &FileEntry| e.kind == FileKind::Dir || e.target_is_dir;
    is_dir(b)
        .cmp(&is_dir(a))
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        .then_with(|| a.name.cmp(&b.name))
}

/// Deletes depth-first, with several requests in parallel.
pub(crate) async fn delete_tree(endpoint: &Endpoint, root: &str) -> Result<()> {
    if endpoint.lstat(root).await?.kind != FileKind::Dir {
        return endpoint.remove_file(root).await;
    }
    let mut dirs = vec![root.to_owned()];
    let mut next = 0;
    // Files first, folder by folder; the empty folders go afterwards, deepest first.
    while next < dirs.len() {
        let batch: Vec<String> = dirs[next..].iter().take(META_PARALLEL).cloned().collect();
        next += batch.len();
        let listed =
            futures::future::try_join_all(batch.iter().map(|dir| endpoint.list_everything(dir)))
                .await?;
        let mut files = Vec::new();
        for item in listed.into_iter().flatten() {
            if item.entry.kind == FileKind::Dir {
                dirs.push(item.entry.path);
            } else {
                files.push(item.entry.path);
            }
        }
        each(
            files,
            |path| async move { endpoint.remove_file(&path).await },
        )
        .await?;
    }
    let style = endpoint.style();
    let depth = |p: &String| p.chars().filter(|c| *c == '/' || *c == '\\').count();
    let mut levels: Vec<(usize, String)> = dirs.into_iter().map(|d| (depth(&d), d)).collect();
    levels.sort_by_key(|level| std::cmp::Reverse(level.0));
    debug_assert!(levels.iter().all(|(_, d)| !style.is_root(d)));
    for level in levels.chunk_by(|a, b| a.0 == b.0) {
        let dirs = level.iter().map(|(_, d)| d.clone()).collect();
        each(dirs, |path| async move { endpoint.remove_dir(&path).await }).await?;
    }
    Ok(())
}

pub(crate) async fn each<F: Future<Output = Result<()>>>(
    paths: Vec<String>,
    work: impl Fn(String) -> F,
) -> Result<()> {
    let mut running = futures::stream::iter(paths.into_iter().map(work)).buffer_unordered(16);
    while let Some(done) = running.next().await {
        match done {
            Err(e) if e.code != ErrorCode::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

async fn set_mode(endpoint: &Endpoint, path: &str, mode: u32) -> Result<()> {
    let attrs = crate::endpoint::Attrs {
        mode: Some(mode),
        ..Default::default()
    };
    endpoint.set_attrs(path, attrs).await
}

async fn chmod_tree(endpoint: &Endpoint, root: &str, now: Option<u32>, mode: u32) -> Result<()> {
    let dir_mode = mode | ((mode & 0o444) >> 2);
    let mut dirs = vec![(root.to_owned(), now)];
    let mut next = 0;
    while next < dirs.len() {
        let (dir, now) = dirs[next].clone();
        next += 1;
        // Only the owner needs access to apply it; the final mode comes after the children.
        if let Some(now) = now
            && now & 0o700 != 0o700
        {
            set_mode(endpoint, &dir, now | 0o700).await?;
        }
        let mut files = Vec::new();
        for item in endpoint.list(&dir).await? {
            match item.entry.kind {
                FileKind::Dir => dirs.push((item.entry.path, item.entry.mode)),
                FileKind::Symlink => {}
                _ => files.push(item.entry.path),
            }
        }
        each(files, |path| async move {
            set_mode(endpoint, &path, mode).await
        })
        .await?;
    }
    for (dir, _) in dirs.iter().rev() {
        set_mode(endpoint, dir, dir_mode).await?;
    }
    Ok(())
}

/// Free name in the same folder: "a.txt" -> "a (2).txt".
pub(crate) async fn free_name(endpoint: &Endpoint, path: &str) -> Result<String> {
    let style = endpoint.style();
    let dir = style.parent(path).unwrap_or_default();
    let name = style.file_name(path);
    for n in 2..10_000 {
        let candidate = style.join(&dir, &crate::names::numbered(name, n));
        if endpoint.try_lstat(&candidate).await?.is_none() {
            return Ok(candidate);
        }
    }
    Err(exists_error(path))
}
