use crate::api_preview::Previews;
use crate::boards::Boards;
#[cfg(desktop)]
use crate::clipboard::SecretClipboard;
use crate::containers::Containers;
use crate::delegate::Delegate;
use crate::events::Emit;
use crate::forge::Forges;
use crate::mcp::Mcp;
#[cfg(mobile)]
use crate::mobile::{PastedImages, SecretClipboard};
use crate::observe::Observe;
#[cfg(desktop)]
use crate::pasted::PastedImages;
use crate::resolve;
use async_trait::async_trait;
use portopus_api::{Api, ApiHosts, ApiOptions};
use portopus_core::ssh::{ConnectionInfo, ConnectionState, LocalShell, SshChannels, SshDelegate};
use portopus_core::{Error, ErrorCode, Result};
use portopus_db::{DbSession, QueryHandle};
use portopus_desktop::DesktopSession;
use portopus_http::HostDialer;
use portopus_notes::Notes;
use portopus_ssh::{LocalTunnel, SshConnection, SshManager, TerminalSession, detect_shells};
use portopus_store::Store;
use portopus_sync::oauth::OAuthClients;
use portopus_sync::{Providers, SshConnector, SyncEngine, SyncOptions, SyncScheduler};
use portopus_transfer::{
    ExternalEditEvent, ExternalEditor, Files, FtpTarget, RemoteProvider, TransferManager,
    TransferOptions,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio_util::sync::{CancellationToken, DropGuard};

/// Maximum time to close connections and write what is pending on exit.
const SHUTDOWN: Duration = Duration::from_secs(8);
/// How often the folders of the linked collections are looked at.
const LINK_POLL: Duration = Duration::from_secs(2);
const SYNC_DEBOUNCE: Duration = Duration::from_secs(4);

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Opens connections from the saved records. Shared by terminal, files, tunnels and sync.
pub struct Connector {
    pub store: Store,
    pub ssh: SshManager,
    pub delegate: Arc<Delegate>,
    opening: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// FTP hosts with an open connection.
    ftp: Mutex<HashSet<String>>,
}

impl Connector {
    pub fn new(emit: Emit, store: Store) -> Self {
        let delegate = Arc::new(Delegate::new(emit, store.clone()));
        Self {
            store,
            ssh: SshManager::new(delegate.clone()),
            delegate,
            opening: Mutex::default(),
            ftp: Mutex::default(),
        }
    }

    pub async fn open(&self, host_id: &str, cancel: &CancellationToken) -> Result<SshConnection> {
        if let Some(open) = self.ssh.connection(host_id) {
            // Already connected: works even with the vault locked, so as not to take down what is
            // in use.
            if matches!(
                open.info().state,
                portopus_core::ssh::ConnectionState::Connected
            ) {
                return Ok(open);
            }
        }
        // One opening per host, so that the password is not asked twice.
        let turn = lock(&self.opening)
            .entry(host_id.to_owned())
            .or_default()
            .clone();
        let _turn = turn.lock().await;
        let target = resolve::ssh_target(self, host_id).await?;
        self.ssh.connect(target, cancel).await
    }

    /// Open SSH and FTP connections.
    pub fn connections(&self) -> Vec<ConnectionInfo> {
        let mut all = self.ssh.connections();
        all.extend(lock(&self.ftp).iter().map(|id| ftp_info(id, true)));
        all
    }
}

fn ftp_info(host_id: &str, connected: bool) -> ConnectionInfo {
    ConnectionInfo {
        host_id: host_id.to_owned(),
        state: if connected {
            ConnectionState::Connected
        } else {
            ConnectionState::Disconnected { reason: None }
        },
        latency_ms: None,
    }
}

#[async_trait]
impl RemoteProvider for Connector {
    async fn channels(&self, host_id: &str) -> Result<Arc<dyn SshChannels>> {
        Ok(Arc::new(
            self.open(host_id, &CancellationToken::new()).await?,
        ))
    }

    async fn ftp(&self, host_id: &str) -> Result<Option<FtpTarget>> {
        resolve::ftp_target(self, host_id).await
    }

    fn ftp_delegate(&self) -> Result<Arc<dyn SshDelegate>> {
        Ok(self.delegate.clone())
    }

    fn ftp_changed(&self, host_id: &str, connected: bool) {
        let mut open = lock(&self.ftp);
        if connected {
            open.insert(host_id.to_owned());
        } else {
            open.remove(host_id);
        }
        // With the lock, the notices go out in the same order as the changes.
        self.delegate
            .connection_changed(ftp_info(host_id, connected));
    }
}

#[async_trait]
impl SshConnector for Connector {
    async fn connect(&self, host_id: &str) -> Result<Arc<dyn SshChannels>> {
        self.channels(host_id).await
    }
}

/// Requests of the API client that go through a saved host.
struct HostRoutes(Arc<Connector>);

struct HostRoute {
    connector: Arc<Connector>,
    host_id: String,
}

impl ApiHosts for HostRoutes {
    fn dialer(&self, host_id: &str) -> Arc<dyn HostDialer> {
        Arc::new(HostRoute {
            connector: self.0.clone(),
            host_id: host_id.to_owned(),
        })
    }
}

#[async_trait]
impl HostDialer for HostRoute {
    async fn channels(&self, cancel: &CancellationToken) -> Result<Arc<dyn SshChannels>> {
        Ok(Arc::new(self.connector.open(&self.host_id, cancel).await?))
    }
}

pub struct OpenDb {
    pub session: Arc<dyn DbSession>,
    pub connection_id: String,
    pub production: bool,
    /// Open SQLite file.
    pub file_path: Option<String>,
    /// Closes with the session.
    pub _tunnel: Option<LocalTunnel>,
}

pub struct RunningQuery {
    pub session_id: String,
    pub handle: Arc<QueryHandle>,
}

pub struct OpenTerminal {
    pub session: Arc<TerminalSession>,
    /// `None` on a host or in a container.
    pub shell: Option<LocalShell>,
    /// Has a connection of its own, instead of the one of a host.
    #[cfg_attr(desktop, allow(dead_code))]
    pub direct: bool,
}

pub struct AppState {
    pub store: Store,
    pub notes: Notes,
    pub api: Api,
    pub previews: Previews,
    pub connector: Arc<Connector>,
    pub observe: Arc<Observe>,
    pub boards: Arc<Boards>,
    pub forges: Forges,
    /// Server for the AI agents.
    pub mcp: Mcp,
    pub containers: Arc<Containers>,
    pub files: Files,
    pub transfers: TransferManager,
    pub external: ExternalEditor,
    pub external_events: Mutex<Option<mpsc::UnboundedReceiver<ExternalEditEvent>>>,
    pub providers: Arc<Providers>,
    pub sync: SyncEngine,
    _scheduler: SyncScheduler,
    pub clipboard: Arc<SecretClipboard>,
    pub pasted: PastedImages,
    /// Scripts that the local shells load.
    pub shell_scripts: PathBuf,
    shells: Mutex<Option<Vec<LocalShell>>>,
    pub terminals: Mutex<HashMap<String, OpenTerminal>>,
    pub desktops: Mutex<HashMap<String, Arc<DesktopSession>>>,
    pub databases: Mutex<HashMap<String, Arc<OpenDb>>>,
    pub queries: Mutex<HashMap<String, RunningQuery>>,
    ops: Arc<Mutex<HashMap<String, CancellationToken>>>,
    pub transfer_view: Mutex<Option<DropGuard>>,
    pub last_touch: AtomicU64,
    pub updates: bool,
}

/// Operation cancellable through `op_cancel`; dropping it forgets it.
pub struct Op {
    pub cancel: CancellationToken,
    id: String,
    ops: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

impl Drop for Op {
    fn drop(&mut self) {
        lock(&self.ops).remove(&self.id);
    }
}

impl AppState {
    pub async fn start(emit: Emit, dir: PathBuf, updates: bool) -> Result<Self> {
        std::fs::create_dir_all(&dir)?;
        let store = Store::open(&dir.join("hostdeck.db")).await?;
        let connector = Arc::new(Connector::new(emit.clone(), store.clone()));
        let files = Files::new(connector.clone());
        let transfers = TransferManager::new(files.clone(), TransferOptions::default());
        let (external, external_events) =
            ExternalEditor::new(files.clone(), Some(dir.join("external-edit")))?;
        let providers = Arc::new(Providers::new(
            store.clone(),
            connector.clone(),
            oauth_clients(&dir),
        ));
        let options = SyncOptions::new(device_name(), std::env::consts::OS);
        let sync = SyncEngine::new(store.clone(), providers.clone(), options);
        let scheduler = sync.start(SYNC_DEBOUNCE);
        let notes = Notes::start(store.clone());
        let options = ApiOptions {
            script_program: script_program()?,
            hosts: Arc::new(HostRoutes(connector.clone())),
            link_poll: LINK_POLL,
        };
        let api = Api::start(store.clone(), options)?;
        let observe = Arc::new(Observe::new(connector.clone()));
        let boards = Arc::new(Boards::new(store.clone()));
        let mcp = Mcp::new(crate::mcp::Parts {
            store: store.clone(),
            notes: notes.clone(),
            api: api.clone(),
            connector: connector.clone(),
            observe: observe.clone(),
            boards: boards.clone(),
            files: files.clone(),
            transfers: transfers.clone(),
            dir: dir.clone(),
            emit,
        });
        Ok(Self {
            boards,
            store,
            notes,
            api,
            previews: Previews::default(),
            forges: Forges::new(connector.clone()),
            observe,
            mcp,
            containers: Containers::new(connector.clone(), dir.join("containers.json")),
            connector,
            files,
            transfers,
            external,
            external_events: Mutex::new(Some(external_events)),
            providers,
            sync,
            _scheduler: scheduler,
            clipboard: Arc::default(),
            pasted: PastedImages::new(dir.join("pasted")),
            shell_scripts: dir.join("shell"),
            shells: Mutex::default(),
            terminals: Mutex::default(),
            desktops: Mutex::default(),
            databases: Mutex::default(),
            queries: Mutex::default(),
            ops: Arc::default(),
            transfer_view: Mutex::default(),
            last_touch: AtomicU64::new(now_ms()),
            updates,
        })
    }

    pub fn touch(&self) {
        self.last_touch.store(now_ms(), Ordering::Relaxed);
    }

    pub fn begin(&self, id: &str) -> Op {
        let cancel = CancellationToken::new();
        lock(&self.ops).insert(id.to_owned(), cancel.clone());
        Op {
            cancel,
            id: id.to_owned(),
            ops: self.ops.clone(),
        }
    }

    pub fn cancel_op(&self, id: &str) {
        if let Some(c) = lock(&self.ops).get(id) {
            c.cancel();
        }
    }

    pub fn terminal(&self, id: &str) -> Result<Arc<TerminalSession>> {
        lock(&self.terminals)
            .get(id)
            .map(|t| t.session.clone())
            .ok_or_else(|| Error::not_found("terminal"))
    }

    /// Shell of a terminal of this computer; `None` on a host or in a container.
    pub fn terminal_shell(&self, id: &str) -> Result<Option<LocalShell>> {
        lock(&self.terminals)
            .get(id)
            .map(|t| t.shell.clone())
            .ok_or_else(|| Error::not_found("terminal"))
    }

    /// Shells of this computer. Looking for them takes a while, so the answer is kept until
    /// someone asks to look again.
    pub async fn shells(&self, refresh: bool) -> Result<Vec<LocalShell>> {
        if !refresh && let Some(found) = lock(&self.shells).clone() {
            return Ok(found);
        }
        let found = tokio::task::spawn_blocking(detect_shells)
            .await
            .map_err(|e| Error::internal(format!("task failed: {e}")))?;
        *lock(&self.shells) = Some(found.clone());
        Ok(found)
    }

    pub fn desktop(&self, id: &str) -> Result<Arc<DesktopSession>> {
        lock(&self.desktops)
            .get(id)
            .cloned()
            .ok_or_else(|| Error::not_found("remote desktop"))
    }

    pub fn database(&self, id: &str) -> Result<Arc<OpenDb>> {
        lock(&self.databases)
            .get(id)
            .cloned()
            .ok_or_else(|| Error::new(ErrorCode::NotFound, "database session is closed"))
    }

    /// Commands that read or send user data do not work with the vault locked.
    pub fn require_unlocked(&self) -> Result<()> {
        if self.store.is_unlocked() {
            return Ok(());
        }
        Err(Error::new(ErrorCode::VaultLocked, "vault is locked"))
    }

    pub async fn shutdown_in_time(&self) {
        if tokio::time::timeout(SHUTDOWN, self.shutdown())
            .await
            .is_err()
        {
            tracing::warn!("shutdown took too long");
        }
    }

    async fn shutdown(&self) {
        self.clipboard.clear_now();
        self.containers.stop();
        self.mcp.stop().await;
        for op in lock(&self.ops).values() {
            op.cancel();
        }
        lock(&self.terminals).clear();
        lock(&self.desktops).clear();
        let sessions: Vec<_> = lock(&self.databases).drain().map(|(_, s)| s).collect();
        futures::future::join_all(sessions.iter().map(|s| s.session.close())).await;
        for kept in self.external.shutdown().await {
            tracing::warn!(path = %kept.display(), "external edit kept because it was not uploaded");
        }
        self.observe.close_databases().await;
        self.transfers.shutdown().await;
        self.connector.ssh.disconnect_all().await;
        self.store.close().await;
    }
}

/// The app itself runs the scripts, in another process. On Android it is a library, so a program that
/// comes with it does.
fn script_program() -> std::io::Result<PathBuf> {
    match std::env::var_os("PORTOPUS_SCRIPT_HOST") {
        Some(program) if cfg!(target_os = "android") => Ok(program.into()),
        _ => std::env::current_exe(),
    }
}

/// `oauth.json` in the data folder replaces the client IDs embedded at build time.
fn oauth_clients(dir: &Path) -> OAuthClients {
    // In GitHub Actions, a secret that does not exist arrives as an empty variable.
    let embedded = option_env!("PORTOPUS_OAUTH_CLIENTS")
        .filter(|json| !json.trim().is_empty())
        .unwrap_or("{}")
        .to_owned();
    let text = std::fs::read_to_string(dir.join("oauth.json")).unwrap_or(embedded);
    serde_json::from_str(&text).unwrap_or_else(|e| {
        tracing::warn!("invalid OAuth configuration at {}:{}", e.line(), e.column());
        OAuthClients::default()
    })
}

fn device_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|k| std::env::var(k).ok())
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| std::env::consts::OS.to_owned())
}
