//! Persisted entities. Each becomes an encrypted JSON record; the sync merge is per top-level
//! field. New fields need `#[serde(default)]`.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum EntityKind {
    Group,
    Host,
    Identity,
    DbConnection,
    Snippet,
    SavedQuery,
    Forward,
    /// Singletons: ids "theme", "keymap" and "preferences".
    Setting,
    /// Only syncs when explicitly enabled.
    Secret,
    /// Local: never syncs.
    Workspace,
    /// Local: accepted server keys.
    KnownHost,
    /// Local: configuration (with credentials) of the sync provider.
    SyncConfig,
    /// The notes have their own commands (`crates/notes`).
    Notebook,
    NoteFolder,
    Note,
    NoteFile,
}

impl EntityKind {
    pub const ALL: [Self; 16] = [
        Self::Group,
        Self::Host,
        Self::Identity,
        Self::DbConnection,
        Self::Snippet,
        Self::SavedQuery,
        Self::Forward,
        Self::Setting,
        Self::Secret,
        Self::Workspace,
        Self::KnownHost,
        Self::SyncConfig,
        Self::Notebook,
        Self::NoteFolder,
        Self::Note,
        Self::NoteFile,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Group => "group",
            Self::Host => "host",
            Self::Identity => "identity",
            Self::DbConnection => "dbConnection",
            Self::Snippet => "snippet",
            Self::SavedQuery => "savedQuery",
            Self::Forward => "forward",
            Self::Setting => "setting",
            Self::Secret => "secret",
            Self::Workspace => "workspace",
            Self::KnownHost => "knownHost",
            Self::SyncConfig => "syncConfig",
            Self::Notebook => "notebook",
            Self::NoteFolder => "noteFolder",
            Self::Note => "note",
            Self::NoteFile => "noteFile",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    pub fn is_note(self) -> bool {
        matches!(
            self,
            Self::Notebook | Self::NoteFolder | Self::Note | Self::NoteFile
        )
    }

    pub fn syncs(self, include_secrets: bool) -> bool {
        match self {
            Self::Workspace | Self::KnownHost | Self::SyncConfig => false,
            Self::Secret => include_secrets,
            _ => true,
        }
    }
}

/// Associates each type with its `EntityKind`.
pub trait Entity: Serialize + serde::de::DeserializeOwned + Send + Sync {
    const KIND: EntityKind;
    fn id(&self) -> &str;
}

macro_rules! entity {
    ($($t:ident),*) => {$(
        impl Entity for $t {
            const KIND: EntityKind = EntityKind::$t;
            fn id(&self) -> &str { &self.id }
        }
    )*};
}
entity!(
    Group,
    Host,
    Identity,
    DbConnection,
    Snippet,
    SavedQuery,
    Forward,
    Workspace
);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Environment {
    #[default]
    None,
    Dev,
    Staging,
    Production,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub color: Option<String>,
    pub sort: f64,
    pub scope: GroupScope,
}

/// Hosts and databases have separate trees of groups.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum GroupScope {
    #[default]
    Host,
    Database,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Host {
    pub id: String,
    pub name: String,
    pub protocol: HostProtocol,
    pub address: String,
    pub port: u16,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub color: Option<String>,
    pub favorite: bool,
    pub environment: Environment,
    /// Reusable identity; when absent, the host's `username` + `auth` apply.
    pub identity_id: Option<String>,
    pub username: String,
    pub auth: AuthConfig,
    /// Jumps in order, from the nearest to the farthest (host ids).
    pub jump_host_ids: Vec<String>,
    pub keepalive_secs: u32,
    pub auto_reconnect: bool,
    pub startup_command: Option<String>,
    pub notes: String,
    /// System detected on connecting: the `ID` of `/etc/os-release` or "macos", "windows"...
    pub os: Option<String>,
}

/// FTP hosts only have files: no terminal, tunnels or jumps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum HostProtocol {
    #[default]
    Ssh,
    /// Unencrypted.
    Ftp,
    /// Connects as FTP and encrypts before login (`AUTH TLS`).
    Ftps,
    /// Encrypted from the start, on its own port.
    FtpsImplicit,
}

impl HostProtocol {
    pub fn is_ssh(self) -> bool {
        self == Self::Ssh
    }
    pub fn default_port(self) -> u16 {
        match self {
            Self::Ssh => 22,
            Self::Ftp | Self::Ftps => 21,
            Self::FtpsImplicit => 990,
        }
    }
}

/// Methods tried in order. Secrets are referenced by id, never embedded.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct AuthConfig {
    pub methods: Vec<AuthMethodKind>,
    pub password_secret_id: Option<String>,
    /// Secret with the content of the private key (PEM/OpenSSH/PPK).
    pub key_secret_id: Option<String>,
    /// Alternative: local path, read when connecting.
    pub key_path: Option<String>,
    pub passphrase_secret_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum AuthMethodKind {
    Agent,
    PrivateKey,
    Password,
    KeyboardInteractive,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub username: String,
    pub auth: AuthConfig,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DbDriver {
    #[default]
    Mysql,
    Postgres,
    Sqlite,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TlsMode {
    Disabled,
    #[default]
    Preferred,
    Required,
    VerifyCa,
    VerifyFull,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct DbConnection {
    pub id: String,
    pub name: String,
    pub driver: DbDriver,
    /// SSH host of the tunnel. With it, `address` is resolved from the server.
    pub host_id: Option<String>,
    pub group_id: Option<String>,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub password_secret_id: Option<String>,
    pub database: Option<String>,
    /// Local path of the SQLite file.
    pub file_path: Option<String>,
    pub tls: TlsMode,
    pub ca_cert_path: Option<String>,
    pub read_only: bool,
    pub environment: Environment,
    pub color: Option<String>,
    pub favorite: bool,
    pub tags: Vec<String>,
}

/// Body with `{{variable}}`; `{{name:default}}` sets an initial value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Snippet {
    pub id: String,
    pub name: String,
    pub body: String,
    pub description: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct SavedQuery {
    pub id: String,
    pub name: String,
    pub sql: String,
    pub connection_id: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ForwardKind {
    #[default]
    Local,
    Remote,
    Dynamic,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Forward {
    pub id: String,
    pub name: String,
    pub host_id: String,
    pub kind: ForwardKind,
    pub bind_address: String,
    /// 0 picks a free port.
    pub bind_port: u16,
    /// Ignored in dynamic mode.
    pub target_address: String,
    pub target_port: u16,
    pub auto_start: bool,
}

/// Layout opaque to the core; the UI defines and validates the format.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub layout: serde_json::Value,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Preferences {
    pub locale: String,
    /// "system" | "light" | "dark"
    pub theme: String,
    pub gpu_acceleration: bool,
    pub terminal_font_family: String,
    pub terminal_font_size: f64,
    pub terminal_theme: String,
    pub terminal_scrollback: u32,
    /// Keeps the commands typed in the terminals, encrypted and only on this device.
    pub terminal_history: bool,
    pub transfer_parallelism: u32,
    pub lock_after_minutes: u32,
    pub clear_clipboard_seconds: u32,
    pub sync_interval_minutes: u32,
    pub external_editor: Option<String>,
    pub query_page_size: u32,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            locale: "en".into(),
            theme: "system".into(),
            gpu_acceleration: true,
            terminal_font_family: "JetBrains Mono".into(),
            terminal_font_size: 13.0,
            terminal_theme: "hostdeck".into(),
            terminal_scrollback: 10_000,
            terminal_history: true,
            transfer_parallelism: 3,
            lock_after_minutes: 15,
            clear_clipboard_seconds: 30,
            sync_interval_minutes: 5,
            external_editor: None,
            query_page_size: 500,
        }
    }
}

/// Custom shortcuts: action -> combination ("Mod+K").
pub type Keymap = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum VaultState {
    Missing,
    Locked,
    Unlocked,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct VaultStatus {
    pub state: VaultState,
    pub keychain_available: bool,
    pub keychain_enabled: bool,
}
