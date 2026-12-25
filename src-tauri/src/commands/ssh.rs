use super::{App, entities};
use crate::resolve::local_user;
use futures::StreamExt;
use hostdeck_core::model::{AuthConfig, AuthMethodKind, Forward, Host, SnippetCall};
use hostdeck_core::ssh::{ActiveForward, ConnectionInfo, SshConfigEntry};
use hostdeck_core::template::Shell;
use hostdeck_core::{Error, Result, Secret};
use hostdeck_ssh::{ExecOptions, exec_collect, read_ssh_config};
use serde::Serialize;
use std::collections::HashMap;
use std::time::Duration;
use tauri::ipc::Channel;
use tokio_util::sync::CancellationToken;

const SNIPPET_PARALLEL: usize = 8;
const SNIPPET_TIMEOUT: Duration = Duration::from_secs(600);

#[tauri::command]
pub async fn ssh_config_preview(path: Option<String>) -> Result<Vec<SshConfigEntry>> {
    read_ssh_config(path.map(Into::into)).await
}

#[tauri::command]
pub async fn ssh_config_import(
    app: App<'_>,
    path: Option<String>,
    aliases: Vec<String>,
) -> Result<Vec<Host>> {
    let entries: HashMap<String, SshConfigEntry> = read_ssh_config(path.map(Into::into))
        .await?
        .into_iter()
        .map(|e| (e.alias.clone(), e))
        .collect();
    let mut known: HashMap<String, Host> = app
        .store
        .list::<Host>()
        .await?
        .into_iter()
        .map(|h| (h.name.clone(), h))
        .collect();
    let mut out = Vec::new();
    for alias in aliases {
        if !entries.contains_key(&alias) {
            return Err(Error::not_found(alias));
        }
        out.push(import(&app, &entries, &mut known, &alias).await?);
    }
    Ok(out)
}

/// Creates the host and, before it, the missing jumps. A name already registered is reused.
async fn import(
    app: &App<'_>,
    entries: &HashMap<String, SshConfigEntry>,
    known: &mut HashMap<String, Host>,
    alias: &str,
) -> Result<Host> {
    // Explicit stack instead of async recursion; `path` reveals cycles.
    let mut path = vec![alias.to_owned()];
    while let Some(name) = path.last().cloned() {
        if known.contains_key(&name) {
            path.pop();
            continue;
        }
        let entry = entries
            .get(&name)
            .cloned()
            .unwrap_or_else(|| literal(&name));
        if let Some(missing) = entry.proxy_jump.iter().find(|j| !known.contains_key(*j)) {
            if path.contains(missing) {
                return Err(Error::invalid(format!("ProxyJump loop at {missing}")));
            }
            path.push(missing.clone());
            continue;
        }
        let jumps = entry
            .proxy_jump
            .iter()
            .filter_map(|j| known.get(j))
            .map(|h| h.id.clone())
            .collect();
        let saved = app.store.save(&new_host(&entry, jumps)).await?;
        known.insert(name, saved);
        path.pop();
    }
    known
        .get(alias)
        .cloned()
        .ok_or_else(|| Error::not_found(alias))
}

/// Jump written as `[user@]host[:port]`, without its own block in the file.
fn literal(text: &str) -> SshConfigEntry {
    let (user, rest) = match text.rsplit_once('@') {
        Some((user, rest)) => (Some(user.to_owned()), rest),
        None => (None, text),
    };
    let (host, port) = match rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
        Some((v6, port)) => (v6, port.strip_prefix(':').and_then(|p| p.parse().ok())),
        None => match rest.rsplit_once(':') {
            // More than one ':' without brackets is a bare IPv6.
            Some((host, port)) if !host.contains(':') => (host, port.parse().ok()),
            _ => (rest, None),
        },
    };
    SshConfigEntry {
        alias: text.to_owned(),
        host_name: host.to_owned(),
        port: port.unwrap_or(22),
        user,
        identity_file: None,
        proxy_jump: Vec::new(),
        ignored: Vec::new(),
    }
}

fn new_host(e: &SshConfigEntry, jump_host_ids: Vec<String>) -> Host {
    use AuthMethodKind as K;
    let methods = match e.identity_file {
        Some(_) => vec![K::Agent, K::PrivateKey, K::KeyboardInteractive],
        None => vec![K::Agent, K::KeyboardInteractive],
    };
    Host {
        name: e.alias.clone(),
        address: e.host_name.clone(),
        port: e.port,
        username: e.user.clone().unwrap_or_else(local_user),
        auth: AuthConfig {
            methods,
            key_path: e.identity_file.clone(),
            ..Default::default()
        },
        jump_host_ids,
        keepalive_secs: 30,
        auto_reconnect: true,
        ..Default::default()
    }
}

#[tauri::command]
pub fn ssh_connections(app: App<'_>) -> Vec<ConnectionInfo> {
    app.connector.connections()
}

#[tauri::command]
pub async fn ssh_disconnect(app: App<'_>, host_id: String) -> Result<()> {
    entities::disconnect(&app, &host_id).await;
    Ok(())
}

#[tauri::command]
pub fn ssh_answer_host_key(app: App<'_>, request_id: String, accept: bool) {
    app.connector.delegate.answer_key(&request_id, accept);
}

#[tauri::command]
pub fn ssh_answer_prompt(app: App<'_>, request_id: String, answers: Option<Vec<Secret>>) {
    app.connector.delegate.answer_prompt(&request_id, answers);
}

#[tauri::command]
pub async fn ssh_forget_host_key(app: App<'_>, address: String, port: u16) -> Result<()> {
    app.store.forget_host_keys(&address, port).await
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetResult {
    host_id: String,
    exit_code: Option<u32>,
    stdout: String,
    stderr: String,
    error: Option<String>,
}

#[tauri::command]
pub async fn snippet_run(
    app: App<'_>,
    call: SnippetCall,
    host_ids: Vec<String>,
    op_id: String,
    channel: Channel<SnippetResult>,
) -> Result<()> {
    app.require_unlocked()?;
    let filled = super::credentials::fill(&app, &call, Shell::Posix).await?;
    let op = app.begin(&op_id);
    let (app, filled, cancel) = (&app, &filled, &op.cancel);
    let mut runs = futures::stream::iter(host_ids)
        .map(|host_id| async move {
            let run = async {
                let connection = app.connector.open(&host_id, cancel).await?;
                let options = ExecOptions {
                    timeout: SNIPPET_TIMEOUT,
                    ..Default::default()
                };
                exec_collect(&connection, filled.text.expose(), options, cancel).await
            };
            let done = tokio::select! {
                biased;
                () = cancel.cancelled() => Err(Error::cancelled()),
                r = run => r,
            };
            match done {
                Ok(o) => SnippetResult {
                    host_id,
                    exit_code: o.exit_code,
                    stdout: filled.mask(text(o.stdout, o.truncated)),
                    stderr: filled.mask(String::from_utf8_lossy(&o.stderr).into_owned()),
                    error: None,
                },
                Err(e) => SnippetResult {
                    host_id,
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    error: Some(e.message),
                },
            }
        })
        .buffer_unordered(SNIPPET_PARALLEL);
    while let Some(result) = runs.next().await {
        let _ = channel.send(result);
    }
    Ok(())
}

fn text(bytes: Vec<u8>, truncated: bool) -> String {
    let mut s = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        s.push_str("\n[…]");
    }
    s
}

#[tauri::command]
pub fn forward_list(app: App<'_>) -> Vec<ActiveForward> {
    app.connector.ssh.forwards()
}

#[tauri::command]
pub async fn forward_start(app: App<'_>, forward: Forward) -> Result<ActiveForward> {
    app.require_unlocked()?;
    let connection = app
        .connector
        .open(&forward.host_id, &CancellationToken::new())
        .await?;
    app.connector.ssh.start_forward(&connection, forward).await
}

#[tauri::command]
pub async fn forward_stop(app: App<'_>, id: String) -> Result<()> {
    app.connector.ssh.stop_forward(&id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_jumps() {
        let parts = |s| {
            let e = literal(s);
            (e.user, e.host_name, e.port)
        };
        assert_eq!(
            parts("bob@gw:2200"),
            (Some("bob".into()), "gw".into(), 2200)
        );
        assert_eq!(parts("gw"), (None, "gw".into(), 22));
        assert_eq!(parts("[::1]:2200"), (None, "::1".into(), 2200));
        assert_eq!(parts("fe80::1"), (None, "fe80::1".into(), 22));
    }
}

/// Whether this computer has an X server for the windows of the hosts.
#[tauri::command]
pub async fn x11_status() -> Result<hostdeck_core::ssh::X11Status> {
    Ok(hostdeck_core::ssh::X11Status {
        available: false,
        display: None,
    })
}
