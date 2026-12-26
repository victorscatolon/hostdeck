use super::{App, blocking};
use crate::containers::remote_exec_command;
use crate::local;
#[cfg(mobile)]
use crate::mobile::Clip;
#[cfg(desktop)]
use crate::pasted::Clip;
use crate::resolve;
use crate::state::{AppState, OpenTerminal, lock, now_ms};
use portopus_core::containers::{ContainerPlace, ContainerSource};
use portopus_core::model::{Host, SnippetCall, TerminalConnection, TerminalConnectionKind};
use portopus_core::ssh::{
    CommandHistoryItem, Completion, LocalShell, OpenedTerminal, SerialPort, ShellKind, TerminalSize,
};
use portopus_core::template::{Shell, paste};
use portopus_core::{Error, ErrorCode, Result, new_id};
use portopus_ssh::{
    FlowOptions, SerialOptions, TerminalOptions, TerminalOutput, TerminalReceiver, TerminalSession,
    X11Server, open_local_terminal, open_serial_terminal, open_telnet_terminal,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager};
use tokio_util::sync::CancellationToken;

/// Key of the serial ports of this computer in the local state, by connection.
const SERIAL: &str = "serial-ports";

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
        /// Saved profile or shell. `None` is the default one.
        #[serde(default)]
        profile: Option<String>,
    },
    /// Saved Telnet or serial connection.
    #[serde(rename_all = "camelCase")]
    Connection { connection_id: String },
    /// The name that also comes is only for the interface.
    #[serde(rename_all = "camelCase")]
    Container {
        source: ContainerSource,
        container_id: String,
    },
}

#[tauri::command]
pub async fn terminal_open(
    handle: AppHandle,
    app: App<'_>,
    source: TerminalSource,
    size: TerminalSize,
    channel: Channel<InvokeResponseBody>,
) -> Result<OpenedTerminal> {
    app.require_unlocked()?;
    let (mut shell, mut mark) = (None, None);
    let direct = matches!(source, TerminalSource::Connection { .. });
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
                x11: host.x11.then(X11Server::local),
                ..Default::default()
            };
            connection.open_terminal(options).await?
        }
        TerminalSource::Local { cwd, profile } => {
            let start = local::prepare(&app, cwd, profile, size).await?;
            (shell, mark) = (Some(start.shell), start.mark);
            open_local_terminal(start.options).await?
        }
        TerminalSource::Connection { connection_id } => {
            open_connection(&app, &connection_id, size).await?
        }
        TerminalSource::Container {
            source,
            container_id,
        } => match &source.place {
            ContainerPlace::Host { host_id } => {
                let command = remote_exec_command(source.engine, &container_id)?;
                let connection = app
                    .connector
                    .open(host_id, &CancellationToken::new())
                    .await?;
                let options = TerminalOptions {
                    size,
                    command: Some(command),
                    ..Default::default()
                };
                connection.open_terminal(options).await?
            }
            ContainerPlace::Local | ContainerPlace::Wsl { .. } => {
                let start = app.containers.local_terminal(&source, &container_id, size);
                open_local_terminal(start.await?).await?
            }
        },
    };
    let id = new_id();
    let terminal = OpenTerminal {
        session: Arc::new(session),
        shell: shell.clone(),
        direct,
    };
    lock(&app.terminals).insert(id.clone(), terminal);
    tauri::async_runtime::spawn(pump(handle, id.clone(), output, channel));
    Ok(OpenedTerminal { id, shell, mark })
}

async fn open_connection(
    app: &App<'_>,
    id: &str,
    size: TerminalSize,
) -> Result<(TerminalSession, TerminalReceiver)> {
    let c: TerminalConnection = app.store.get(id).await?;
    match c.kind {
        TerminalConnectionKind::Telnet => {
            let address = match c.address.trim() {
                "" if c.host_id.is_some() => "127.0.0.1",
                "" => return Err(Error::invalid("the address is empty")),
                address => address,
            };
            let port = if c.port == 0 { 23 } else { c.port };
            let cancel = CancellationToken::new();
            let host_id = c.host_id.as_deref();
            let stream =
                resolve::open_stream(&app.connector, host_id, address, port, &cancel).await?;
            Ok(open_telnet_terminal(stream, size, FlowOptions::default()))
        }
        TerminalConnectionKind::Serial => {
            let ports: HashMap<String, String> =
                app.store.state_get(SERIAL).await?.unwrap_or_default();
            let port = ports.get(id).cloned().ok_or_else(|| {
                Error::new(
                    ErrorCode::NotFound,
                    format!("no serial port was chosen for {} on this computer", c.name),
                )
            })?;
            open_serial_terminal(SerialOptions {
                port,
                baud_rate: c.baud_rate,
                data_bits: c.data_bits,
                stop_bits: c.stop_bits,
                parity: c.parity,
                flow_control: c.flow,
                flow: FlowOptions::default(),
            })
            .await
        }
    }
}

#[tauri::command]
pub async fn serial_ports() -> Result<Vec<SerialPort>> {
    blocking(portopus_ssh::serial_ports).await
}

/// Port of this computer chosen for a saved serial connection.
#[tauri::command]
pub async fn serial_port_get(app: App<'_>, connection_id: String) -> Result<Option<String>> {
    app.require_unlocked()?;
    let ports: HashMap<String, String> = app.store.state_get(SERIAL).await?.unwrap_or_default();
    Ok(ports.get(&connection_id).cloned())
}

#[tauri::command]
pub async fn serial_port_set(
    app: App<'_>,
    connection_id: String,
    port: Option<String>,
) -> Result<()> {
    app.require_unlocked()?;
    let mut ports: HashMap<String, String> = app.store.state_get(SERIAL).await?.unwrap_or_default();
    match port.filter(|p| !p.trim().is_empty()) {
        Some(port) => ports.insert(connection_id, port),
        None => ports.remove(&connection_id),
    };
    app.store.state_set(SERIAL, &ports).await
}

/// Shells found on this computer, looking for them again.
#[tauri::command]
pub async fn terminal_shells(app: App<'_>) -> Result<Vec<LocalShell>> {
    app.shells(true).await
}

/// Runs `find` with the shell of a local terminal, away from the async threads: a folder may be on
/// a slow disk. On a host or in a container there is no answer.
async fn with_shell<T: Default + Send + 'static>(
    app: &App<'_>,
    id: &str,
    find: impl FnOnce(LocalShell) -> T + Send + 'static,
) -> Result<T> {
    app.require_unlocked()?;
    match app.terminal_shell(id)? {
        Some(shell) => blocking(move || Ok(find(shell))).await,
        None => Ok(T::default()),
    }
}

/// Git branch of a folder of a local terminal.
#[tauri::command]
pub async fn terminal_branch(app: App<'_>, id: String, cwd: String) -> Result<Option<String>> {
    with_shell(&app, &id, move |shell| local::branch(&shell, &cwd)).await
}

/// Path on this computer of a file named by the output of a local terminal, if it exists.
#[tauri::command]
pub async fn terminal_file(
    app: App<'_>,
    id: String,
    cwd: Option<String>,
    path: String,
) -> Result<Option<String>> {
    with_shell(&app, &id, move |shell| {
        local::existing_file(&shell, cwd.as_deref(), &path)
    })
    .await
}

#[tauri::command]
pub async fn terminal_complete(
    app: App<'_>,
    id: String,
    cwd: Option<String>,
    word: String,
    wanted: local::Wanted,
) -> Result<Vec<Completion>> {
    with_shell(&app, &id, move |shell| {
        local::complete(&shell, cwd.as_deref(), &word, wanted)
    })
    .await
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
    submit: bool,
) -> Result<()> {
    let terminal = app.terminal(&id)?;
    let shell = match app.terminal_shell(&id)?.map(|s| s.kind) {
        Some(ShellKind::PowerShell | ShellKind::Cmd) => Shell::PowerShell,
        _ => Shell::Posix,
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

/// What a paste brings. An image becomes a file, because programs in a terminal only receive text.
#[tauri::command]
pub async fn terminal_clipboard(app: App<'_>) -> Result<Clip> {
    app.require_unlocked()?;
    let images = app.pasted.clone();
    blocking(move || images.read_clipboard()).await
}

/// Copies local files to the host and returns the paths to use there.
#[tauri::command]
pub async fn terminal_send_files(
    app: App<'_>,
    host_id: String,
    paths: Vec<PathBuf>,
) -> Result<Vec<String>> {
    app.require_unlocked()?;
    app.files
        .send_to_inbox(&host_id, &paths, &CancellationToken::new())
        .await
}
