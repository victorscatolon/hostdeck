//! The same file operations over the local disk and over an SFTP session.
use crate::ftp::{Download, FtpClient, Upload};
use crate::names::{self, Style, is_plain_name};
use crate::sftp::{Handle, SftpClient, lock, spawned};
use futures::future::BoxFuture;
use futures::stream::{FuturesUnordered, StreamExt};
use hostdeck_core::files::{FileEntry, FileKind};
use hostdeck_core::{Error, ErrorCode, Result};
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use std::collections::HashMap;
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Concurrent requests in metadata operations.
pub(crate) const META_PARALLEL: usize = 16;
/// Beyond this the listing is refused, so that a hostile server cannot exhaust memory.
const MAX_ENTRIES: usize = 1_000_000;

#[derive(Clone)]
pub(crate) enum Endpoint {
    Local,
    Remote(Arc<SftpClient>),
    Ftp(Arc<FtpClient>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Meta {
    pub kind: FileKind,
    pub size: u64,
    pub modified: Option<u64>,
    pub mode: Option<u32>,
    pub owner: Option<(u32, u32)>,
}

/// Folder item. For symlinks, size, date and mode are those of the target.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    pub entry: FileEntry,
    pub target: Option<FileKind>,
}

impl Listed {
    /// Type after following the link; `None` if the link is broken.
    pub fn resolved(&self) -> Option<FileKind> {
        match self.entry.kind {
            FileKind::Symlink => self.target,
            kind => Some(kind),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Attrs {
    pub mode: Option<u32>,
    /// Milliseconds since 1970.
    pub modified: Option<u64>,
    pub owner: Option<(u32, u32)>,
}

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| Error::internal(format!("file task failed: {e}")))?
}

pub(crate) fn local_path(path: &str) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_vec(names::encode(path)))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(path)
    }
}

pub(crate) fn path_text(path: &Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        names::decode(path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    {
        path.to_string_lossy().into_owned()
    }
}

/// System error with the path, which the system message lacks.
fn at(path: &str) -> impl Fn(io::Error) -> Error + '_ {
    move |e| {
        let mut err = Error::from(e);
        err.message = format!("{}: {path}", err.message);
        err
    }
}

pub(crate) fn exists_error(path: &str) -> Error {
    Error::new(ErrorCode::AlreadyExists, format!("already exists: {path}"))
}

fn millis(time: io::Result<SystemTime>) -> Option<u64> {
    let since = time.ok()?.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(since.as_millis()).ok()
}

fn local_meta(m: &Metadata) -> Meta {
    let t = m.file_type();
    let kind = if t.is_symlink() {
        FileKind::Symlink
    } else if t.is_dir() {
        FileKind::Dir
    } else if t.is_file() {
        FileKind::File
    } else {
        FileKind::Other
    };
    #[cfg(unix)]
    let (mode, owner) = {
        use std::os::unix::fs::MetadataExt;
        (Some(m.mode() & 0o7777), Some((m.uid(), m.gid())))
    };
    #[cfg(not(unix))]
    let (mode, owner) = (None, None);
    Meta {
        kind,
        size: m.len(),
        modified: millis(m.modified()),
        mode,
        owner,
    }
}

fn remote_meta(a: &FileAttributes) -> Meta {
    let kind = match a.permissions.map(|p| p & 0o170_000) {
        Some(0o040_000) => FileKind::Dir,
        Some(0o120_000) => FileKind::Symlink,
        // Server that does not report the type: assume a regular file.
        Some(0o100_000 | 0) | None => FileKind::File,
        Some(_) => FileKind::Other,
    };
    Meta {
        kind,
        size: a.size.unwrap_or(0),
        modified: a.mtime.map(|s| u64::from(s) * 1000),
        mode: a.permissions.map(|p| p & 0o7777),
        owner: a.uid.zip(a.gid),
    }
}

fn seconds(ms: u64) -> u32 {
    u32::try_from(ms / 1000).unwrap_or(u32::MAX)
}

/// Owner and group only appear in `longname`: "-rw-r--r--    1 deck     deck  ...".
fn longname_owner(longname: &str) -> (Option<String>, Option<String>) {
    let mut cols = longname.split_whitespace();
    let looks_like_ls = cols.next().is_some_and(|c| c.len() >= 10)
        && cols.next().is_some_and(|c| c.parse::<u64>().is_ok());
    if !looks_like_ls {
        return (None, None);
    }
    (
        cols.next().map(str::to_owned),
        cols.next().map(str::to_owned),
    )
}

#[cfg(unix)]
fn owner_names(
    owner: Option<(u32, u32)>,
    cache: &mut HashMap<(bool, u32), String>,
) -> (Option<String>, Option<String>) {
    use nix::unistd::{Gid, Group, Uid, User};
    let Some((uid, gid)) = owner else {
        return (None, None);
    };
    let user = cache.entry((true, uid)).or_insert_with(|| {
        let user = User::from_uid(Uid::from_raw(uid)).ok().flatten();
        user.map_or_else(|| uid.to_string(), |u| u.name)
    });
    let user = user.clone();
    let group = cache.entry((false, gid)).or_insert_with(|| {
        let group = Group::from_gid(Gid::from_raw(gid)).ok().flatten();
        group.map_or_else(|| gid.to_string(), |g| g.name)
    });
    (Some(user), Some(group.clone()))
}

#[cfg(not(unix))]
fn owner_names(
    _: Option<(u32, u32)>,
    _: &mut HashMap<(bool, u32), String>,
) -> (Option<String>, Option<String>) {
    (None, None)
}

#[cfg(windows)]
fn hidden(name: &str, meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    name.starts_with('.') || meta.file_attributes() & 0x2 != 0
}
#[cfg(not(windows))]
fn hidden(name: &str, _: &Metadata) -> bool {
    name.starts_with('.')
}

fn local_entry(
    path: &Path,
    name: String,
    cache: &mut HashMap<(bool, u32), String>,
) -> io::Result<Listed> {
    let own = std::fs::symlink_metadata(path)?;
    let mut meta = local_meta(&own);
    let kind = meta.kind;
    let mut target = None;
    if kind == FileKind::Symlink
        && let Ok(m) = std::fs::metadata(path)
    {
        meta = local_meta(&m);
        target = Some(meta.kind);
    }
    let (owner, group) = owner_names(meta.owner, cache);
    Ok(Listed {
        entry: FileEntry {
            hidden: hidden(&name, &own),
            name,
            path: path_text(path),
            kind,
            target_is_dir: target == Some(FileKind::Dir),
            size: meta.size,
            modified: meta.modified,
            mode: meta.mode,
            owner,
            group,
        },
        target,
    })
}

fn local_list(dir: &str) -> Result<Vec<Listed>> {
    let mut cache = HashMap::new();
    let mut out = Vec::new();
    for item in std::fs::read_dir(local_path(dir)).map_err(at(dir))? {
        let item = item.map_err(at(dir))?;
        let name = path_text(Path::new(&item.file_name()));
        match local_entry(&item.path(), name, &mut cache) {
            Ok(entry) => out.push(entry),
            // Deleted between the listing and reading its attributes.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(at(dir)(e)),
        }
    }
    Ok(out)
}

#[cfg(windows)]
pub(crate) async fn list_drives() -> Vec<FileEntry> {
    // A disconnected network drive can take minutes; it is left out.
    let probe = |letter: u8| async move {
        let path = format!("{}:\\", letter as char);
        let test = path.clone();
        let found = tokio::task::spawn_blocking(move || std::fs::metadata(test).is_ok());
        let found = tokio::time::timeout(Duration::from_secs(2), found).await;
        matches!(found, Ok(Ok(true))).then(|| FileEntry {
            name: path[..2].to_owned(),
            path,
            kind: FileKind::Dir,
            target_is_dir: false,
            size: 0,
            modified: None,
            mode: None,
            owner: None,
            group: None,
            hidden: false,
        })
    };
    let drives = futures::future::join_all((b'A'..=b'Z').map(probe)).await;
    drives.into_iter().flatten().collect()
}

impl Endpoint {
    pub fn style(&self) -> Style {
        match self {
            Self::Local => Style::LOCAL,
            Self::Remote(_) | Self::Ftp(_) => Style::Posix,
        }
    }

    /// Key for comparing names. Windows and macOS are case-insensitive.
    pub fn key(&self, name: &str) -> String {
        match self {
            Self::Local if cfg!(any(windows, target_os = "macos")) => name.to_lowercase(),
            _ => name.to_owned(),
        }
    }

    pub async fn lstat(&self, path: &str) -> Result<Meta> {
        match self {
            Self::Local => {
                let p = path.to_owned();
                blocking(move || {
                    let m = std::fs::symlink_metadata(local_path(&p)).map_err(at(&p))?;
                    Ok(local_meta(&m))
                })
                .await
            }
            Self::Remote(c) => match c.raw.lstat(names::encode(path)).await {
                Ok(a) => Ok(remote_meta(&a.attrs)),
                Err(e) => Err(c.error(e, path)),
            },
            Self::Ftp(c) => c.lstat(path).await,
        }
    }

    pub async fn stat(&self, path: &str) -> Result<Meta> {
        match self {
            Self::Local => {
                let p = path.to_owned();
                blocking(move || {
                    let m = std::fs::metadata(local_path(&p)).map_err(at(&p))?;
                    Ok(local_meta(&m))
                })
                .await
            }
            Self::Remote(c) => match c.raw.stat(names::encode(path)).await {
                Ok(a) => Ok(remote_meta(&a.attrs)),
                Err(e) => Err(c.error(e, path)),
            },
            Self::Ftp(c) => c.stat(path).await,
        }
    }

    pub async fn try_lstat(&self, path: &str) -> Result<Option<Meta>> {
        found(self.lstat(path).await)
    }

    pub async fn entry(&self, path: &str) -> Result<FileEntry> {
        let name = self.style().file_name(path).to_owned();
        match self {
            Self::Local => {
                let p = path.to_owned();
                blocking(move || {
                    let listed = local_entry(&local_path(&p), name, &mut HashMap::new());
                    Ok(listed.map_err(at(&p))?.entry)
                })
                .await
            }
            Self::Remote(_) | Self::Ftp(_) => {
                let own = self.lstat(path).await?;
                let target = match own.kind {
                    FileKind::Symlink => found(self.stat(path).await)?,
                    _ => None,
                };
                let shown = target.unwrap_or(own);
                Ok(FileEntry {
                    hidden: name.starts_with('.'),
                    name,
                    path: path.to_owned(),
                    kind: own.kind,
                    target_is_dir: target.is_some_and(|t| t.kind == FileKind::Dir),
                    size: shown.size,
                    modified: shown.modified,
                    mode: shown.mode,
                    owner: shown.owner.map(|o| o.0.to_string()),
                    group: shown.owner.map(|o| o.1.to_string()),
                })
            }
        }
    }

    /// Absolute path. On Windows links are not resolved, so as not to expose the `\\?\` prefix.
    pub async fn realpath(&self, path: &str) -> Result<String> {
        match self {
            Self::Local => {
                let mut p = path.to_owned();
                if cfg!(windows) && p.len() == 2 && p.ends_with(':') {
                    p.push('\\');
                }
                blocking(move || {
                    let full = if cfg!(windows) {
                        std::path::absolute(local_path(&p))
                    } else {
                        std::fs::canonicalize(local_path(&p))
                    };
                    Ok(path_text(&full.map_err(at(&p))?))
                })
                .await
            }
            Self::Remote(c) => {
                let name = c.raw.realpath(names::encode(path)).await;
                let name = name.map_err(|e| c.error(e, path))?;
                let file = name.files.first().ok_or_else(|| Error::not_found(path))?;
                Ok(names::decode(file.filename.as_bytes()))
            }
            Self::Ftp(c) => Ok(c.absolute(path)),
        }
    }

    /// Final target of a symlink, to write to the file it points to rather than replace the link.
    pub async fn follow(&self, path: &str) -> Result<String> {
        if let (Self::Local, true) = (self, cfg!(windows)) {
            let p = path.to_owned();
            return blocking(move || {
                let full = std::fs::canonicalize(local_path(&p)).map_err(at(&p))?;
                Ok(path_text(&full))
            })
            .await;
        }
        if let Self::Ftp(client) = self {
            return client.follow(path).await;
        }
        self.realpath(path).await
    }

    pub async fn list(&self, dir: &str) -> Result<Vec<Listed>> {
        let client = match self {
            Self::Ftp(client) => {
                let items = client.list(dir).await?;
                return self
                    .resolve(items.into_iter().map(|i| i.listed).collect())
                    .await;
            }
            Self::Local => {
                let dir = dir.to_owned();
                return blocking(move || local_list(&dir)).await;
            }
            Self::Remote(client) => client,
        };
        let handle = client.open_dir(dir).await?;
        let mut out = Vec::new();
        let mut pending = FuturesUnordered::new();
        pending.push(client.raw.readdir(handle.id.clone()));
        let mut eof = false;
        while let Some(reply) = pending.next().await {
            match reply {
                Ok(name) => {
                    for file in name.files {
                        let name = names::decode(file.filename.as_bytes());
                        if !is_plain_name(&name) {
                            if name != "." && name != ".." {
                                tracing::warn!("server sent an invalid file name; ignored");
                            }
                            continue;
                        }
                        let meta = remote_meta(&file.attrs);
                        let (mut owner, mut group) = longname_owner(&file.longname);
                        if let Some((uid, gid)) = meta.owner {
                            owner = owner.or_else(|| Some(uid.to_string()));
                            group = group.or_else(|| Some(gid.to_string()));
                        }
                        out.push(Listed {
                            entry: FileEntry {
                                path: Style::Posix.join(dir, &name),
                                hidden: name.starts_with('.'),
                                name,
                                kind: meta.kind,
                                target_is_dir: false,
                                size: meta.size,
                                modified: meta.modified,
                                mode: meta.mode,
                                owner,
                                group,
                            },
                            target: None,
                        });
                    }
                    if out.len() > MAX_ENTRIES {
                        return Err(Error::new(
                            ErrorCode::Unsupported,
                            format!("folder has too many items: {dir}"),
                        ));
                    }
                    // Large folder: request the next batches ahead instead of waiting for them one
                    // by one.
                    while !eof && pending.len() < 4 {
                        pending.push(client.raw.readdir(handle.id.clone()));
                    }
                }
                Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => eof = true,
                Err(e) => return Err(client.error(e, dir)),
            }
        }
        drop(handle);
        self.resolve(out).await
    }

    /// For deleting: everything in the folder, without following links.
    pub async fn list_everything(&self, dir: &str) -> Result<Vec<Listed>> {
        match self {
            Self::Ftp(client) => {
                let items = client.list_everything(dir).await?;
                Ok(items.into_iter().map(|i| i.listed).collect())
            }
            _ => self.list(dir).await,
        }
    }

    /// Completes symlinks with the type, size and date of the target.
    async fn resolve(&self, mut out: Vec<Listed>) -> Result<Vec<Listed>> {
        let links: Vec<usize> = (0..out.len())
            .filter(|&i| out[i].entry.kind == FileKind::Symlink)
            .collect();
        let mut stats = futures::stream::iter(links.into_iter().map(|i| {
            let path = out[i].entry.path.clone();
            async move { (i, self.stat(&path).await) }
        }))
        .buffer_unordered(META_PARALLEL)
        .collect::<Vec<_>>()
        .await;
        for (i, meta) in stats.drain(..) {
            match meta {
                Ok(meta) => {
                    let item = &mut out[i];
                    item.target = Some(meta.kind);
                    item.entry.target_is_dir = meta.kind == FileKind::Dir;
                    item.entry.size = meta.size;
                    item.entry.modified = meta.modified;
                    item.entry.mode = meta.mode;
                }
                Err(e) if is_connection(&e) => return Err(e),
                Err(_) => {}
            }
        }
        Ok(out)
    }

    /// Some FTP servers list dates without seconds, or with only the day. Where that changes a
    /// decision, fetch the exact one.
    pub async fn exact_times(&self, items: Vec<&mut FileEntry>) -> Result<()> {
        let Self::Ftp(client) = self else {
            return Ok(());
        };
        if client.exact_times() {
            return Ok(());
        }
        let files = items.into_iter().filter(|e| e.kind != FileKind::Dir);
        let mut all: FuturesUnordered<_> = files
            .map(|entry| async move {
                let time = client.modified(&entry.path).await?;
                entry.modified = time.or(entry.modified);
                Ok::<_, Error>(())
            })
            .collect();
        while let Some(done) = all.next().await {
            done?;
        }
        Ok(())
    }

    /// Can an incomplete file be continued?
    pub fn can_resume(&self) -> bool {
        match self {
            Self::Ftp(client) => client.can_resume(),
            _ => true,
        }
    }

    pub async fn mkdir(&self, path: &str) -> Result<()> {
        let result = match self {
            Self::Local => {
                let p = path.to_owned();
                blocking(move || std::fs::create_dir(local_path(&p)).map_err(at(&p))).await
            }
            Self::Remote(c) => {
                let attrs = FileAttributes::empty();
                let made = c.raw.mkdir(names::encode(path), attrs).await;
                made.map(drop).map_err(|e| c.error(e, path))
            }
            Self::Ftp(c) => return c.mkdir(path).await,
        };
        // SFTP v3 does not say that the reason was that it already exists.
        match result {
            Err(e) if e.code == ErrorCode::Io && self.try_lstat(path).await?.is_some() => {
                Err(exists_error(path))
            }
            other => other,
        }
    }

    /// Creates the folder and any missing ones above it. Returns `false` if it already existed.
    pub async fn mkdir_all(&self, path: &str) -> Result<bool> {
        let mut missing = vec![path.to_owned()];
        while let Some(dir) = missing.last() {
            match self.mkdir(dir).await {
                Ok(()) => {
                    missing.pop();
                    if missing.is_empty() {
                        return Ok(true);
                    }
                }
                Err(e) if e.code == ErrorCode::AlreadyExists => {
                    if self.stat(dir).await?.kind != FileKind::Dir {
                        return Err(e);
                    }
                    missing.pop();
                }
                Err(e) if e.code == ErrorCode::NotFound => match self.style().parent(dir) {
                    Some(parent) if !self.style().is_root(&parent) => missing.push(parent),
                    _ => return Err(e),
                },
                Err(e) => return Err(e),
            }
        }
        Ok(false)
    }

    /// Removes a file or symlink (the link itself).
    pub async fn remove_file(&self, path: &str) -> Result<()> {
        match self {
            Self::Local => {
                let p = path.to_owned();
                blocking(move || {
                    let file = local_path(&p);
                    let removed = std::fs::remove_file(&file);
                    // On Windows, folder links and junctions are removed as folders.
                    if cfg!(windows)
                        && removed.is_err()
                        && std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_symlink())
                    {
                        return std::fs::remove_dir(&file).map_err(at(&p));
                    }
                    removed.map_err(at(&p))
                })
                .await
            }
            Self::Remote(c) => {
                let removed = c.raw.remove(names::encode(path)).await;
                removed.map(drop).map_err(|e| c.error(e, path))
            }
            Self::Ftp(c) => c.remove_file(path).await,
        }
    }

    /// Only removes an empty folder.
    pub async fn remove_dir(&self, path: &str) -> Result<()> {
        match self {
            Self::Local => {
                let p = path.to_owned();
                blocking(move || std::fs::remove_dir(local_path(&p)).map_err(at(&p))).await
            }
            Self::Remote(c) => {
                let removed = c.raw.rmdir(names::encode(path)).await;
                removed.map(drop).map_err(|e| c.error(e, path))
            }
            Self::Ftp(c) => c.remove_dir(path).await,
        }
    }

    /// Fails with `AlreadyExists` instead of replacing.
    pub async fn rename_new(&self, from: &str, to: &str) -> Result<()> {
        match self {
            Self::Local => {
                let (from, to) = (from.to_owned(), to.to_owned());
                blocking(move || local_rename_new(&from, &to)).await
            }
            Self::Remote(c) => {
                let done = c.raw.rename(names::encode(from), names::encode(to)).await;
                match done.map_err(|e| c.error(e, from)) {
                    Err(e) if e.code == ErrorCode::Io && self.try_lstat(to).await?.is_some() => {
                        Err(exists_error(to))
                    }
                    other => other.map(drop),
                }
            }
            Self::Ftp(c) => c.rename_new(from, to).await,
        }
    }

    /// Replaces `to`. The original content is never lost at any instant: either the swap is atomic,
    /// or the original is kept under another name until the new version is in place.
    pub async fn rename_replace(&self, from: &str, to: &str) -> Result<()> {
        let client = match self {
            Self::Local => {
                let (from, to) = (from.to_owned(), to.to_owned());
                return blocking(move || {
                    std::fs::rename(local_path(&from), local_path(&to)).map_err(at(&to))
                })
                .await;
            }
            // On Unix the swap is atomic. A server that refuses an existing destination uses the
            // backup.
            Self::Ftp(client) => {
                return match client.rename(from, to).await {
                    Err(e) if !is_connection(&e) => self.replace_with_backup(from, to).await,
                    other => other,
                };
            }
            Self::Remote(client) => client,
        };
        if client.posix_rename {
            let (old, new) = (names::encode(from), names::encode(to));
            return match client.raw.posix_rename(old, new).await {
                Ok(_) => Ok(()),
                Err(e) => Err(client.error(e, to)),
            };
        }
        self.replace_with_backup(from, to).await
    }

    async fn replace_with_backup(&self, from: &str, to: &str) -> Result<()> {
        if self.try_lstat(to).await?.is_none() {
            return self.rename_new(from, to).await;
        }
        let dir = self.style().parent(to).unwrap_or_default();
        let id = hostdeck_core::new_id();
        let backup = self
            .style()
            .join(&dir, &format!(".hostdeck-{}.bak", id.replace('-', "")));
        self.rename_new(to, &backup).await?;
        if let Err(e) = self.rename_new(from, to).await {
            return match self.rename_new(&backup, to).await {
                Ok(()) => Err(e),
                Err(_) => Err(e.with_detail(format!("original kept at {backup}"))),
            };
        }
        if let Err(e) = self.remove_file(&backup).await {
            tracing::warn!(code = ?e.code, "could not remove the backup of a replaced file");
        }
        Ok(())
    }

    pub async fn set_attrs(&self, path: &str, attrs: Attrs) -> Result<()> {
        match self {
            Self::Local => {
                let p = path.to_owned();
                blocking(move || {
                    let file = local_path(&p);
                    if let Some(ms) = attrs.modified {
                        let times = std::fs::FileTimes::new().set_modified(system_time(ms));
                        std::fs::set_times(&file, times).map_err(at(&p))?;
                    }
                    set_local_mode(&file, attrs.mode).map_err(at(&p))
                })
                .await
            }
            Self::Remote(c) => {
                let set = c.raw.setstat(names::encode(path), sftp_attrs(attrs)).await;
                set.map(drop).map_err(|e| c.error(e, path))
            }
            Self::Ftp(c) => c.set_attrs(path, attrs).await,
        }
    }

    pub async fn open_read(&self, path: &str) -> Result<Reader> {
        match self {
            Self::Local => {
                let p = path.to_owned();
                blocking(move || {
                    let file = File::open(local_path(&p)).map_err(at(&p))?;
                    Ok(Reader::Local(Arc::new(file), p))
                })
                .await
            }
            Self::Remote(c) => {
                let handle = c.open_file(path, OpenFlags::READ, None).await?;
                Ok(Reader::Remote(Arc::new(handle), path.to_owned()))
            }
            Self::Ftp(c) => Ok(Reader::Ftp(Arc::new(Download::new(c.clone(), path)))),
        }
    }

    /// Creates a file that does not exist yet; does not follow a symlink planted under the same
    /// name.
    pub async fn create_new(&self, path: &str, private: bool) -> Result<Writer> {
        let made = match self {
            Self::Local => {
                let p = path.to_owned();
                blocking(move || {
                    let mut options = OpenOptions::new();
                    options.read(true).write(true).create_new(true);
                    #[cfg(unix)]
                    if private {
                        use std::os::unix::fs::OpenOptionsExt;
                        options.mode(0o600);
                    }
                    let file = options.open(local_path(&p)).map_err(at(&p))?;
                    Ok(Writer::Local(Arc::new(file), p))
                })
                .await
            }
            Self::Remote(c) => {
                let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
                let handle = c.open_file(path, flags, private.then_some(0o600)).await;
                handle.map(|h| Writer::Remote(Arc::new(h), path.to_owned()))
            }
            Self::Ftp(c) => return Ok(Writer::Ftp(Upload::create(c, path, true).await?)),
        };
        match made {
            Err(e) if e.code == ErrorCode::Io && self.try_lstat(path).await?.is_some() => {
                Err(exists_error(path))
            }
            other => other,
        }
    }

    /// Opens an existing file for writing, truncating it or not.
    pub async fn open_write(&self, path: &str, truncate: bool) -> Result<Writer> {
        match self {
            Self::Local => {
                let p = path.to_owned();
                blocking(move || {
                    let mut options = OpenOptions::new();
                    options.read(true).write(true).truncate(truncate);
                    let file = options.open(local_path(&p)).map_err(at(&p))?;
                    Ok(Writer::Local(Arc::new(file), p))
                })
                .await
            }
            Self::Remote(c) => {
                let mut flags = OpenFlags::WRITE;
                if truncate {
                    flags |= OpenFlags::TRUNCATE;
                }
                let handle = c.open_file(path, flags, None).await?;
                Ok(Writer::Remote(Arc::new(handle), path.to_owned()))
            }
            Self::Ftp(c) if truncate => Ok(Writer::Ftp(Upload::create(c, path, false).await?)),
            Self::Ftp(c) => Ok(Writer::Ftp(Upload::resume(c, path))),
        }
    }
}

pub(crate) fn found<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.code == ErrorCode::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The error belongs to the connection, not the file: moving on to the next one is pointless.
pub(crate) fn is_connection(e: &Error) -> bool {
    matches!(
        e.code,
        ErrorCode::Network
            | ErrorCode::Timeout
            | ErrorCode::Cancelled
            | ErrorCode::AuthFailed
            | ErrorCode::HostKeyChanged
            | ErrorCode::HostKeyUnknown
            | ErrorCode::VaultLocked
    )
}

fn local_rename_new(from: &str, to: &str) -> Result<()> {
    let (source, target) = (local_path(from), local_path(to));
    let meta = std::fs::symlink_metadata(&source).map_err(at(from))?;
    // Changing only the case on Windows or macOS: the "existing" item is the file itself.
    let case_only = from != to && from.to_lowercase() == to.to_lowercase();
    if meta.is_file() && !case_only {
        let temp = tempfile::TempPath::try_from_path(&source).map_err(at(from))?;
        return match temp.persist_noclobber(&target) {
            Ok(()) => Ok(()),
            Err(e) => {
                // Without this, dropping the error would delete the source file.
                let _ = e.path.keep();
                if e.error.kind() == io::ErrorKind::AlreadyExists {
                    return Err(exists_error(to));
                }
                rename_checked(&source, &target, from, to)
            }
        };
    }
    if case_only && !same_file(&source, &target) {
        return rename_checked(&source, &target, from, to);
    }
    if case_only {
        return std::fs::rename(&source, &target).map_err(at(from));
    }
    rename_checked(&source, &target, from, to)
}

fn rename_checked(source: &Path, target: &Path, from: &str, to: &str) -> Result<()> {
    if std::fs::symlink_metadata(target).is_ok() {
        return Err(exists_error(to));
    }
    std::fs::rename(source, target).map_err(at(from))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn system_time(ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms)
}

#[cfg(unix)]
fn set_local_mode(path: &Path, mode: Option<u32>) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    match mode {
        Some(mode) => std::fs::set_permissions(path, PermissionsExt::from_mode(mode)),
        None => Ok(()),
    }
}
#[cfg(not(unix))]
fn set_local_mode(_: &Path, _: Option<u32>) -> io::Result<()> {
    Ok(())
}

fn sftp_attrs(attrs: Attrs) -> FileAttributes {
    let time = attrs.modified.map(seconds);
    FileAttributes {
        permissions: attrs.mode,
        atime: time,
        mtime: time,
        uid: attrs.owner.map(|o| o.0),
        gid: attrs.owner.map(|o| o.1),
        ..FileAttributes::empty()
    }
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}
#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, offset)
}
#[cfg(unix)]
fn write_at(file: &File, buf: &[u8], offset: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::write_at(file, buf, offset)
}
#[cfg(windows)]
fn write_at(file: &File, buf: &[u8], offset: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_write(file, buf, offset)
}

#[derive(Clone)]
pub(crate) enum Reader {
    Local(Arc<File>, String),
    Remote(Arc<Handle>, String),
    Ftp(Arc<Download>),
    Memory(Arc<Vec<u8>>),
}

impl Reader {
    pub fn chunk(&self) -> usize {
        match self {
            Self::Local(..) | Self::Memory(_) => 256 * 1024,
            Self::Remote(h, _) => h.client().read_chunk,
            Self::Ftp(d) => d.chunk(),
        }
    }

    /// Concurrent requests worth making. FTP only reads sequentially.
    pub fn parallel(&self) -> usize {
        match self {
            Self::Ftp(_) => 1,
            _ => usize::MAX,
        }
    }

    pub async fn meta(&self) -> Result<Meta> {
        match self {
            Self::Local(file, path) => {
                let (file, path) = (file.clone(), path.clone());
                blocking(move || Ok(local_meta(&file.metadata().map_err(at(&path))?))).await
            }
            Self::Remote(h, path) => match h.client().raw.fstat(h.id.clone()).await {
                Ok(a) => Ok(remote_meta(&a.attrs)),
                Err(e) => Err(h.client().error(e, path)),
            },
            Self::Ftp(d) => d.meta().await,
            Self::Memory(data) => Ok(Meta {
                kind: FileKind::File,
                size: data.len() as u64,
                modified: None,
                mode: None,
                owner: None,
            }),
        }
    }

    /// Reads `len` bytes; fewer only at the end of the file.
    pub async fn read(self, offset: u64, len: usize) -> Result<Vec<u8>> {
        match self {
            Self::Local(file, path) => {
                blocking(move || {
                    let mut buf = vec![0; len];
                    let mut filled = 0;
                    while filled < len {
                        match read_at(&file, &mut buf[filled..], offset + filled as u64) {
                            Ok(0) => break,
                            Ok(n) => filled += n,
                            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                            // Windows signals the end of the file as error 38.
                            Err(e) if cfg!(windows) && e.raw_os_error() == Some(38) => break,
                            Err(e) => return Err(at(&path)(e)),
                        }
                    }
                    buf.truncate(filled);
                    Ok(buf)
                })
                .await
            }
            Self::Remote(h, path) => {
                let client = h.client();
                let mut buf = Vec::new();
                while buf.len() < len {
                    let want = u32::try_from(len - buf.len()).unwrap_or(u32::MAX);
                    let at = offset + buf.len() as u64;
                    match client.raw.read(h.id.clone(), at, want).await {
                        Ok(d) if d.data.is_empty() => break,
                        Ok(d) if d.data.len() > want as usize => {
                            return Err(Error::new(
                                ErrorCode::Network,
                                format!("server sent more data than requested: {path}"),
                            ));
                        }
                        Ok(d) if buf.is_empty() => buf = d.data,
                        Ok(d) => buf.extend_from_slice(&d.data),
                        Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break,
                        Err(e) => return Err(client.error(e, &path)),
                    }
                }
                Ok(buf)
            }
            Self::Ftp(d) => d.read(offset, len).await,
            Self::Memory(data) => {
                let start = usize::try_from(offset)
                    .unwrap_or(usize::MAX)
                    .min(data.len());
                Ok(data[start..data.len().min(start + len)].to_vec())
            }
        }
    }
}

pub(crate) enum Writer {
    Local(Arc<File>, String),
    Remote(Arc<Handle>, String),
    Ftp(Upload),
}

impl Writer {
    pub fn chunk(&self) -> usize {
        match self {
            Self::Local(..) => usize::MAX,
            Self::Remote(h, _) => h.client().write_chunk,
            Self::Ftp(u) => u.chunk(),
        }
    }

    /// The remote request is queued on the call itself, which keeps the order; the future only
    /// waits for the acknowledgement.
    pub fn write(
        &self,
        offset: u64,
        data: Vec<u8>,
    ) -> impl Future<Output = Result<u64>> + Send + 'static {
        enum Started {
            Ftp(BoxFuture<'static, Result<()>>),
            Local(tokio::task::JoinHandle<Result<()>>),
            Remote(
                Result<russh_sftp::client::rawsession::PendingWrite, SftpError>,
                Arc<Handle>,
                String,
            ),
        }
        let len = data.len() as u64;
        let started = match self {
            Self::Local(file, path) => {
                let (file, path) = (file.clone(), path.clone());
                Started::Local(tokio::task::spawn_blocking(move || {
                    let mut done = 0;
                    while done < data.len() {
                        match write_at(&file, &data[done..], offset + done as u64) {
                            Ok(0) => return Err(at(&path)(io::ErrorKind::WriteZero.into())),
                            Ok(n) => done += n,
                            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                            Err(e) => return Err(at(&path)(e)),
                        }
                    }
                    Ok(())
                }))
            }
            Self::Remote(h, path) => Started::Remote(
                h.client().raw.write_nowait(&h.id, offset, &data),
                h.clone(),
                path.clone(),
            ),
            Self::Ftp(upload) => Started::Ftp(Box::pin(upload.write(offset, data))),
        };
        async move {
            match started {
                Started::Ftp(done) => done.await?,
                Started::Local(task) => task
                    .await
                    .map_err(|e| Error::internal(format!("file task failed: {e}")))??,
                Started::Remote(pending, h, path) => {
                    let done = match pending {
                        Ok(pending) => pending.await,
                        Err(e) => Err(e),
                    };
                    done.map_err(|e| h.client().error(e, &path))?;
                }
            }
            Ok(len)
        }
    }

    pub async fn meta(&self) -> Result<Meta> {
        match self {
            Self::Local(f, p) => Reader::Local(f.clone(), p.clone()).meta().await,
            Self::Remote(h, p) => Reader::Remote(h.clone(), p.clone()).meta().await,
            Self::Ftp(u) => Ok(u.meta()),
        }
    }

    /// Adjusts the attributes and closes. An attribute refused by the server does not invalidate
    /// the content.
    pub async fn finish(self, attrs: Attrs, durable: bool) -> Result<()> {
        match self {
            Self::Local(file, path) => {
                blocking(move || {
                    if durable {
                        file.sync_all().map_err(at(&path))?;
                    }
                    if let Some(ms) = attrs.modified {
                        file.set_modified(system_time(ms)).map_err(at(&path))?;
                    }
                    #[cfg(unix)]
                    if let Some((uid, gid)) = attrs.owner {
                        use std::os::unix::fs::fchown;
                        if fchown(&*file, Some(uid), Some(gid)).is_err() {
                            let _ = fchown(&*file, None, Some(gid));
                        }
                    }
                    set_local_mode(&local_path(&path), attrs.mode).map_err(at(&path))
                })
                .await
            }
            Self::Ftp(upload) => upload.finish(attrs).await,
            Self::Remote(handle, path) => {
                let client = handle.client().clone();
                let id = handle.id.clone();
                let set = |attrs: Attrs| {
                    let (client, id) = (client.clone(), id.clone());
                    async move { client.raw.fsetstat(id, sftp_attrs(attrs)).await }
                };
                // Owner comes before mode: chown clears setuid/setgid.
                if let Some((uid, gid)) = attrs.owner {
                    let mine = remote_owner(&handle, &path).await?;
                    if mine != Some((uid, gid)) {
                        let changed = set(Attrs {
                            owner: Some((uid, gid)),
                            ..Attrs::default()
                        })
                        .await;
                        if let (Err(_), Some((my_uid, my_gid))) = (changed, mine)
                            && my_gid != gid
                        {
                            let _ = set(Attrs {
                                owner: Some((my_uid, gid)),
                                ..Attrs::default()
                            })
                            .await;
                        }
                    }
                }
                let rest = Attrs {
                    owner: None,
                    ..attrs
                };
                if durable {
                    // If the server does not support it, carry on: it is only an extra guarantee.
                    let _ = client.raw.fsync(handle.id.clone()).await;
                }
                let attributes = async {
                    if rest.mode.is_none() && rest.modified.is_none() {
                        return Ok(());
                    }
                    match set(rest).await {
                        Ok(_) => Ok(()),
                        Err(e @ SftpError::Status(_)) => {
                            tracing::warn!("server refused file attributes: {e}");
                            Ok(())
                        }
                        Err(e) => Err(client.error(e, &path)),
                    }
                };
                let close = async {
                    match Arc::try_unwrap(handle) {
                        Ok(handle) => handle.close(&path).await,
                        Err(_) => Ok(()),
                    }
                };
                // `join!` polls in order: both requests go out together, attributes first.
                let (attributes, close) = tokio::join!(biased; attributes, close);
                attributes.and(close)
            }
        }
    }
}

async fn remote_owner(handle: &Arc<Handle>, path: &str) -> Result<Option<(u32, u32)>> {
    let meta = Reader::Remote(handle.clone(), path.to_owned())
        .meta()
        .await?;
    Ok(meta.owner)
}

/// Prevents two transfers from writing the same destination at the same time.
#[derive(Default)]
pub(crate) struct TargetLocks(Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>);

pub(crate) struct TargetGuard<'a> {
    locks: &'a TargetLocks,
    key: String,
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
}

impl TargetLocks {
    pub async fn acquire(&self, key: String) -> TargetGuard<'_> {
        let gate = lock(&self.0).entry(key.clone()).or_default().clone();
        let guard = Some(gate.lock_owned().await);
        TargetGuard {
            locks: self,
            key,
            guard,
        }
    }
}

impl Drop for TargetGuard<'_> {
    fn drop(&mut self) {
        let mut map = lock(&self.locks.0);
        self.guard = None;
        if map
            .get(&self.key)
            .is_some_and(|gate| Arc::strong_count(gate) == 1)
        {
            map.remove(&self.key);
        }
    }
}

/// Task that must not be interrupted halfway, such as the swap of the final file.
pub(crate) async fn uninterrupted<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    spawned(work).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_from_longname() {
        let (u, g) = longname_owner("-rw-r--r--    1 deck     staff        12 Jan  1 10:00 a b");
        assert_eq!((u.as_deref(), g.as_deref()), (Some("deck"), Some("staff")));
        assert_eq!(longname_owner("a.txt"), (None, None));
        assert_eq!(longname_owner(""), (None, None));
    }

    #[tokio::test]
    async fn local_rename_never_replaces_or_loses() {
        let dir = tempfile::tempdir().unwrap();
        let path = |n: &str| path_text(&dir.path().join(n));
        std::fs::write(dir.path().join("a"), "A").unwrap();
        std::fs::write(dir.path().join("b"), "B").unwrap();
        let e = Endpoint::Local;
        let err = e.rename_new(&path("a"), &path("b")).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::AlreadyExists);
        assert_eq!(std::fs::read(dir.path().join("a")).unwrap(), b"A");
        assert_eq!(std::fs::read(dir.path().join("b")).unwrap(), b"B");
        e.rename_new(&path("a"), &path("A")).await.unwrap();
        let names: Vec<_> = e.list(&path("")).await.unwrap();
        assert!(names.iter().any(|i| i.entry.name == "A"));
        e.rename_replace(&path("A"), &path("b")).await.unwrap();
        assert_eq!(std::fs::read(dir.path().join("b")).unwrap(), b"A");
    }

    #[tokio::test]
    async fn replace_with_backup_restores_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = |n: &str| path_text(&dir.path().join(n));
        std::fs::write(dir.path().join("target"), "original").unwrap();
        let e = Endpoint::Local;
        assert!(
            e.replace_with_backup(&path("gone"), &path("target"))
                .await
                .is_err()
        );
        assert_eq!(
            std::fs::read(dir.path().join("target")).unwrap(),
            b"original"
        );
        std::fs::write(dir.path().join("new"), "new").unwrap();
        e.replace_with_backup(&path("new"), &path("target"))
            .await
            .unwrap();
        assert_eq!(std::fs::read(dir.path().join("target")).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn mkdir_all_reports_existing() {
        let dir = tempfile::tempdir().unwrap();
        let deep = path_text(&dir.path().join("a").join("b").join("c"));
        assert!(Endpoint::Local.mkdir_all(&deep).await.unwrap());
        assert!(!Endpoint::Local.mkdir_all(&deep).await.unwrap());
        let file = dir.path().join("f");
        std::fs::write(&file, "").unwrap();
        assert!(Endpoint::Local.mkdir_all(&path_text(&file)).await.is_err());
    }

    #[tokio::test]
    async fn locks_do_not_accumulate() {
        let locks = TargetLocks::default();
        drop(locks.acquire("x".into()).await);
        assert!(lock(&locks.0).is_empty());
    }
}
