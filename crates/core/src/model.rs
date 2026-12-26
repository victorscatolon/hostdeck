//! Persisted entities. Each becomes an encrypted JSON record; the sync merge is per top-level
//! field. New fields need `#[serde(default)]`.
use crate::boards::{BoardAccount, BoardLink};
use crate::forge::ForgeAccount;
use crate::observe::{Dashboard, ObserveSource, ServiceLink, Widget};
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
    /// Token, API key or password kept on its own, not tied to a host.
    Credential,
    /// The notes have their own commands (`crates/notes`).
    Notebook,
    NoteFolder,
    Note,
    NoteFile,
    /// The API client has its own commands (`crates/api`).
    ApiCollection,
    ApiFolder,
    ApiRequest,
    ApiExample,
    ApiEnvironment,
    ApiSpec,
    /// Local: values, drafts and permissions of a collection on this computer.
    ApiLocal,
    /// Observability tool that is queried.
    ObserveSource,
    Dashboard,
    Widget,
    ServiceLink,
    /// Screen of another computer, over VNC or RDP.
    RemoteDesktop,
    /// Terminal over Telnet or a serial port.
    TerminalConnection,
    /// Account in a git service.
    ForgeAccount,
    /// Account of Jira, Azure DevOps or Trello.
    BoardAccount,
    BoardLink,
}

impl EntityKind {
    pub const ALL: [Self; 33] = [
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
        Self::Credential,
        Self::Notebook,
        Self::NoteFolder,
        Self::Note,
        Self::NoteFile,
        Self::ApiCollection,
        Self::ApiFolder,
        Self::ApiRequest,
        Self::ApiExample,
        Self::ApiEnvironment,
        Self::ApiSpec,
        Self::ApiLocal,
        Self::ObserveSource,
        Self::Dashboard,
        Self::Widget,
        Self::ServiceLink,
        Self::RemoteDesktop,
        Self::TerminalConnection,
        Self::ForgeAccount,
        Self::BoardAccount,
        Self::BoardLink,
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
            Self::Credential => "credential",
            Self::Notebook => "notebook",
            Self::NoteFolder => "noteFolder",
            Self::Note => "note",
            Self::NoteFile => "noteFile",
            Self::ApiCollection => "apiCollection",
            Self::ApiFolder => "apiFolder",
            Self::ApiRequest => "apiRequest",
            Self::ApiExample => "apiExample",
            Self::ApiEnvironment => "apiEnvironment",
            Self::ApiSpec => "apiSpec",
            Self::ApiLocal => "apiLocal",
            Self::ObserveSource => "observeSource",
            Self::Dashboard => "dashboard",
            Self::Widget => "widget",
            Self::ServiceLink => "serviceLink",
            Self::RemoteDesktop => "remoteDesktop",
            Self::TerminalConnection => "terminalConnection",
            Self::ForgeAccount => "forgeAccount",
            Self::BoardAccount => "boardAccount",
            Self::BoardLink => "boardLink",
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

    pub fn is_api(self) -> bool {
        matches!(
            self,
            Self::ApiCollection
                | Self::ApiFolder
                | Self::ApiRequest
                | Self::ApiExample
                | Self::ApiEnvironment
                | Self::ApiSpec
                | Self::ApiLocal
        )
    }

    pub fn syncs(self, include_secrets: bool) -> bool {
        match self {
            Self::Workspace | Self::KnownHost | Self::SyncConfig | Self::ApiLocal => false,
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
use crate::api::{
    ApiCollection, ApiEnvironment, ApiExample, ApiFolder, ApiLocal, ApiRequest, ApiSpec,
};

entity!(
    Group,
    Host,
    Identity,
    DbConnection,
    Snippet,
    SavedQuery,
    Forward,
    Workspace,
    Credential,
    ApiCollection,
    ApiFolder,
    ApiRequest,
    ApiExample,
    ApiEnvironment,
    ApiSpec,
    ApiLocal,
    ObserveSource,
    Dashboard,
    Widget,
    ServiceLink,
    RemoteDesktop,
    TerminalConnection,
    ForgeAccount,
    BoardAccount,
    BoardLink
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

/// Hosts, databases, credentials and API collections have separate trees of groups. Those of the credentials are the
/// projects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum GroupScope {
    #[default]
    Host,
    Database,
    Credential,
    Api,
    /// Remote desktops and terminal connections share one tree.
    Remote,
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
    /// Order chosen by hand within the group. 0 is none: after the others, by name.
    pub sort: f64,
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
    /// Lets graphical programs of the host open windows on this computer (`ssh -X`).
    pub x11: bool,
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
    Sqlserver,
    Oracle,
    Clickhouse,
    Mongodb,
    Redis,
}

impl DbDriver {
    /// 0 for a database without a server.
    pub fn default_port(self) -> u16 {
        match self {
            Self::Mysql => 3306,
            Self::Postgres => 5432,
            Self::Sqlite => 0,
            Self::Sqlserver => 1433,
            Self::Oracle => 1521,
            Self::Clickhouse => 8123,
            Self::Mongodb => 27017,
            Self::Redis => 6379,
        }
    }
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
    /// Order chosen by hand within the group. 0 is none: after the others, by name.
    pub sort: f64,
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DesktopProtocol {
    #[default]
    Vnc,
    Rdp,
}

impl DesktopProtocol {
    pub fn default_port(self) -> u16 {
        match self {
            Self::Vnc => 5900,
            Self::Rdp => 3389,
        }
    }
}

/// Not a `HostProtocol`: a server may have SSH and a screen, and older versions must still be able to
/// read the host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct RemoteDesktop {
    pub id: String,
    pub name: String,
    pub protocol: DesktopProtocol,
    /// SSH host of the tunnel. With it, `address` is resolved from the server.
    pub host_id: Option<String>,
    pub group_id: Option<String>,
    /// Order chosen by hand within the group. 0 is none: after the others, by name.
    pub sort: f64,
    pub address: String,
    /// 0 is the default port of the protocol.
    pub port: u16,
    /// Empty for a VNC server that only has a password.
    pub username: String,
    /// Windows domain, only for RDP.
    pub domain: String,
    pub password_secret_id: Option<String>,
    /// Shows the screen without sending keyboard or mouse.
    pub view_only: bool,
    /// Shares copied text in both directions.
    pub clipboard: bool,
    /// Plays the sound of the remote computer. Only for RDP.
    pub audio: bool,
    pub environment: Environment,
    pub color: Option<String>,
    pub favorite: bool,
    pub tags: Vec<String>,
}

impl Default for RemoteDesktop {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            protocol: DesktopProtocol::default(),
            host_id: None,
            group_id: None,
            sort: 0.0,
            address: String::new(),
            port: 0,
            username: String::new(),
            domain: String::new(),
            password_secret_id: None,
            view_only: false,
            clipboard: true,
            audio: false,
            environment: Environment::None,
            color: None,
            favorite: false,
            tags: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TerminalConnectionKind {
    /// Unencrypted.
    #[default]
    Telnet,
    Serial,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SerialParity {
    #[default]
    None,
    Odd,
    Even,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SerialFlow {
    #[default]
    None,
    /// XON/XOFF.
    Software,
    /// RTS/CTS.
    Hardware,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct TerminalConnection {
    pub id: String,
    pub name: String,
    pub kind: TerminalConnectionKind,
    /// SSH host of the tunnel, only for Telnet.
    pub host_id: Option<String>,
    pub group_id: Option<String>,
    /// Order chosen by hand within the group. 0 is none: after the others, by name.
    pub sort: f64,
    /// Only for Telnet. The serial port has a different name on each computer, so it is kept in the
    /// local state and never syncs.
    pub address: String,
    pub port: u16,
    pub baud_rate: u32,
    /// 5 to 8.
    pub data_bits: u8,
    /// 1 or 2.
    pub stop_bits: u8,
    pub parity: SerialParity,
    pub flow: SerialFlow,
    pub environment: Environment,
    pub color: Option<String>,
    pub favorite: bool,
    pub tags: Vec<String>,
}

impl Default for TerminalConnection {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            kind: TerminalConnectionKind::default(),
            host_id: None,
            group_id: None,
            sort: 0.0,
            address: String::new(),
            port: 23,
            baud_rate: 115_200,
            data_bits: 8,
            stop_bits: 1,
            parity: SerialParity::None,
            flow: SerialFlow::None,
            environment: Environment::None,
            color: None,
            favorite: false,
            tags: Vec::new(),
        }
    }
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
    /// Variables filled with a credential, by name.
    pub credentials: BTreeMap<String, CredentialRef>,
}

/// A secret value of a credential.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CredentialRef {
    pub credential_id: String,
    /// `None` is the main value.
    pub field_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CredentialKind {
    #[default]
    Token,
    ApiKey,
    Password,
    /// Private key or certificate.
    PrivateKey,
    Other,
}

/// Only the values behind the `*secret_id` are secret; the rest is searchable and reaches the UI.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Credential {
    pub id: String,
    pub name: String,
    pub kind: CredentialKind,
    pub username: String,
    pub url: String,
    /// Project, a group of the `Credential` scope.
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub notes: String,
    pub secret_id: Option<String>,
    pub fields: Vec<CredentialField>,
    /// Base32 key or `otpauth://` address.
    pub totp_secret_id: Option<String>,
    /// Last valid day, as `YYYY-MM-DD`.
    pub expires_at: Option<String>,
}

impl Credential {
    pub fn secret_ids(&self) -> impl Iterator<Item = &str> {
        self.secret_id
            .iter()
            .chain(self.fields.iter().filter_map(|f| f.secret_id.as_ref()))
            .chain(&self.totp_secret_id)
            .map(String::as_str)
    }

    /// Id of the secret behind the main value or one of the extra fields.
    pub fn value_id(&self, field_id: Option<&str>) -> Option<&str> {
        match field_id {
            None => self.secret_id.as_deref(),
            Some(id) => self
                .fields
                .iter()
                .find(|f| f.id == id)?
                .secret_id
                .as_deref(),
        }
    }
}

/// Extra secret of a credential, such as a recovery code.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CredentialField {
    pub id: String,
    pub label: String,
    pub secret_id: Option<String>,
}

/// One-time code of the moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TotpCode {
    pub code: String,
    pub period_secs: u32,
    pub remaining_secs: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PasswordOptions {
    pub length: u32,
    pub lowercase: bool,
    pub uppercase: bool,
    pub digits: bool,
    pub symbols: bool,
    /// Leaves out characters that look alike, such as `l`, `1`, `O` and `0`.
    pub avoid_ambiguous: bool,
}

/// Snippet to run: the plain values come from the UI and the credentials are read in the core.
#[derive(Debug, Clone, Default, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct SnippetCall {
    pub body: String,
    pub values: BTreeMap<String, String>,
    pub credentials: BTreeMap<String, CredentialRef>,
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

/// A way of opening a local terminal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct TerminalProfile {
    pub id: String,
    pub name: String,
    /// `LocalShell::id`. Empty uses the default shell.
    pub shell: String,
    /// Starting folder. `None` is the user's.
    pub cwd: Option<String>,
    pub startup_command: Option<String>,
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Preferences {
    pub locale: String,
    /// "system" | "light" | "dark" | id of a theme in `src/lib/app-themes.ts`
    pub theme: String,
    pub gpu_acceleration: bool,
    pub terminal_font_family: String,
    pub terminal_font_size: f64,
    pub terminal_theme: String,
    pub terminal_scrollback: u32,
    /// Keeps the commands typed in the terminals, encrypted and only on this device.
    pub terminal_history: bool,
    pub terminal_profiles: Vec<TerminalProfile>,
    /// Profile or shell of a new local terminal. Empty is the first shell found.
    pub terminal_default: String,
    /// Marks where each command starts and ends in the local terminals.
    pub terminal_blocks: bool,
    /// Text editor at the bottom of the local terminals.
    pub terminal_input: bool,
    /// Tells when a command that took longer than this ends out of sight. 0 turns it off.
    pub terminal_notify_seconds: u32,
    /// Font of the text of the notes. Empty is the one of the app.
    pub notes_font_family: String,
    pub notes_font_size: f64,
    /// Keeps the requests sent by the API client, encrypted and only on this device.
    pub api_history: bool,
    /// Opens the last tabs with the app.
    pub restore_session: bool,
    pub vertical_tabs: bool,
    /// Brings the window to the front from any program. Empty turns it off.
    pub global_shortcut: String,
    pub transfer_parallelism: u32,
    pub lock_after_minutes: u32,
    pub clear_clipboard_seconds: u32,
    pub sync_interval_minutes: u32,
    pub external_editor: Option<String>,
    pub query_page_size: u32,
    /// CPU, memory and disk on the cards of the connected hosts.
    pub deck_metrics: bool,
    /// Looks for a new version when the app opens and once a day.
    pub check_updates: bool,
    /// Notifications of the system for Git and boards, with Portopus out of sight.
    pub system_notifications: bool,
    /// Shows the title of the item in them, which may appear on a locked screen.
    pub notification_titles: bool,
    /// What the boards do not announce.
    pub board_notices_off: Vec<crate::boards::CardNewsKind>,
    /// Name of the branch of a card, with `{key}`, `{title}` and `{type}`.
    pub board_branch: String,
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
            terminal_profiles: Vec::new(),
            terminal_default: String::new(),
            terminal_blocks: true,
            terminal_input: false,
            terminal_notify_seconds: 30,
            notes_font_family: String::new(),
            notes_font_size: 14.0,
            api_history: true,
            restore_session: false,
            vertical_tabs: false,
            global_shortcut: String::new(),
            transfer_parallelism: 3,
            lock_after_minutes: 15,
            clear_clipboard_seconds: 30,
            sync_interval_minutes: 5,
            external_editor: None,
            query_page_size: 500,
            deck_metrics: true,
            check_updates: true,
            system_notifications: true,
            notification_titles: false,
            board_notices_off: Vec::new(),
            board_branch: "feature/{key}-{title}".into(),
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
