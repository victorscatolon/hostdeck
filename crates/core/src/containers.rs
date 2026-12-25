//! Docker and Podman: where they are, what they run and what the interface asks of them.
use crate::Error;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ContainerEngine {
    Docker,
    Podman,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum ContainerPlace {
    Local,
    Wsl { distro: String },
    Host { host_id: String },
}

/// An engine in a place. There is at most one of each per place.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerSource {
    pub place: ContainerPlace,
    pub engine: ContainerEngine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ContainerEngineState {
    Ready,
    /// Installed, but the service does not answer.
    Stopped,
    /// The user may not talk to the service.
    Denied,
    /// The distribution is off, or the host is not connected: what is known comes from the last
    /// time. Using it turns it on.
    Asleep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerEngineInfo {
    pub source: ContainerSource,
    pub state: ContainerEngineState,
    /// `None` unless it is ready.
    pub version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ContainerState {
    Created,
    Running,
    Paused,
    Restarting,
    Removing,
    Exited,
    Dead,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ContainerHealth {
    Starting,
    Healthy,
    Unhealthy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerPort {
    /// `None` when it is not published.
    pub address: Option<String>,
    pub public_port: Option<u16>,
    pub private_port: u16,
    pub protocol: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerItem {
    /// Full id.
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: ContainerState,
    pub health: Option<ContainerHealth>,
    /// As the engine says it: "Up 9 minutes".
    pub status: String,
    /// Milliseconds since 1970.
    pub created_at: u64,
    pub ports: Vec<ContainerPort>,
    /// Compose project, from the labels.
    pub project: Option<String>,
    pub service: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerStats {
    pub id: String,
    /// 100 is a whole core, as in `docker stats`. `None` until there are two readings.
    pub cpu_percent: Option<f64>,
    pub memory_bytes: u64,
    /// `None` when there is no limit.
    pub memory_limit: Option<u64>,
}

/// What `container_watch` sends. The first one is always `List`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum ContainerEvent {
    /// Every container, again whenever one of them changes.
    List { containers: Vec<ContainerItem> },
    /// Running containers only.
    Stats { stats: Vec<ContainerStats> },
    /// Images, volumes or networks changed: read them again if they are on screen.
    Resources,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum ContainerAction {
    Start,
    Stop,
    Restart,
    /// `force` also removes one that is running.
    Remove {
        force: bool,
    },
}

/// Result of an action on one of several items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerOutcome {
    pub id: String,
    pub error: Option<Error>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerMount {
    /// "bind", "volume", "tmpfs"...
    pub kind: String,
    /// Name of the volume, or folder of the machine.
    pub source: String,
    pub target: String,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerAttachment {
    pub network: String,
    pub ip_address: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerDetail {
    pub id: String,
    pub name: String,
    pub image: String,
    pub command: Vec<String>,
    /// Milliseconds since 1970.
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    /// `None` while it runs.
    pub exit_code: Option<i64>,
    pub restart_policy: String,
    pub restart_count: u32,
    /// Only the names: they usually hold passwords. `container_env` gives one value.
    pub env: Vec<String>,
    pub mounts: Vec<ContainerMount>,
    pub networks: Vec<ContainerAttachment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ContainerStream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerLogLine {
    pub stream: ContainerStream,
    /// Milliseconds since 1970.
    pub time: Option<u64>,
    /// Without the line break. May have ANSI sequences.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerImage {
    pub id: String,
    /// Empty in one without a name.
    pub tags: Vec<String>,
    pub size: u64,
    pub created_at: u64,
    /// Some container uses it, running or not.
    pub in_use: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerVolume {
    pub name: String,
    pub driver: String,
    pub created_at: Option<u64>,
    pub project: Option<String>,
    pub in_use: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerNetwork {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub project: Option<String>,
    pub in_use: bool,
    /// Comes with the engine and cannot be removed.
    pub built_in: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ContainerResources {
    pub images: Vec<ContainerImage>,
    pub volumes: Vec<ContainerVolume>,
    pub networks: Vec<ContainerNetwork>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ContainerResourceKind {
    Image,
    Volume,
    Network,
}
