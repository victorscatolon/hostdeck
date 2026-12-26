//! Commands and files of the hosts.
use super::call::Call;
use super::{Inner, cut, text};
use crate::state::lock;
use portopus_core::files::*;
use portopus_core::mcp::*;
use portopus_core::model::Host;
use portopus_core::{Error, ErrorCode, Result};
use portopus_mcp::readonly;
use portopus_mcp::shell::{Kept, Output, Shell, quote};
use portopus_ssh::{ExecOptions, SshConnection, exec_collect};
use portopus_transfer::TransferManager;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const IDLE: Duration = Duration::from_secs(1800);
const MAX_ENTRIES: usize = 500;
const MAX_FILE: usize = 200_000;
const MAX_LINES: usize = 2000;
const TRANSFER_POLL: Duration = Duration::from_millis(250);

struct Slot {
    /// Out while a command runs: if the call is dropped, the shell goes with it.
    shell: tokio::sync::Mutex<Option<Shell>>,
    used: Mutex<Instant>,
}

/// By agent and host.
#[derive(Default)]
pub struct Shells(Mutex<HashMap<(String, String), Arc<Slot>>>);

impl Shells {
    pub fn close_all(&self) {
        lock(&self.0).clear();
    }

    pub fn close_idle(&self) {
        lock(&self.0)
            .retain(|_, slot| slot.shell.try_lock().is_err() || lock(&slot.used).elapsed() <= IDLE);
    }

    fn slot(&self, agent: String, host_id: &str) -> Arc<Slot> {
        let slot = lock(&self.0)
            .entry((agent, host_id.to_owned()))
            .or_insert_with(|| {
                Arc::new(Slot {
                    shell: tokio::sync::Mutex::default(),
                    used: Mutex::new(Instant::now()),
                })
            })
            .clone();
        *lock(&slot.used) = Instant::now();
        slot
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    host: String,
    command: String,
    #[serde(default)]
    cwd: String,
    timeout_seconds: Option<u64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Read {
    host: String,
    path: String,
    first_line: Option<usize>,
    lines: Option<usize>,
}
#[derive(Deserialize)]
pub struct Target {
    host: String,
    #[serde(default)]
    path: String,
}
#[derive(Deserialize)]
pub struct Search {
    host: String,
    path: String,
    name: String,
}
#[derive(Deserialize)]
pub struct Write {
    host: String,
    path: String,
    content: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Edit {
    host: String,
    path: String,
    old_text: String,
    new_text: String,
    #[serde(default)]
    replace_all: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rename {
    host: String,
    path: String,
    new_path: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Copy {
    host: String,
    path: String,
    local_path: String,
    #[serde(default)]
    overwrite: bool,
}

fn remote(host: &Host, path: &str) -> FileRef {
    FileRef {
        side: FileSide::Remote {
            host_id: host.id.clone(),
        },
        path: path.to_owned(),
    }
}

fn entry(e: &FileEntry) -> serde_json::Value {
    json!({
        "name": e.name, "path": e.path, "kind": e.kind, "size": e.size, "modified": e.modified,
        "mode": e.mode.map(|m| format!("{m:o}")), "owner": e.owner,
    })
}

/// `~` only means something out of the quotes.
fn change_folder(cwd: &str) -> String {
    match cwd {
        "" => String::new(),
        "~" => "cd ~ && ".into(),
        _ => match cwd.strip_prefix("~/") {
            Some(rest) => format!("cd ~/{} && ", quote(rest)),
            None => format!("cd -- {} && ", quote(cwd)),
        },
    }
}

fn describe(out: Output) -> String {
    let mut notes = Vec::new();
    if out.timed_out {
        notes.push("[time-out: the command was interrupted. The shell was closed: its folder and variables were lost]".to_owned());
    } else if out.ended {
        notes.push(
            "[the shell ended with the command: its folder and variables were lost]".to_owned(),
        );
    }
    match out.exit_code {
        Some(0) if out.text.trim().is_empty() => notes.push("[no output, exit code 0]".into()),
        Some(0) | None => {}
        Some(code) => notes.push(format!("[exit code {code}]")),
    }
    if notes.is_empty() {
        return out.text;
    }
    format!("{}\n{}", out.text.trim_end_matches('\n'), notes.join("\n"))
        .trim_start_matches('\n')
        .to_owned()
}

/// One command on its own channel, for what does not keep a shell.
async fn once(connection: &SshConnection, command: &str, timeout: Duration) -> Result<Output> {
    let options = ExecOptions {
        timeout,
        ..ExecOptions::default()
    };
    let cancel = CancellationToken::new();
    let done = exec_collect(connection, command, options, &cancel).await?;
    let mut kept = Kept::default();
    kept.push(&done.stdout);
    kept.push(&done.stderr);
    let mut text = kept.text();
    if done.truncated {
        text.push_str("\n[the output was too long and the command was interrupted]");
    }
    Ok(Output {
        text,
        exit_code: done.exit_code.map(|c| c as i32),
        ..Output::default()
    })
}

impl Inner {
    pub async fn run_command(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Command,
    ) -> Result<String> {
        let host = self.host(call, config, &a.host, McpAccess::Read).await?;
        let shown = match a.cwd.as_str() {
            "" => a.command.clone(),
            cwd => format!("{}\n{cwd}", a.command),
        };
        call.detail(&shown);
        if !host.protocol.is_ssh() {
            return Err(Error::new(
                ErrorCode::Unsupported,
                format!("{} is an FTP host: it only has files", host.name),
            ));
        }
        let write = config.access(McpArea::Hosts, &host.id) == Some(McpAccess::Write);
        if write {
            call.approve(config, McpArea::Hosts, &host.id, &shown, false)
                .await?;
        } else {
            readonly::check(&a.command).map_err(|e| call.deny(e))?;
        }
        let cancel = CancellationToken::new();
        let connection = self.parts.connector.open(&host.id, &cancel).await?;
        let windows = match &host.os {
            Some(os) => os == "windows",
            // It is only saved a moment after the first connection.
            None => {
                let found = portopus_ssh::detect_os(&connection, &cancel).await?;
                found.as_deref() == Some("windows")
            }
        };
        let limit = Duration::from_secs(a.timeout_seconds.unwrap_or(60).clamp(1, 600));
        let command = format!("{}{}", change_folder(&a.cwd), a.command);
        if windows {
            if !write {
                // The list of commands is for a POSIX shell.
                return Err(call.denied(
                    "this is a Windows host: with read access only its files can be read, with the file tools",
                ));
            }
            if !a.cwd.is_empty() {
                return Err(Error::invalid(
                    "this is a Windows host: change folder inside the command",
                ));
            }
            return Ok(describe(once(&connection, &a.command, limit).await?));
        }
        if !write {
            return Ok(describe(once(&connection, &command, limit).await?));
        }
        let slot = self.shells.slot(call.agent_key(), &host.id);
        let mut held = slot.shell.lock().await;
        let shell = match held.take() {
            Some(shell) => shell,
            None => Shell::open(&connection).await?,
        };
        let (out, shell) = shell.run(&command, limit).await?;
        *held = shell;
        *lock(&slot.used) = Instant::now();
        Ok(describe(out))
    }

    pub async fn list_files(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Target,
    ) -> Result<String> {
        let host = self.host(call, config, &a.host, McpAccess::Read).await?;
        call.detail(&a.path);
        let listing = self.parts.files.list(&remote(&host, &a.path)).await?;
        let entries: Vec<_> = listing
            .entries
            .iter()
            .take(MAX_ENTRIES)
            .map(entry)
            .collect();
        text(&json!({ "path": listing.path, "total": listing.entries.len(), "entries": entries }))
    }

    pub async fn search_files(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Search,
    ) -> Result<String> {
        let host = self.host(call, config, &a.host, McpAccess::Read).await?;
        call.detail(&format!("{} · {}", a.name, a.path));
        let cancel = CancellationToken::new();
        let mut found = Vec::new();
        let dir = remote(&host, &a.path);
        let searched = self
            .parts
            .files
            .search(&dir, &a.name, &cancel, |batch| {
                found.extend(batch);
                if found.len() >= MAX_ENTRIES {
                    cancel.cancel();
                }
            })
            .await;
        match searched {
            Err(e) if !cancel.is_cancelled() => return Err(e),
            _ => {}
        }
        let entries: Vec<_> = found.iter().take(MAX_ENTRIES).map(entry).collect();
        text(&json!({ "stoppedAtLimit": found.len() >= MAX_ENTRIES, "entries": entries }))
    }

    pub async fn read_file(&self, call: &Call<'_>, config: &McpConfig, a: Read) -> Result<String> {
        let host = self.host(call, config, &a.host, McpAccess::Read).await?;
        call.detail(&a.path);
        let file = self.parts.files.read_text(&remote(&host, &a.path)).await?;
        let first = a.first_line.unwrap_or(1).max(1);
        let count = a.lines.unwrap_or(MAX_LINES);
        let total = file.content.lines().count();
        let part: String = file
            .content
            .split_inclusive('\n')
            .skip(first - 1)
            .take(count)
            .collect();
        let last = (first - 1).saturating_add(count);
        let mut out = cut(&part, MAX_FILE);
        if last < total {
            out.push_str(&format!("\n[lines {first} to {last} of {total}]"));
        }
        Ok(out)
    }

    async fn write_host(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        wanted: &str,
        shown: &str,
        ask: &str,
        destructive: bool,
    ) -> Result<Host> {
        let host = self.host(call, config, wanted, McpAccess::Write).await?;
        call.detail(shown);
        call.approve(config, McpArea::Hosts, &host.id, ask, destructive)
            .await?;
        Ok(host)
    }

    pub async fn write_file(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Write,
    ) -> Result<String> {
        let ask = format!("{}\n\n{}", a.path, a.content);
        let host = self
            .write_host(call, config, &a.host, &a.path, &ask, false)
            .await?;
        let target = remote(&host, &a.path);
        let version = self
            .parts
            .files
            .write_text(&target, a.content, None)
            .await?;
        Ok(format!("saved: {} ({} bytes)", a.path, version.size))
    }

    pub async fn edit_file(&self, call: &Call<'_>, config: &McpConfig, a: Edit) -> Result<String> {
        if a.old_text.is_empty() {
            return Err(Error::invalid(
                "oldText is empty: to create a file use write_file",
            ));
        }
        let ask = format!("{}\n\n- {}\n\n+ {}", a.path, a.old_text, a.new_text);
        let host = self
            .write_host(call, config, &a.host, &a.path, &ask, false)
            .await?;
        let target = remote(&host, &a.path);
        let file = self.parts.files.read_text(&target).await?;
        let count = file.content.matches(&a.old_text).count();
        match count {
            0 => return Err(Error::not_found("oldText in the file; read it again")),
            1 => {}
            n if !a.replace_all => {
                return Err(Error::invalid(format!(
                    "oldText is in the file {n} times: give more of the text around it, or use replaceAll"
                )));
            }
            _ => {}
        }
        let content = file.content.replace(&a.old_text, &a.new_text);
        self.parts
            .files
            .write_text(&target, content, Some(&file.version))
            .await?;
        Ok(format!("saved: {} ({count} replaced)", a.path))
    }

    pub async fn create_folder(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Target,
    ) -> Result<String> {
        let host = self
            .write_host(call, config, &a.host, &a.path, &a.path, false)
            .await?;
        self.parts.files.create_dir(&remote(&host, &a.path)).await?;
        Ok(format!("created: {}", a.path))
    }

    pub async fn rename_file(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Rename,
    ) -> Result<String> {
        let shown = format!("{} → {}", a.path, a.new_path);
        let host = self
            .write_host(call, config, &a.host, &shown, &shown, false)
            .await?;
        let from = remote(&host, &a.path);
        self.parts.files.rename(&from, &a.new_path).await?;
        Ok(format!("renamed: {}", a.new_path))
    }

    pub async fn delete_file(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Target,
    ) -> Result<String> {
        let host = self
            .write_host(call, config, &a.host, &a.path, &a.path, true)
            .await?;
        let cancel = CancellationToken::new();
        let target = remote(&host, &a.path);
        self.parts.files.delete(&[target], &cancel).await?;
        Ok(format!("deleted: {}", a.path))
    }

    pub async fn upload_file(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Copy,
    ) -> Result<String> {
        let shown = format!("{} → {}", a.local_path, a.path);
        let local = self.local(call, config, &a.local_path)?;
        if !local.exists() {
            return Err(Error::not_found(&a.local_path));
        }
        let host = self
            .write_host(call, config, &a.host, &shown, &shown, false)
            .await?;
        self.copy(local_ref(&local), remote(&host, &a.path), a.overwrite)
            .await
    }

    pub async fn download_file(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Copy,
    ) -> Result<String> {
        let host = self.host(call, config, &a.host, McpAccess::Read).await?;
        call.detail(&format!("{} → {}", a.path, a.local_path));
        let local = self.local(call, config, &a.local_path)?;
        self.copy(remote(&host, &a.path), local_ref(&local), a.overwrite)
            .await
    }

    fn local(&self, call: &Call<'_>, config: &McpConfig, path: &str) -> Result<PathBuf> {
        let Some(folder) = &config.local_folder else {
            return Err(call.denied(
                "the user has not chosen a local folder for the transfers. It is on the AI agents page of Portopus",
            ));
        };
        inside(Path::new(folder), path).map_err(|e| match e.code {
            ErrorCode::PermissionDenied => call.deny(e),
            _ => e,
        })
    }

    /// Goes through the queue of the app, where the user sees it.
    async fn copy(&self, source: FileRef, target: FileRef, overwrite: bool) -> Result<String> {
        let queue = &self.parts.transfers;
        let shown = target.path.clone();
        let policy = if overwrite {
            OverwritePolicy::Overwrite
        } else {
            OverwritePolicy::Skip
        };
        let request = TransferRequest {
            source,
            target,
            policy,
        };
        let id = queue
            .enqueue(vec![request])
            .pop()
            .ok_or_else(|| Error::internal("the transfer was not queued"))?;
        let mut unfinished = Unfinished(Some((queue.clone(), id.clone())));
        loop {
            let Some(info) = queue.list().into_iter().find(|t| t.id == id) else {
                unfinished.0 = None;
                return Err(Error::cancelled());
            };
            let result = match info.state {
                TransferState::Done => Ok(format!(
                    "copied: {shown} ({} files, {} bytes)",
                    info.done_files, info.done_bytes
                )),
                TransferState::Skipped => Err(Error::new(
                    ErrorCode::AlreadyExists,
                    format!("{shown} already exists: use overwrite to replace it"),
                )),
                TransferState::Failed => Err(info
                    .error
                    .unwrap_or_else(|| Error::internal("the transfer failed"))),
                TransferState::Cancelled => Err(Error::new(
                    ErrorCode::Cancelled,
                    "the user cancelled the transfer",
                )),
                _ => {
                    tokio::time::sleep(TRANSFER_POLL).await;
                    continue;
                }
            };
            unfinished.0 = None;
            return result;
        }
    }
}

/// Cancels the transfer of a call that was dropped.
struct Unfinished(Option<(TransferManager, String)>);

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some((queue, id)) = &self.0 {
            let _ = queue.cancel(id);
        }
    }
}

fn local_ref(path: &Path) -> FileRef {
    FileRef {
        side: FileSide::Local,
        path: path.to_string_lossy().into_owned(),
    }
}

/// A path inside the folder, that no link takes out of it. The end of it may not exist yet.
fn inside(folder: &Path, path: &str) -> Result<PathBuf> {
    let outside = || {
        Error::new(
            ErrorCode::PermissionDenied,
            "the path has to be relative to the local folder and stay inside it",
        )
    };
    let path = Path::new(path);
    let plain = path
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if !plain || path.file_name().is_none() {
        return Err(outside());
    }
    let root = folder.canonicalize()?;
    let wanted = root.join(path);
    let mut existing = wanted.as_path();
    while !existing.exists() {
        // A broken link would only be found when writing through it.
        if existing.is_symlink() {
            return Err(outside());
        }
        existing = existing.parent().ok_or_else(outside)?;
    }
    if !existing.canonicalize()?.starts_with(&root) {
        return Err(outside());
    }
    // Without the `\\?\` that Windows adds to the root.
    Ok(folder.join(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_paths_stay_in_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shared");
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(dir.path().join("secret"), "x").unwrap();
        for good in ["a", "a/new/file.txt", "./b.txt"] {
            assert!(inside(&root, good).is_ok(), "{good}");
        }
        for bad in [
            "",
            ".",
            "..",
            "../secret",
            "a/../../secret",
            "/etc/passwd",
            "C:\\x",
            "\\\\host\\x",
        ] {
            // Only on Windows are these paths of another place.
            if cfg!(unix) && bad.contains('\\') {
                continue;
            }
            assert!(inside(&root, bad).is_err(), "{bad}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path(), root.join("out")).unwrap();
            assert!(inside(&root, "out/secret").is_err());
            assert!(inside(&root, "out/new").is_err());
            std::os::unix::fs::symlink(dir.path().join("none"), root.join("broken")).unwrap();
            assert!(inside(&root, "broken").is_err());
        }
    }

    #[test]
    fn the_folder_is_quoted_and_the_answer_says_how_it_ended() {
        assert_eq!(change_folder("/a b'c"), r"cd -- '/a b'\''c' && ");
        assert_eq!(change_folder("~/x; rm"), "cd ~/'x; rm' && ");
        let out = |text: &str, exit_code, timed_out| Output {
            text: text.into(),
            exit_code,
            timed_out,
            ended: false,
        };
        assert_eq!(describe(out("a\n", Some(0), false)), "a\n");
        assert_eq!(describe(out("a\n", Some(2), false)), "a\n[exit code 2]");
        assert_eq!(
            describe(out("", Some(0), false)),
            "[no output, exit code 0]"
        );
        assert!(describe(out("a", None, true)).contains("time-out"));
    }
}
