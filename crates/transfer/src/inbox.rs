//! Local files handed to a program running on a host: pasted images and files dropped on a terminal.
use crate::copy::{CopyJob, Counters, Partials, Progress, budget};
use crate::endpoint::Endpoint;
use crate::files::Files;
use crate::text::discard;
use portopus_core::files::{FileKind, FileSide};
use portopus_core::{Error, ErrorCode, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;

/// Under the home folder and readable only by the user. Only what was sent from here lives in it.
const INBOX: [&str; 3] = [".cache", "portopus", "inbox"];
const KEEP: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Above this, the files panel is the right place: it has progress, pause and resume.
pub const MAX_INBOX_BYTES: u64 = 100 * 1024 * 1024;

impl Files {
    /// Sends the files to a private folder of the host and returns their absolute paths there, in
    /// the same order. Files sent more than a week ago are removed.
    pub async fn send_to_inbox(
        &self,
        host_id: &str,
        files: &[PathBuf],
        cancel: &CancellationToken,
    ) -> Result<Vec<String>> {
        for file in files {
            check(file).await?;
        }
        let side = FileSide::Remote {
            host_id: host_id.to_owned(),
        };
        let endpoint = self.endpoint(&side).await?;
        let dir = open_inbox(&endpoint).await?;
        let mut sent = Vec::with_capacity(files.len());
        for file in files {
            let path = endpoint.style().join(&dir, &unique_name(file));
            send(&endpoint, file, &path, cancel).await?;
            sent.push(shell_path(path));
        }
        if let Err(e) = prune(&endpoint, &dir).await {
            tracing::debug!(code = ?e.code, "could not clean the inbox of the host");
        }
        Ok(sent)
    }
}

async fn check(file: &Path) -> Result<()> {
    let meta = tokio::fs::metadata(file).await?;
    let refuse = |why: &str, detail: &str| {
        Err(
            Error::new(ErrorCode::Unsupported, format!("{why}: {}", file.display()))
                .with_detail(detail),
        )
    };
    if !meta.is_file() {
        return refuse("only files can be sent to a terminal", "notAFile");
    }
    if meta.len() > MAX_INBOX_BYTES {
        return refuse("file too large for a terminal", "fileTooLarge");
    }
    Ok(())
}

async fn open_inbox(endpoint: &Endpoint) -> Result<String> {
    let mut dir = endpoint.realpath(".").await?;
    for name in INBOX {
        dir = endpoint.style().join(&dir, name);
    }
    if endpoint.mkdir_all(&dir).await? {
        let attrs = crate::endpoint::Attrs {
            mode: Some(0o700),
            ..Default::default()
        };
        // The files are private on their own: a server that refuses it does not stop the sending.
        let _ = endpoint.set_attrs(&dir, attrs).await;
    }
    Ok(dir)
}

/// Keeps the name, which means something to whoever receives the path.
fn unique_name(file: &Path) -> String {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().replace(char::is_control, "_"))
        .unwrap_or_else(|| "file".to_owned());
    // The end of the id is random; the beginning is the time.
    let id = portopus_core::new_id();
    format!("{}-{name}", &id[id.len() - 8..])
}

/// OpenSSH on Windows answers "/C:/Users/..." over SFTP, which its shells do not understand.
fn shell_path(path: String) -> String {
    match path.as_bytes() {
        [b'/', drive, b':', b'/', ..] if drive.is_ascii_alphabetic() => path[1..].to_owned(),
        _ => path,
    }
}

async fn send(
    endpoint: &Endpoint,
    file: &Path,
    path: &str,
    cancel: &CancellationToken,
) -> Result<()> {
    let source = crate::endpoint::path_text(file);
    let (partials, counters, done) = (
        Partials::default(),
        Counters::default(),
        AtomicU64::default(),
    );
    let job = CopyJob {
        reader: Endpoint::Local.open_read(&source).await?,
        source_key: &portopus_core::new_id(),
        target: endpoint,
        path,
        replace: false,
        resume: false,
        // The age that counts for the cleaning is the one of the sending.
        keep_time: false,
        mode: Some(0o600),
        hash: false,
        expected: None,
        durable: false,
        budget: &budget(),
        partials: &partials,
        progress: Progress {
            file: &done,
            task: &counters,
        },
        cancel,
    };
    let result = job.run().await;
    if result.is_err() {
        discard(endpoint, &partials).await;
    }
    result.map(drop)
}

async fn prune(endpoint: &Endpoint, dir: &str) -> Result<()> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let limit = now.saturating_sub(KEEP).as_millis() as u64;
    for item in endpoint.list(dir).await? {
        let old = item.entry.modified.is_some_and(|m| m < limit);
        if old && item.entry.kind == FileKind::File {
            endpoint.remove_file(&item.entry.path).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_keep_the_original() {
        let (a, b) = (
            unique_name(Path::new("dir/shot one.png")),
            unique_name(Path::new("dir/shot one.png")),
        );
        assert!(a.ends_with("-shot one.png"));
        assert_ne!(a, b);
    }

    #[test]
    fn windows_servers_get_a_path_their_shells_understand() {
        assert_eq!(shell_path("/C:/Users/a".into()), "C:/Users/a");
        assert_eq!(shell_path("/home/a".into()), "/home/a");
    }

    #[tokio::test]
    async fn refuses_folders_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let e = check(dir.path()).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
        let e = check(&dir.path().join("missing")).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
    }
}
