use super::App;
use crate::state::{AppState, lock, now_ms};
use hostdeck_core::model::{Host, SnippetCall};
use hostdeck_core::ssh::{CommandHistoryItem, TerminalSize};
use hostdeck_core::template::{Shell, paste};
use hostdeck_core::{Result, new_id};
use hostdeck_ssh::{
    LocalTerminalOptions, TerminalOptions, TerminalOutput, TerminalReceiver, open_local_terminal,
};
use serde::Deserialize;
use std::sync::Arc;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum TerminalSource {
    #[serde(rename_all = "camelCase")]
    Ssh {
        host_id: String,
        cwd: Option<String>,
    },
    Local {
        cwd: Option<String>,
    },
}

#[tauri::command]
pub async fn terminal_open(
    handle: AppHandle,
    app: App<'_>,
    source: TerminalSource,
    size: TerminalSize,
    channel: Channel<InvokeResponseBody>,
) -> Result<String> {
    app.require_unlocked()?;
    let (session, output) = match source {
        TerminalSource::Ssh { host_id, cwd } => {
            let host: Host = app.store.get(&host_id).await?;
            let connection = app
                .connector
                .open(&host_id, &CancellationToken::new())
                .await?;
            let startup_command = host.startup_command.filter(|c| !c.trim().is_empty());
            let options = TerminalOptions {
                size,
                cwd,
                startup_command,
                ..Default::default()
            };
            connection.open_terminal(options).await?
        }
        TerminalSource::Local { cwd } => {
            let cwd = cwd.map(Into::into).or_else(crate::resolve::home);
            open_local_terminal(LocalTerminalOptions {
                size,
                cwd,
                ..Default::default()
            })
            .await?
        }
    };
    let id = new_id();
    lock(&app.terminals).insert(id.clone(), Arc::new(session));
    tauri::async_runtime::spawn(pump(handle, id.clone(), output, channel));
    Ok(id)
}

/// Raw bytes and JSON events on the same channel, in the order they happened.
async fn pump(
    app: AppHandle,
    id: String,
    mut output: TerminalReceiver,
    channel: Channel<InvokeResponseBody>,
) {
    while let Some(item) = output.recv().await {
        let body = match item {
            TerminalOutput::Data(bytes) => InvokeResponseBody::Raw(bytes),
            TerminalOutput::Event(event) => match serde_json::to_string(&event) {
                Ok(text) => InvokeResponseBody::Json(text),
                Err(_) => continue,
            },
        };
        if channel.send(body).is_err() {
            break;
        }
    }
    lock(&app.state::<AppState>().terminals).remove(&id);
}

#[tauri::command]
pub async fn terminal_write(app: App<'_>, id: String, data: String) -> Result<()> {
    app.terminal(&id)?.write(data.as_bytes()).await
}

/// Writes a saved secret without going through the UI. Never sends Enter.
#[tauri::command]
pub async fn terminal_paste_secret(
    app: App<'_>,
    id: String,
    secret_id: String,
    bracketed: bool,
) -> Result<()> {
    let terminal = app.terminal(&id)?;
    let value = app.store.secret_get(&secret_id).await?;
    terminal
        .write(paste(&value, bracketed, false)?.expose().as_bytes())
        .await
}

#[tauri::command]
pub async fn terminal_send_snippet(
    app: App<'_>,
    id: String,
    call: SnippetCall,
    bracketed: bool,
    local: bool,
    submit: bool,
) -> Result<()> {
    let terminal = app.terminal(&id)?;
    let shell = if local && cfg!(windows) {
        Shell::PowerShell
    } else {
        Shell::Posix
    };
    let filled = super::credentials::fill(&app, &call, shell).await?;
    terminal
        .write(paste(&filled.text, bracketed, submit)?.expose().as_bytes())
        .await
}

#[tauri::command]
pub fn terminal_resize(app: App<'_>, id: String, size: TerminalSize) -> Result<()> {
    app.terminal(&id)?.resize(size);
    Ok(())
}

/// Also arrives after the end of the session, with what was left to draw.
#[tauri::command]
pub fn terminal_ack(app: App<'_>, id: String, bytes: usize) {
    if let Ok(session) = app.terminal(&id) {
        session.ack(bytes);
    }
}

#[tauri::command]
pub fn terminal_close(app: App<'_>, id: String) {
    lock(&app.terminals).remove(&id);
}

/// Which terminals a history command is about.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum HistoryScope {
    All,
    Local,
    #[serde(rename_all = "camelCase")]
    Host {
        host_id: String,
    },
}

impl HistoryScope {
    fn filter(&self) -> Option<Option<&str>> {
        match self {
            Self::All => None,
            Self::Local => Some(None),
            Self::Host { host_id } => Some(Some(host_id)),
        }
    }
}

/// Does nothing with the history turned off or the vault locked: the terminal goes on either way.
#[tauri::command]
pub async fn terminal_history_add(
    app: App<'_>,
    host_id: Option<String>,
    command: String,
) -> Result<()> {
    if !app.store.is_unlocked() || !app.store.preferences().await?.terminal_history {
        return Ok(());
    }
    if app.store.reveals_secret(&command).await? {
        return Ok(());
    }
    let item = CommandHistoryItem {
        id: String::new(),
        host_id,
        command,
        executed_at: now_ms(),
    };
    app.store.command_history_add(&item).await
}

#[tauri::command]
pub async fn terminal_history(
    app: App<'_>,
    scope: HistoryScope,
    search: String,
    limit: u32,
) -> Result<Vec<CommandHistoryItem>> {
    app.store
        .command_history(scope.filter(), &search, limit)
        .await
}

#[tauri::command]
pub async fn terminal_history_clear(app: App<'_>, scope: HistoryScope) -> Result<()> {
    app.store.command_history_clear(scope.filter()).await
}
