//! What the engines answer, and what it means for the interface. Go writes `null` for what is
//! empty, so nothing here is assumed to be present.
use portopus_core::containers::{
    ContainerAttachment, ContainerDetail, ContainerHealth, ContainerImage, ContainerItem,
    ContainerMount, ContainerNetwork, ContainerPort, ContainerState, ContainerVolume,
};
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeMap, HashSet};
use time::OffsetDateTime;
use time::format_description::well_known::{Rfc2822, Rfc3339};

pub(crate) const PROJECT: &str = "com.docker.compose.project";
pub(crate) const SERVICE: &str = "com.docker.compose.service";
pub(crate) const DEPENDS_ON: &str = "com.docker.compose.depends_on";

type Labels = BTreeMap<String, String>;

fn null<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

pub(crate) fn nanos(text: &str) -> Option<i128> {
    let time = OffsetDateTime::parse(text, &Rfc3339).ok()?;
    // Go writes the year 1 for "never".
    Some(time.unix_timestamp_nanos()).filter(|n| *n > 0)
}

pub(crate) fn millis(text: &str) -> Option<u64> {
    u64::try_from(nanos(text)? / 1_000_000).ok()
}

/// Seconds of a `Date` header.
pub(crate) fn http_date(text: &str) -> Option<i64> {
    Some(OffsetDateTime::parse(text, &Rfc2822).ok()?.unix_timestamp())
}

fn seconds(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0).saturating_mul(1000)
}

fn text(value: &str) -> Option<String> {
    Some(value).filter(|v| !v.is_empty()).map(ToOwned::to_owned)
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Version {
    #[serde(deserialize_with = "null")]
    pub version: String,
    #[serde(deserialize_with = "null")]
    pub api_version: String,
    #[serde(rename = "MinAPIVersion", deserialize_with = "null")]
    pub min_api_version: String,
    #[serde(deserialize_with = "null")]
    pub components: Vec<Component>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Component {
    #[serde(deserialize_with = "null")]
    pub name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Failure {
    #[serde(alias = "message", deserialize_with = "null")]
    pub message: String,
    /// Only Podman.
    #[serde(alias = "cause", deserialize_with = "null")]
    pub cause: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Summary {
    #[serde(deserialize_with = "null")]
    pub id: String,
    #[serde(deserialize_with = "null")]
    names: Vec<String>,
    #[serde(deserialize_with = "null")]
    image: String,
    #[serde(rename = "ImageID", deserialize_with = "null")]
    image_id: String,
    #[serde(deserialize_with = "null")]
    created: i64,
    #[serde(deserialize_with = "null")]
    ports: Vec<Port>,
    #[serde(deserialize_with = "null")]
    pub labels: Labels,
    #[serde(deserialize_with = "null")]
    state: String,
    #[serde(deserialize_with = "null")]
    status: String,
    #[serde(deserialize_with = "null")]
    mounts: Vec<Mount>,
    #[serde(deserialize_with = "null")]
    network_settings: NetworkSettings,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Port {
    #[serde(rename = "IP", deserialize_with = "null")]
    ip: String,
    #[serde(rename = "PrivatePort", deserialize_with = "null")]
    private: u16,
    #[serde(rename = "PublicPort", deserialize_with = "null")]
    public: u16,
    #[serde(rename = "Type", deserialize_with = "null")]
    protocol: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Mount {
    #[serde(rename = "Type", deserialize_with = "null")]
    kind: String,
    #[serde(rename = "Name", deserialize_with = "null")]
    name: String,
    #[serde(rename = "Source", deserialize_with = "null")]
    source: String,
    #[serde(rename = "Destination", deserialize_with = "null")]
    destination: String,
    #[serde(rename = "RW", deserialize_with = "null")]
    writable: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct NetworkSettings {
    #[serde(deserialize_with = "null")]
    networks: BTreeMap<String, Option<Endpoint>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Endpoint {
    #[serde(rename = "NetworkID", deserialize_with = "null")]
    network_id: String,
    #[serde(rename = "IPAddress", deserialize_with = "null")]
    ip: String,
    #[serde(rename = "GlobalIPv6Address", deserialize_with = "null")]
    ipv6: String,
}

fn state(text: &str) -> ContainerState {
    match text.to_ascii_lowercase().as_str() {
        // The last ones of each are Podman's own.
        "created" | "configured" | "initialized" => ContainerState::Created,
        "running" | "stopping" => ContainerState::Running,
        "paused" => ContainerState::Paused,
        "restarting" => ContainerState::Restarting,
        "removing" => ContainerState::Removing,
        "exited" | "stopped" => ContainerState::Exited,
        "dead" => ContainerState::Dead,
        _ => ContainerState::Unknown,
    }
}

/// From the `Status` of Docker, "Up 2 minutes (health: starting)", or from Podman's word.
pub(crate) fn health(text: &str) -> Option<ContainerHealth> {
    let word = match text.rsplit_once('(') {
        Some((_, rest)) => rest.trim_end_matches(')').trim_start_matches("health: "),
        None => text,
    };
    match word {
        "starting" => Some(ContainerHealth::Starting),
        "healthy" => Some(ContainerHealth::Healthy),
        "unhealthy" => Some(ContainerHealth::Unhealthy),
        _ => None,
    }
}

fn bare(id: &str) -> &str {
    id.strip_prefix("sha256:").unwrap_or(id)
}

impl Summary {
    pub fn item(self) -> ContainerItem {
        // A container linked by others also has names such as "/other/alias".
        let name = self
            .names
            .iter()
            .map(|n| n.trim_start_matches('/'))
            .find(|n| !n.contains('/'))
            .map_or_else(|| self.id.chars().take(12).collect(), ToOwned::to_owned);
        let mut ports: Vec<_> = self
            .ports
            .into_iter()
            .map(|p| {
                let public = Some(p.public).filter(|p| *p != 0);
                ContainerPort {
                    address: public.map(|_| text(&p.ip).unwrap_or_else(|| "0.0.0.0".into())),
                    public_port: public,
                    private_port: p.private,
                    protocol: text(&p.protocol).unwrap_or_else(|| "tcp".into()),
                }
            })
            .collect();
        // Docker does not keep an order, and a new one would look like a change.
        ports.sort_by(|a, b| {
            let key = |p: &ContainerPort| (p.private_port, p.public_port);
            key(a)
                .cmp(&key(b))
                .then_with(|| a.protocol.cmp(&b.protocol))
                .then_with(|| a.address.cmp(&b.address))
        });
        ports.dedup();
        ContainerItem {
            name,
            image: self.image,
            state: state(&self.state),
            health: health(&self.status),
            status: self.status,
            created_at: seconds(self.created),
            ports,
            project: self.labels.get(PROJECT).cloned(),
            service: self.labels.get(SERVICE).cloned(),
            id: self.id,
        }
    }
}

/// Podman's own list, the only one that says how healthy its containers are.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct PodmanSummary {
    #[serde(deserialize_with = "null")]
    pub id: String,
    #[serde(deserialize_with = "null")]
    pub status: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Info {
    #[serde(deserialize_with = "null")]
    pub mem_total: u64,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Inspect {
    #[serde(deserialize_with = "null")]
    id: String,
    #[serde(deserialize_with = "null")]
    name: String,
    #[serde(deserialize_with = "null")]
    created: String,
    #[serde(deserialize_with = "null")]
    path: String,
    #[serde(deserialize_with = "null")]
    args: Vec<String>,
    #[serde(deserialize_with = "null")]
    state: InspectState,
    #[serde(deserialize_with = "null")]
    restart_count: i64,
    #[serde(deserialize_with = "null")]
    pub config: Config,
    #[serde(deserialize_with = "null")]
    host_config: HostConfig,
    #[serde(deserialize_with = "null")]
    mounts: Vec<Mount>,
    #[serde(deserialize_with = "null")]
    network_settings: NetworkSettings,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct InspectState {
    #[serde(deserialize_with = "null")]
    running: bool,
    #[serde(deserialize_with = "null")]
    exit_code: i64,
    #[serde(deserialize_with = "null")]
    started_at: String,
    #[serde(deserialize_with = "null")]
    finished_at: String,
}

/// Has the values of the variables: no `Debug`.
#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Config {
    #[serde(deserialize_with = "null")]
    pub tty: bool,
    #[serde(deserialize_with = "null")]
    image: String,
    #[serde(deserialize_with = "null")]
    env: Vec<String>,
    /// Seconds. Negative waits forever.
    pub stop_timeout: Option<i64>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct HostConfig {
    #[serde(deserialize_with = "null")]
    restart_policy: RestartPolicy,
    #[serde(deserialize_with = "null")]
    tmpfs: BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct RestartPolicy {
    #[serde(deserialize_with = "null")]
    name: String,
}

impl Inspect {
    pub fn env(&self, name: &str) -> Option<&str> {
        self.config.env.iter().find_map(|entry| {
            let (key, value) = entry.split_once('=').unwrap_or((entry, ""));
            (key == name).then_some(value)
        })
    }

    pub fn detail(self) -> ContainerDetail {
        let started_at = millis(&self.state.started_at);
        let over = !self.state.running && started_at.is_some();
        let mut mounts: Vec<_> = self
            .mounts
            .into_iter()
            .map(|m| ContainerMount {
                source: if m.kind == "volume" && !m.name.is_empty() {
                    m.name
                } else {
                    m.source
                },
                kind: m.kind,
                target: m.destination,
                read_only: !m.writable,
            })
            .collect();
        // Those of `--tmpfs` are not in the list above.
        for (target, options) in self.host_config.tmpfs {
            if !mounts.iter().any(|m| m.target == target) {
                mounts.push(ContainerMount {
                    kind: "tmpfs".into(),
                    source: String::new(),
                    target,
                    read_only: options.split(',').any(|o| o == "ro"),
                });
            }
        }
        mounts.sort_by(|a, b| a.target.cmp(&b.target));
        let mut env: Vec<String> = self
            .config
            .env
            .iter()
            .map(|e| {
                e.split_once('=')
                    .map_or(e.as_str(), |(name, _)| name)
                    .to_owned()
            })
            .collect();
        env.sort();
        env.dedup();
        let networks = self.network_settings.networks.into_iter();
        ContainerDetail {
            id: self.id,
            name: self.name.trim_start_matches('/').to_owned(),
            image: self.config.image,
            command: std::iter::once(self.path)
                .filter(|p| !p.is_empty())
                .chain(self.args)
                .collect(),
            created_at: millis(&self.created).unwrap_or(0),
            started_at,
            // While it runs, the engine still has the end of the previous time.
            finished_at: millis(&self.state.finished_at).filter(|_| over),
            exit_code: over.then_some(self.state.exit_code),
            restart_policy: text(&self.host_config.restart_policy.name)
                .unwrap_or_else(|| "no".into()),
            restart_count: u32::try_from(self.restart_count).unwrap_or(0),
            env,
            mounts,
            networks: networks
                .map(|(network, endpoint)| ContainerAttachment {
                    network,
                    ip_address: endpoint.and_then(|e| text(&e.ip).or_else(|| text(&e.ipv6))),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Image {
    #[serde(deserialize_with = "null")]
    pub id: String,
    #[serde(deserialize_with = "null")]
    repo_tags: Vec<String>,
    #[serde(deserialize_with = "null")]
    size: i64,
    #[serde(deserialize_with = "null")]
    created: i64,
}

fn tags(all: Vec<String>) -> Vec<String> {
    let mut tags: Vec<_> = all.into_iter().filter(|t| !t.contains("<none>")).collect();
    tags.sort();
    tags.dedup();
    tags
}

impl Image {
    pub fn item(self, used: &Used) -> ContainerImage {
        ContainerImage {
            in_use: used.image(&self.id),
            tags: tags(self.repo_tags),
            size: u64::try_from(self.size).unwrap_or(0),
            created_at: seconds(self.created),
            id: self.id,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct ImageInspect {
    #[serde(deserialize_with = "null")]
    pub id: String,
    #[serde(deserialize_with = "null")]
    repo_tags: Vec<String>,
}

impl ImageInspect {
    pub fn tags(self) -> Vec<String> {
        tags(self.repo_tags)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Volumes {
    #[serde(deserialize_with = "null")]
    pub volumes: Vec<Volume>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Volume {
    #[serde(deserialize_with = "null")]
    name: String,
    #[serde(deserialize_with = "null")]
    driver: String,
    #[serde(deserialize_with = "null")]
    created_at: String,
    #[serde(deserialize_with = "null")]
    labels: Labels,
}

impl Volume {
    pub fn item(self, used: &Used) -> ContainerVolume {
        ContainerVolume {
            in_use: used.volumes.contains(&self.name),
            created_at: millis(&self.created_at),
            project: self.labels.get(PROJECT).cloned(),
            name: self.name,
            driver: self.driver,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Network {
    #[serde(deserialize_with = "null")]
    pub id: String,
    #[serde(deserialize_with = "null")]
    pub name: String,
    #[serde(deserialize_with = "null")]
    driver: String,
    #[serde(deserialize_with = "null")]
    labels: Labels,
}

impl Network {
    pub fn item(self, used: &Used) -> ContainerNetwork {
        let built_in = match self.name.as_str() {
            // Podman's own is called "podman", and "bridge" when it speaks as Docker.
            "bridge" | "host" | "none" | "podman" => true,
            "nat" => self.driver == "nat",
            _ => false,
        };
        ContainerNetwork {
            in_use: used.network(&self.id, &self.name),
            project: self.labels.get(PROJECT).cloned(),
            built_in,
            id: self.id,
            name: self.name,
            driver: self.driver,
        }
    }
}

/// What the containers use, also the stopped ones: they need it to start again.
#[derive(Debug, Default)]
pub(crate) struct Used {
    images: HashSet<String>,
    volumes: HashSet<String>,
    networks: HashSet<String>,
}

impl Used {
    pub fn by(containers: &[Summary]) -> Self {
        let mut used = Self::default();
        for container in containers {
            used.images.insert(bare(&container.image_id).to_owned());
            let volumes = container.mounts.iter().filter(|m| m.kind == "volume");
            used.volumes.extend(volumes.map(|m| m.name.clone()));
            for (name, endpoint) in &container.network_settings.networks {
                used.networks.insert(name.clone());
                // One that never started only has the name.
                let id = endpoint.iter().map(|e| e.network_id.clone());
                used.networks.extend(id.filter(|id| !id.is_empty()));
            }
        }
        used
    }
    pub fn image(&self, id: &str) -> bool {
        self.images.contains(bare(id))
    }
    pub fn volume(&self, name: &str) -> bool {
        self.volumes.contains(name)
    }
    pub fn network(&self, id: &str, name: &str) -> bool {
        self.networks.contains(id) || self.networks.contains(name)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Stats {
    #[serde(deserialize_with = "null")]
    pub read: String,
    /// Only on Windows containers, whose times are in units of 100 ns.
    #[serde(deserialize_with = "null")]
    pub num_procs: u32,
    #[serde(deserialize_with = "null")]
    pub cpu_stats: CpuStats,
    #[serde(deserialize_with = "null")]
    pub memory_stats: MemoryStats,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct CpuStats {
    #[serde(deserialize_with = "null")]
    pub cpu_usage: CpuUsage,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct CpuUsage {
    #[serde(deserialize_with = "null")]
    pub total_usage: u64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct MemoryStats {
    #[serde(deserialize_with = "null")]
    usage: u64,
    #[serde(deserialize_with = "null")]
    pub limit: u64,
    #[serde(deserialize_with = "null")]
    stats: BTreeMap<String, serde_json::Value>,
    /// Windows.
    #[serde(rename = "privateworkingset", deserialize_with = "null")]
    private: u64,
}

impl MemoryStats {
    /// Without the page cache, which the system takes back when it needs to: cgroup 1 and 2 give
    /// it different names.
    pub fn used(&self) -> u64 {
        let cache = ["total_inactive_file", "inactive_file"]
            .iter()
            .find_map(|k| self.stats.get(*k)?.as_u64())
            .filter(|cache| *cache < self.usage)
            .unwrap_or(0);
        self.usage.max(self.private) - cache
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Event {
    #[serde(rename = "Type", deserialize_with = "null")]
    pub kind: String,
    #[serde(rename = "Action", deserialize_with = "null")]
    pub action: String,
    #[serde(rename = "Actor", deserialize_with = "null")]
    pub actor: Actor,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Actor {
    #[serde(rename = "ID", deserialize_with = "null")]
    pub id: String,
}
