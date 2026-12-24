use crate::model::EntityKind;
use crate::{Hlc, Secret};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

/// Alteração de um registro: só os campos que mudaram, cada um com seu instante.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Op {
    pub kind: EntityKind,
    pub id: String,
    pub fields: BTreeMap<String, FieldValue>,
    /// Tombstone. Vence campos mais antigos; um campo mais novo recria o registro.
    pub deleted: Option<Hlc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldValue {
    pub value: serde_json::Value,
    pub at: Hlc,
}

/// Configuração vinda do formulário (com segredos), por isso só `Deserialize`.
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
    /// Descrição sem segredos do provedor atual.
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

/// Versão perdedora de um campo, restaurável.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SyncConflict {
    pub id: String,
    pub kind: EntityKind,
    pub entity_id: String,
    pub entity_name: String,
    pub field: String,
    /// `null` para segredos, que não são exibidos.
    pub losing_value: serde_json::Value,
    pub winning_value: serde_json::Value,
    pub losing_device: String,
    pub detected_at: u64,
}
