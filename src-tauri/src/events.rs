//! Passes low-volume changes on to the UI and takes care of the background tasks.
use crate::state::{AppState, lock, now_ms};
use portopus_core::model::{EntityKind, Forward, Host, VaultState};
use portopus_core::ssh::{ConnectionInfo, ConnectionState};
use portopus_core::{Error, Result};
use portopus_store::StoreEvent;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;

const CONTAINER_ENGINES: &str = "containers:engines";
/// Merges bursts of changes (import, sync) into a single notice.
const COALESCE: Duration = Duration::from_millis(60);
const IDLE_CHECK: Duration = Duration::from_secs(20);
const FORWARD_STATS: Duration = Duration::from_secs(2);
const DETECT_DELAY: Duration = Duration::from_millis(1500);

/// Sends an event to the UI. The core gets this instead of the app, so that it can be tested without
/// a window.
pub type Emit = Arc<dyn Fn(&str, Value) -> Result<()> + Send + Sync>;

pub fn emitter(app: &AppHandle) -> Emit {
    let app = app.clone();
    Arc::new(move |event, payload| {
        app.emit(event, payload)
            .map_err(|e| Error::internal(format!("could not reach the interface: {e}")))
    })
}

pub(crate) fn emit(app: &AppHandle, event: &str, payload: impl serde::Serialize + Clone) {
    if let Err(e) = app.emit(event, payload) {
        tracing::warn!("event {event} was not delivered: {e}");
    }
}

pub fn forward(app: &AppHandle) {
    tauri::async_runtime::spawn(store_events(app.clone()));
    tauri::async_runtime::spawn(notes(app.clone()));
    tauri::async_runtime::spawn(api(app.clone()));
    tauri::async_runtime::spawn(connections(app.clone()));
    tauri::async_runtime::spawn(containers(app.clone()));
    tauri::async_runtime::spawn(forwards(app.clone()));
    tauri::async_runtime::spawn(sync_status(app.clone()));
    tauri::async_runtime::spawn(external_edits(app.clone()));
    tauri::async_runtime::spawn(idle_lock(app.clone()));
}

/// The notes and the API client have their own events, `notes:changed` and `api:changed`.
fn is_generic(kind: EntityKind) -> bool {
    !kind.is_note() && !kind.is_api()
}

async fn store_events(app: AppHandle) {
    let state = app.state::<AppState>();
    let mut events = state.store.subscribe();
    let mut kinds = BTreeSet::new();
    loop {
        let event = if kinds.is_empty() {
            events.recv().await
        } else {
            match tokio::time::timeout(COALESCE, events.recv()).await {
                Ok(event) => event,
                Err(_) => {
                    let batch = std::mem::take(&mut kinds);
                    if batch.contains(EntityKind::Host.as_str()) {
                        state.containers.prune_hosts().await;
                    }
                    emit(&app, "entities:changed", json!({ "kinds": batch }));
                    continue;
                }
            }
        };
        match event {
            Ok(StoreEvent::Changed { kind, .. }) => {
                state.observe.changed(kind).await;
                state.boards.changed(kind);
                state.forges.changed(kind);
                if is_generic(kind) {
                    kinds.insert(kind.as_str());
                }
            }
            Ok(StoreEvent::Vault(vault)) => {
                if vault == VaultState::Unlocked {
                    state.touch();
                    apply_preferences(&state).await;
                    // What was found while it was locked was not announced.
                    state.containers.prune_hosts().await;
                    emit(&app, CONTAINER_ENGINES, state.containers.list());
                    if let Err(e) = state.mcp.unlocked().await {
                        tracing::warn!("the MCP server did not start: {e}");
                    }
                } else {
                    state.mcp.locked().await;
                    crate::api_preview::close_all(&app);
                    state.observe.forget_all();
                    state.boards.forget_all();
                    state.forges.forget_all();
                    state.observe.close_databases().await;
                }
                match state.store.vault_status().await {
                    Ok(status) => emit(&app, "vault:changed", status),
                    // On exit, the database is already closed when this notice arrives.
                    Err(e) => tracing::debug!("vault status: {e}"),
                }
            }
            Ok(_) => {}
            // Missed notices: reload everything.
            Err(RecvError::Lagged(_)) => {
                state.observe.forget_all();
                state.boards.forget_all();
                state.forges.forget_all();
                let all = EntityKind::ALL.into_iter().filter(|k| is_generic(*k));
                kinds.extend(all.map(|k| k.as_str()));
            }
            Err(RecvError::Closed) => return,
        }
        if kinds.contains("setting") {
            apply_preferences(&state).await;
        }
    }
}

/// Preferences the core consumes.
async fn apply_preferences(state: &AppState) {
    if let Ok(p) = state.store.preferences().await {
        state
            .transfers
            .set_parallel(p.transfer_parallelism as usize);
    }
}

/// The index merges the bursts of an import or a sync; here they are only passed on.
async fn notes(app: AppHandle) {
    let mut events = app.state::<AppState>().notes.subscribe();
    loop {
        match events.recv().await {
            Ok(changed) => emit(&app, "notes:changed", changed),
            // An empty notice makes the UI reload everything.
            Err(RecvError::Lagged(_)) => emit(
                &app,
                "notes:changed",
                portopus_core::notes::NotesChanged::default(),
            ),
            Err(RecvError::Closed) => return,
        }
    }
}

async fn api(app: AppHandle) {
    let mut events = app.state::<AppState>().api.subscribe();
    loop {
        match events.recv().await {
            Ok(changed) => emit(&app, "api:changed", changed),
            // An empty notice makes the UI reload everything.
            Err(RecvError::Lagged(_)) => emit(
                &app,
                "api:changed",
                portopus_core::api::ApiChanged::default(),
            ),
            Err(RecvError::Closed) => return,
        }
    }
}

async fn connections(app: AppHandle) {
    let state = app.state::<AppState>();
    let ssh = &state.connector.ssh;
    let mut events = ssh.subscribe();
    let mut started = HashSet::new();
    loop {
        let changed: Vec<ConnectionInfo> = match events.recv().await {
            Ok(info) => vec![info],
            Err(RecvError::Lagged(_)) => ssh.connections(),
            Err(RecvError::Closed) => return,
        };
        for info in changed {
            match info.state {
                // Only on the first connection: after a drop, the crate itself brings the tunnels
                // back.
                ConnectionState::Connected if started.insert(info.host_id.clone()) => {
                    tauri::async_runtime::spawn(auto_forwards(app.clone(), info.host_id.clone()));
                    let (app, host_id) = (app.clone(), info.host_id.clone());
                    tauri::async_runtime::spawn(async move {
                        // What the user asked for opens its channel first: some servers only
                        // allow one.
                        tokio::time::sleep(DETECT_DELAY).await;
                        detect_os(&app, &host_id).await;
                        app.state::<AppState>()
                            .containers
                            .detect_host(&host_id)
                            .await;
                    });
                }
                ConnectionState::Disconnected { .. } => {
                    started.remove(&info.host_id);
                }
                _ => {}
            }
            let connected = info.state == ConnectionState::Connected;
            state
                .containers
                .connection_changed(&info.host_id, connected);
            emit(&app, "ssh:connection", info);
        }
    }
}

/// Saves the system of a host that does not have one yet. Best effort: any failure only leaves the
/// generic icon.
async fn detect_os(app: &AppHandle, host_id: &str) {
    let state = app.state::<AppState>();
    let known = |host: &Host| host.os.is_some();
    let (Ok(host), Some(connection)) = (
        state.store.get::<Host>(host_id).await,
        state.connector.ssh.connection(host_id),
    ) else {
        return;
    };
    if known(&host) {
        return;
    }
    match portopus_ssh::detect_os(&connection, &CancellationToken::new()).await {
        Ok(Some(os)) => {
            // Read again: the host may have been edited in the meantime.
            let Ok(mut host) = state.store.get::<Host>(host_id).await else {
                return;
            };
            if !known(&host) {
                host.os = Some(os);
                if let Err(e) = state.store.save(&host).await {
                    tracing::debug!("host system not saved: {e}");
                }
            }
        }
        Ok(None) => {}
        Err(e) => tracing::debug!("host system not detected: {e}"),
    }
}

/// Looks for the engines in the background and announces every change. With the vault locked nothing
/// is announced: the list goes out when it opens.
async fn containers(app: AppHandle) {
    let state = app.state::<AppState>();
    let mut changes = state.containers.subscribe();
    let announce = async {
        while changes.changed().await.is_ok() {
            let list = changes.borrow_and_update().clone();
            if state.store.is_unlocked() {
                emit(&app, CONTAINER_ENGINES, list);
            }
        }
    };
    tokio::join!(state.containers.refresh(), announce);
}

async fn auto_forwards(app: AppHandle, host_id: String) {
    let state = app.state::<AppState>();
    let ssh = &state.connector.ssh;
    let (Ok(forwards), Some(connection)) = (
        state.store.list::<Forward>().await,
        ssh.connection(&host_id),
    ) else {
        return;
    };
    let active: HashSet<String> = ssh.forwards().into_iter().map(|f| f.id).collect();
    let wanted = forwards
        .into_iter()
        .filter(|f| f.auto_start && f.host_id == host_id && !active.contains(&f.id));
    for forward in wanted {
        if let Err(e) = ssh.start_forward(&connection, forward).await {
            tracing::warn!("tunnel did not start with the connection: {e}");
        }
    }
}

async fn forwards(app: AppHandle) {
    let state = app.state::<AppState>();
    let ssh = &state.connector.ssh;
    let mut changes = ssh.watch_forwards();
    let mut last = String::new();
    loop {
        let list = ssh.forwards();
        // Compares the content so as not to wake the UI with idle tunnels.
        let text = serde_json::to_string(&list).unwrap_or_default();
        if text != last {
            last = text;
            emit(&app, "forwards:changed", &list);
        }
        let changed = if list.is_empty() {
            changes.changed().await
        } else {
            tokio::time::timeout(FORWARD_STATS, changes.changed())
                .await
                .unwrap_or(Ok(()))
        };
        if changed.is_err() {
            return;
        }
    }
}

async fn sync_status(app: AppHandle) {
    let mut status = app.state::<AppState>().sync.status();
    while status.changed().await.is_ok() {
        let now = status.borrow_and_update().clone();
        emit(&app, "sync:status", now);
    }
}

async fn external_edits(app: AppHandle) {
    let receiver = lock(&app.state::<AppState>().external_events).take();
    let Some(mut receiver) = receiver else { return };
    while let Some(event) = receiver.recv().await {
        emit(&app, "files:external-edit", event);
    }
}

/// Uses the system time: time spent suspended also counts as inactivity.
async fn idle_lock(app: AppHandle) {
    let state = app.state::<AppState>();
    loop {
        tokio::time::sleep(IDLE_CHECK).await;
        state.observe.close_idle_databases().await;
        state.mcp.close_idle().await;
        lock_if_idle(&state).await;
    }
}

/// Coming back to the app does not wait for the next check.
pub async fn lock_if_idle(state: &AppState) {
    if let Ok(p) = state.store.preferences().await {
        let idle = now_ms().saturating_sub(state.last_touch.load(Ordering::Relaxed));
        if p.lock_after_minutes > 0
            && idle >= u64::from(p.lock_after_minutes) * 60_000
            && !state.mcp.keeps_unlocked().await
        {
            state.store.lock();
        }
    }
}
