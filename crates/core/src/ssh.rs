use crate::{Result, Secret};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite};
use ts_rs::TS;

/// Destino já resolvido, com os segredos em mãos. Só circula dentro do núcleo.
#[derive(Debug, Clone)]
pub struct SshTarget {
    /// Id do host salvo; é a chave de reuso da conexão.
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
    /// Formato OpenSSH: "SHA256:...".
    pub fingerprint: String,
    /// Chave pública no formato OpenSSH.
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

/// Decisões que dependem de fora do núcleo (usuário e chaves já aceitas).
#[async_trait]
pub trait SshDelegate: Send + Sync {
    /// Chaves aceitas (formato OpenSSH) para o endereço; vazio se nunca visto.
    async fn known_keys(&self, address: &str, port: u16) -> Result<Vec<String>>;
    /// Chamado só quando não há chave conhecida. Chave divergente é bloqueada pelo crate `ssh`
    /// com `HostKeyChanged`, sem consultar o usuário.
    async fn confirm_new_key(&self, info: HostKeyInfo) -> Result<HostKeyDecision>;
    async fn remember_key(&self, info: HostKeyInfo) -> Result<()>;
    async fn answer_prompts(&self, prompt: AuthPrompt) -> Result<Vec<Secret>>;
}

pub trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}
pub type BoxStream = Box<dyn AsyncStream>;

/// Comando remoto em execução; descartar encerra o canal.
pub struct RemoteProcess {
    pub stdin: Box<dyn AsyncWrite + Unpin + Send>,
    pub stdout: Box<dyn AsyncRead + Unpin + Send>,
    pub stderr: Box<dyn AsyncRead + Unpin + Send>,
    /// `None` quando o canal cai sem informar o código.
    pub exit: tokio::sync::oneshot::Receiver<Option<u32>>,
}

/// O que os demais crates precisam de uma conexão SSH. Implementado por `hostdeck-ssh`.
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

/// Eventos de controle; a saída em si vai como bytes crus no mesmo canal.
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
    /// Porta efetiva, já resolvida quando a configurada era 0.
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
    /// Aliases ou user@host:port, na ordem.
    pub proxy_jump: Vec<String>,
    /// Diretivas lidas mas não aplicadas, para avisar o usuário.
    pub ignored: Vec<String>,
}
