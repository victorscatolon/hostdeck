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
    /// For symlinks: the target is a directory.
    pub target_is_dir: bool,
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: Option<u64>,
    /// POSIX bits (0o7777); absent on local Windows.
    pub mode: Option<u32>,
    pub owner: Option<String>,
    pub group: Option<String>,
    pub hidden: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DirListing {
    /// Resolved absolute path.
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FileEntry>,
}

/// Identifies the opened version of a file, to detect changes on the server.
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
    /// The task stops in `Conflict` and waits for the decision.
    Ask,
    Overwrite,
    Skip,
    Rename,
    /// Continues a partial upload of the same file.
    Resume,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TransferRequest {
    pub source: FileRef,
    /// Full final path, not the folder.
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
    /// Source -> destination.
    Mirror,
    /// Like `Mirror`, but deletes at the destination what does not exist at the source.
    MirrorDelete,
    /// In both directions, the newest wins.
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FolderAction {
    CopyToTarget,
    CopyToSource,
    DeleteInTarget,
    /// Same time and different sizes: the user decides.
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

/// Result of applying the folder synchronization preview.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FolderOutcome {
    /// Ids of the transfers created.
    pub transfers: Vec<String>,
    pub deleted: u32,
    /// Deletions refused because the item changed after the preview, or that failed.
    pub kept: Vec<KeptFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct KeptFile {
    pub path: String,
    pub error: crate::Error,
}
