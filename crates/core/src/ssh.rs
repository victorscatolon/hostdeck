use crate::{Result, Secret};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite};
use ts_rs::TS;

/// Destination already resolved, with the secrets in hand. Only circulates inside the core.
#[derive(Debug, Clone)]
pub struct SshTarget {
    /// Id of the saved host; it is the key for connection reuse.
    pub host_id: String,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth: Vec<SshAuth>,
    pub jumps: Vec<SshTarget>,
    pub keepalive_secs: u32,
    pub auto_reconnect: bool,
}

#[derive(Debug, Clone)]
pub enum SshAuth {
    Agent,
    PrivateKey {
        pem: Secret,
        passphrase: Option<Secret>,
    },
    Password(Secret),
    KeyboardInteractive,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HostKeyInfo {
    pub address: String,
    pub port: u16,
    pub algorithm: String,
    /// OpenSSH format: "SHA256:...".
    pub fingerprint: String,
    /// Public key in OpenSSH format.
    pub public_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum HostKeyDecision {
    Accept,
    Reject,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuthPrompt {
    pub host_label: String,
    pub name: String,
    pub instructions: String,
    pub prompts: Vec<AuthPromptField>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuthPromptField {
    pub label: String,
    pub echo: bool,
}

/// Decisions that depend on something outside the core (the user and the keys already accepted).
#[async_trait]
pub trait SshDelegate: Send + Sync {
    /// Accepted keys (OpenSSH format) for the address; empty if never seen.
    async fn known_keys(&self, address: &str, port: u16) -> Result<Vec<String>>;
    /// Called only when there is no known key. A mismatching key is blocked by the `ssh` crate with
    /// `HostKeyChanged`, without asking the user.
    async fn confirm_new_key(&self, info: HostKeyInfo) -> Result<HostKeyDecision>;
    async fn remember_key(&self, info: HostKeyInfo) -> Result<()>;
    async fn answer_prompts(&self, prompt: AuthPrompt) -> Result<Vec<Secret>>;
}

pub trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}
pub type BoxStream = Box<dyn AsyncStream>;

/// Remote command being run; dropping it closes the channel.
pub struct RemoteProcess {
    pub stdin: Box<dyn AsyncWrite + Unpin + Send>,
    pub stdout: Box<dyn AsyncRead + Unpin + Send>,
    pub stderr: Box<dyn AsyncRead + Unpin + Send>,
    /// `None` when the channel drops without reporting the code.
    pub exit: tokio::sync::oneshot::Receiver<Option<u32>>,
}

/// What the other crates need from an SSH connection. Implemented by `hostdeck-ssh`.
#[async_trait]
pub trait SshChannels: Send + Sync {
    async fn open_subsystem(&self, name: &str) -> Result<BoxStream>;
    async fn open_tcp(&self, address: &str, port: u16) -> Result<BoxStream>;
    async fn exec(&self, command: &str) -> Result<RemoteProcess>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "state"
)]
#[ts(export)]
pub enum ConnectionState {
    Connecting,
    Connected,
    Reconnecting { attempt: u32, delay_ms: u64 },
    Disconnected { reason: Option<String> },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConnectionInfo {
    pub host_id: String,
    pub state: ConnectionState,
    pub latency_ms: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ShellKind {
    PowerShell,
    Bash,
    Zsh,
    Cmd,
    /// Whatever the distribution uses, reached through `wsl.exe`.
    Wsl,
    Other,
}

/// Shell installed on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LocalShell {
    /// The same on every computer: "powershell", "gitbash", "wsl:Ubuntu".
    pub id: String,
    pub name: String,
    pub kind: ShellKind,
    pub program: String,
    pub distro: Option<String>,
}

/// Terminal just opened.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpenedTerminal {
    pub id: String,
    /// `None` on a host.
    pub shell: Option<LocalShell>,
    /// Value that authenticates the marks around each command. `None` when the shell sends none.
    pub mark: Option<String>,
}

/// Suggestion for what is being typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Completion {
    pub text: String,
    pub kind: CompletionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CompletionKind {
    Folder,
    File,
    Branch,
    Command,
}

/// Control events; the output itself goes as raw bytes on the same channel.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type")]
#[ts(export)]
pub enum TerminalEvent {
    Connection { state: ConnectionState },
    Exit { code: Option<u32> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ActiveForward {
    pub id: String,
    pub host_id: String,
    pub name: String,
    pub kind: crate::model::ForwardKind,
    pub bind_address: String,
    /// Effective port, already resolved when the configured one was 0.
    pub bind_port: u16,
    pub target: Option<String>,
    pub connections: u32,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SshConfigEntry {
    pub alias: String,
    pub host_name: String,
    pub port: u16,
    pub user: Option<String>,
    pub identity_file: Option<String>,
    /// Aliases or user@host:port, in order.
    pub proxy_jump: Vec<String>,
    /// Directives read but not applied, to warn the user.
    pub ignored: Vec<String>,
}

/// Command sent in a terminal. Local: never syncs.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CommandHistoryItem {
    pub id: String,
    /// `None` for the local terminal.
    pub host_id: Option<String>,
    pub command: String,
    pub executed_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct X11Status {
    /// An X server answered on this computer.
    pub available: bool,
    /// Where it was looked for, such as "localhost:0".
    pub display: Option<String>,
}

/// Serial port of this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SerialPort {
    /// "COM3" or "/dev/ttyUSB0".
    pub name: String,
    /// Adapter, when the system tells it.
    pub description: Option<String>,
}
