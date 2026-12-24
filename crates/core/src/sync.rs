use crate::Secret;
use crate::model::EntityKind;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Configuration coming from the form (with secrets), hence only `Deserialize`.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type")]
#[ts(export)]
pub enum SyncProviderConfig {
    #[serde(rename_all = "camelCase")]
    Folder { path: String },
    #[serde(rename_all = "camelCase")]
    S3 {
        endpoint: Option<String>,
        region: String,
        bucket: String,
        prefix: String,
        access_key_id: String,
        #[ts(type = "string")]
        secret_access_key: Secret,
    },
    #[serde(rename_all = "camelCase")]
    WebDav {
        endpoint: String,
        username: String,
        #[ts(type = "string")]
        password: Secret,
        root: String,
    },
    #[serde(rename_all = "camelCase")]
    Sftp { host_id: String, root: String },
    #[serde(rename_all = "camelCase")]
    OAuth { service: OAuthService, root: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum OAuthService {
    GoogleDrive,
    Dropbox,
    OneDrive,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "state")]
#[ts(export)]
pub enum SyncPhase {
    Off,
    Idle,
    Syncing,
    Failed { error: crate::Error },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SyncStatus {
    pub phase: SyncPhase,
    /// Description of the current provider, without secrets.
    pub provider: Option<String>,
    pub last_sync: Option<u64>,
    pub pending_ops: u32,
    pub include_secrets: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SyncDevice {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub last_seen: u64,
    pub current: bool,
}

/// Losing version of a field, restorable.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SyncConflict {
    pub id: String,
    pub kind: EntityKind,
    pub entity_id: String,
    pub entity_name: String,
    pub field: String,
    /// `null` for secrets, which are not shown.
    pub losing_value: serde_json::Value,
    pub winning_value: serde_json::Value,
    pub losing_device: String,
    pub detected_at: u64,
}
