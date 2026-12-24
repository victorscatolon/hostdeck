use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type")]
#[ts(export)]
pub enum FileSide {
    Local,
    #[serde(rename_all = "camelCase")]
    Remote {
        host_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileRef {
    pub side: FileSide,
    pub path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FileKind {
    File,
    Dir,
    Symlink,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub kind: FileKind,
    /// Para symlinks: o destino é um diretório.
    pub target_is_dir: bool,
    pub size: u64,
    /// Milissegundos desde 1970.
    pub modified: Option<u64>,
    /// Bits POSIX (0o7777); ausente no Windows local.
    pub mode: Option<u32>,
    pub owner: Option<String>,
    pub group: Option<String>,
    pub hidden: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DirListing {
    /// Caminho absoluto resolvido.
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FileEntry>,
}

/// Identifica a versão aberta de um arquivo, para detectar alteração no servidor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileVersion {
    pub size: u64,
    pub modified: Option<u64>,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TextFile {
    pub content: String,
    pub version: FileVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum OverwritePolicy {
    /// A tarefa para em `Conflict` e espera a decisão.
    Ask,
    Overwrite,
    Skip,
    Rename,
    /// Continua um envio parcial do mesmo arquivo.
    Resume,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TransferRequest {
    pub source: FileRef,
    /// Caminho final completo, não a pasta.
    pub target: FileRef,
    pub policy: OverwritePolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TransferState {
    Queued,
    Scanning,
    Running,
    Paused,
    Conflict,
    Done,
    Skipped,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TransferInfo {
    pub id: String,
    pub source: FileRef,
    pub target: FileRef,
    pub state: TransferState,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub total_files: u32,
    pub done_files: u32,
    pub current_file: Option<String>,
    pub bytes_per_second: u64,
    pub eta_seconds: Option<u64>,
    pub error: Option<crate::Error>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SyncDirection {
    /// Origem -> destino.
    Mirror,
    /// Como `Mirror`, mas apaga no destino o que não existe na origem.
    MirrorDelete,
    /// Nos dois sentidos, vence o mais novo.
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FolderAction {
    CopyToTarget,
    CopyToSource,
    DeleteInTarget,
    /// Mesmo horário e tamanhos diferentes: o usuário decide.
    Conflict,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FolderChange {
    pub relative_path: String,
    pub action: FolderAction,
    pub source: Option<FileEntry>,
    pub target: Option<FileEntry>,
}

/// Resultado de aplicar a prévia de sincronização de pastas.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FolderOutcome {
    /// Ids das transferências criadas.
    pub transfers: Vec<String>,
    pub deleted: u32,
    /// Exclusões recusadas porque o item mudou depois da prévia ou falhou.
    pub kept: Vec<KeptFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct KeptFile {
    pub path: String,
    pub error: crate::Error,
}
