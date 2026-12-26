//! CPU, memory, disk, containers and services of a host, read over SSH.
mod command;
mod containers;
pub(crate) mod history;
mod logs;
mod system;
mod text;
mod units;

use crate::TelemetrySource;
use crate::source::unsupported;
use async_trait::async_trait;
use containers::{Container, readable_size};
use history::History;
use portopus_core::observe::*;
use portopus_core::ssh::SshChannels;
use portopus_core::{Error, ErrorCode, Result};
use std::sync::Arc;
use std::time::{Duration, Instant};
use system::{Counters, Reading};
use tokio::sync::Mutex;

/// Presets asked together share the reading.
const FRESH: Duration = Duration::from_secs(3);
/// An older sample would only give the average of a long period.
const RATE_WINDOW: Duration = Duration::from_secs(120);
const MAX_READINGS: usize = 10_000;
/// Of all containers together.
const MAX_CONTAINER_POINTS: usize = 200_000;
const MAX_SERIES: usize = 50;

/// The UI translates these names.
const PRESETS: [&str; 11] = [
    "cpu",
    "memory",
    "disk",
    "load",
    "network",
    "uptime",
    "processes",
    "containers",
    "containerCpu",
    "containerMemory",
    "failedUnits",
];

/// Outcome of the latest reading, which holds for a moment even when it failed.
#[derive(Default)]
struct Latest(Option<(Instant, Option<Error>)>);

impl Latest {
    fn fresh(&self) -> Option<Result<()>> {
        let (at, failure) = self.0.as_ref()?;
        (at.elapsed() < FRESH).then(|| failure.clone().map_or(Ok(()), Err))
    }

    fn set(&mut self, failure: Option<Error>) {
        self.0 = Some((Instant::now(), failure));
    }
}

struct SystemState {
    latest: Latest,
    os: String,
    before: Option<(Instant, Counters)>,
    readings: History<Reading>,
}

struct Usage {
    name: String,
    cpu: Option<f64>,
    memory: Option<f64>,
}

struct ContainerState {
    latest: Latest,
    now: Vec<Container>,
    /// One list per reading, and `MAX_CONTAINER_POINTS` in all.
    usage: History<Vec<Usage>>,
    per_reading: usize,
}

/// Lives as long as the host stays connected: it keeps the readings that make up the series.
pub struct HostSource {
    channels: Arc<dyn SshChannels>,
    system: Mutex<SystemState>,
    containers: Mutex<ContainerState>,
}

impl HostSource {
    pub fn new(channels: Arc<dyn SshChannels>) -> Self {
        Self {
            channels,
            system: Mutex::new(SystemState {
                latest: Latest::default(),
                os: String::new(),
                before: None,
                readings: History::new(MAX_READINGS),
            }),
            containers: Mutex::new(ContainerState {
                latest: Latest::default(),
                now: Vec::new(),
                usage: History::new(MAX_READINGS),
                per_reading: 0,
            }),
        }
    }

    pub async fn summary(&self) -> Result<HostSummary> {
        self.with_system(|state| {
            let last = state.readings.last();
            HostSummary {
                cpu: last.and_then(|r| r.cpu),
                memory: last.and_then(|r| r.memory),
                disk: last.and_then(|r| r.disks.first()).map(|(_, used)| *used),
            }
        })
        .await
    }

    /// Whoever arrives during a reading waits for it.
    async fn with_system<T>(&self, answer: impl FnOnce(&SystemState) -> T) -> Result<T> {
        let mut state = self.system.lock().await;
        match state.latest.fresh() {
            Some(outcome) => outcome?,
            None => {
                let before = state
                    .before
                    .as_ref()
                    .filter(|(at, _)| at.elapsed() < RATE_WINDOW)
                    .map(|(_, counters)| counters);
                match system::take(self.channels.as_ref(), before).await {
                    Ok(taken) => {
                        state.os = taken.os;
                        state.before = Some((Instant::now(), taken.counters));
                        state.readings.push(taken.at_ms, taken.reading);
                        state.latest.set(None);
                    }
                    Err(e) => {
                        state.latest.set(Some(e.clone()));
                        return Err(e);
                    }
                }
            }
        }
        Ok(answer(&state))
    }

    async fn with_containers<T>(&self, answer: impl FnOnce(&ContainerState) -> T) -> Result<T> {
        let mut state = self.containers.lock().await;
        match state.latest.fresh() {
            Some(outcome) => outcome?,
            None => match containers::list(self.channels.as_ref(), true).await {
                Ok((at_ms, now)) => {
                    let usage: Vec<Usage> = now
                        .iter()
                        .filter(|c| c.cpu.is_some() || c.memory.is_some())
                        .map(|c| Usage {
                            name: c.name.clone(),
                            cpu: c.cpu,
                            memory: c.memory,
                        })
                        .collect();
                    if usage.len() > state.per_reading {
                        state.per_reading = usage.len();
                        let max = MAX_CONTAINER_POINTS / usage.len();
                        state.usage.set_max(max.min(MAX_READINGS));
                    }
                    state.usage.push(at_ms, usage);
                    state.now = now;
                    state.latest.set(None);
                }
                Err(e) => {
                    state.latest.set(Some(e.clone()));
                    return Err(e);
                }
            },
        }
        Ok(answer(&state))
    }

    async fn system_series(
        &self,
        preset: &str,
        range: TimeRange,
        max_points: u32,
    ) -> Result<QueryResult> {
        self.with_system(|state| {
            let line = |name: &str, unit, value: &dyn Fn(&Reading) -> Option<f64>| {
                state.readings.series(name, unit, range, max_points, value)
            };
            let last = state.readings.last();
            let series = match preset {
                "cpu" => vec![line("cpu", Unit::Percent, &|r| r.cpu)],
                "memory" => {
                    let mut all = vec![line("memory", Unit::Percent, &|r| r.memory)];
                    if last.is_some_and(|r| r.swap.is_some()) {
                        all.push(line("swap", Unit::Percent, &|r| r.swap));
                    }
                    all
                }
                "load" => ["load1", "load5", "load15"]
                    .iter()
                    .enumerate()
                    .map(|(i, name)| line(name, Unit::None, &|r| r.load.map(|l| l[i])))
                    .collect(),
                "network" => vec![
                    line("received", Unit::BytesPerSecond, &|r| r.received),
                    line("sent", Unit::BytesPerSecond, &|r| r.sent),
                ],
                "uptime" => vec![line("uptime", Unit::Seconds, &|r| r.uptime)],
                // The fullest first, which is the one a number shows.
                _ => last
                    .map_or(&[][..], |r| r.disks.as_slice())
                    .iter()
                    .take(MAX_SERIES)
                    .map(|(mount, _)| {
                        let mut one = line(mount, Unit::Percent, &|r| {
                            r.disks.iter().find(|(m, _)| m == mount).map(|(_, u)| *u)
                        });
                        one.labels.insert("mount".into(), mount.clone());
                        one
                    })
                    .collect(),
            };
            QueryResult::Series { series }
        })
        .await
    }

    async fn container_series(
        &self,
        memory: bool,
        service: &str,
        range: TimeRange,
        max_points: u32,
    ) -> Result<QueryResult> {
        self.with_containers(|state| {
            let mut now: Vec<(&str, f64)> = state
                .now
                .iter()
                .filter(|c| wanted(c, service))
                .filter_map(|c| Some((c.name.as_str(), if memory { c.memory } else { c.cpu }?)))
                .collect();
            now.sort_by(|a, b| b.1.total_cmp(&a.1));
            let unit = if memory { Unit::Bytes } else { Unit::Percent };
            let series = now
                .iter()
                .take(MAX_SERIES)
                .map(|(name, _)| {
                    let value = |all: &Vec<Usage>| {
                        let one = all.iter().find(|u| u.name == *name)?;
                        if memory { one.memory } else { one.cpu }
                    };
                    let mut one = state.usage.series(name, unit, range, max_points, value);
                    one.labels.insert("container".into(), (*name).to_owned());
                    one
                })
                .collect();
            QueryResult::Series { series }
        })
        .await
    }

    async fn container_table(&self, service: &str, limit: u32) -> Result<QueryResult> {
        self.with_containers(|state| {
            let rows = state
                .now
                .iter()
                .filter(|c| wanted(c, service))
                .map(|c| {
                    vec![
                        Some(c.name.clone()),
                        Some(c.state.clone()),
                        Some(c.status.clone()),
                        c.cpu.map(|v| format!("{v:.1}")),
                        c.memory.map(readable_size),
                        c.restarts.map(|n| n.to_string()),
                        Some(c.image.clone()),
                    ]
                })
                .collect();
            let columns = [
                "name", "state", "status", "cpu %", "memory", "restarts", "image",
            ];
            table(&columns, rows, limit)
        })
        .await
    }
}

fn wanted(container: &Container, service: &str) -> bool {
    let name = service.trim();
    let name = name.strip_prefix("container:").unwrap_or(name);
    name.is_empty() || container.name == name
}

fn table(columns: &[&str], mut rows: Vec<Vec<Option<String>>>, limit: u32) -> QueryResult {
    let limit = limit.max(1) as usize;
    let truncated = rows.len() > limit;
    rows.truncate(limit);
    QueryResult::Table {
        columns: columns.iter().map(|c| (*c).to_owned()).collect(),
        rows,
        truncated,
    }
}

#[async_trait]
impl TelemetrySource for HostSource {
    async fn test(&self) -> Result<SourceInfo> {
        let description = self.with_system(|state| state.os.clone()).await?;
        Ok(SourceInfo { description })
    }

    async fn query(
        &self,
        query: &ObserveQuery,
        range: TimeRange,
        max_points: u32,
        limit: u32,
    ) -> Result<QueryResult> {
        if !query.expression.trim().is_empty() {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "a host only has ready-made queries",
            ));
        }
        let channels = self.channels.as_ref();
        let filters = &query.filters;
        match query.signal {
            Signal::Logs => {
                let lines = logs::logs(channels, filters, range, limit).await?;
                return Ok(QueryResult::Logs { lines });
            }
            Signal::Errors => {
                let groups = logs::errors(channels, filters, range, limit).await?;
                return Ok(QueryResult::Errors { groups });
            }
            Signal::Metrics => {}
            Signal::Traces | Signal::Alerts => return Err(unsupported()),
        }
        match query.preset.as_str() {
            "cpu" | "memory" | "disk" | "load" | "network" | "uptime" => {
                self.system_series(&query.preset, range, max_points).await
            }
            "containerCpu" | "containerMemory" => {
                let memory = query.preset == "containerMemory";
                self.container_series(memory, &filters.service, range, max_points)
                    .await
            }
            "containers" => self.container_table(&filters.service, limit).await,
            "processes" => {
                let rows = system::processes(channels)
                    .await?
                    .into_iter()
                    .map(|p| {
                        vec![
                            Some(p.name),
                            Some(format!("{:.1}", p.cpu)),
                            Some(format!("{:.1}", p.memory)),
                            Some(p.user),
                            Some(p.pid.to_string()),
                        ]
                    })
                    .collect();
                Ok(table(
                    &["name", "cpu %", "memory %", "user", "pid"],
                    rows,
                    limit,
                ))
            }
            "failedUnits" => {
                let rows = units::list(channels, units::FAILED)
                    .await?
                    .into_iter()
                    .map(|u| vec![Some(u.name), Some(u.sub), Some(u.description)])
                    .collect();
                Ok(table(&["unit", "state", "description"], rows, limit))
            }
            _ => Err(Error::invalid("the widget has no query")),
        }
    }

    async fn catalog(&self, request: &CatalogRequest) -> Result<Vec<CatalogItem>> {
        Ok(match request.kind {
            CatalogKind::Presets => PRESETS
                .iter()
                .map(|id| CatalogItem {
                    id: (*id).to_owned(),
                    signal: Some(Signal::Metrics),
                    ..CatalogItem::default()
                })
                .collect(),
            CatalogKind::Services => self
                .resources("")
                .await?
                .into_iter()
                .map(|r| CatalogItem {
                    id: r.id,
                    name: r.name,
                    detail: r.detail,
                    signal: None,
                })
                .collect(),
            _ => Vec::new(),
        })
    }

    /// Containers and services. A host with only one of them is normal.
    async fn resources(&self, _text: &str) -> Result<Vec<Resource>> {
        let channels = self.channels.as_ref();
        let (containers, units) = tokio::join!(
            containers::list(channels, false),
            units::list(channels, units::SERVICES)
        );
        let mut found = Vec::new();
        let mut failures = Vec::new();
        match containers {
            Ok((_, all)) => found.extend(all.into_iter().map(|c| Resource {
                id: format!("container:{}", c.name),
                name: c.name,
                kind: ResourceKind::Container,
                detail: c.state,
                ..Resource::default()
            })),
            Err(e) => failures.push(e),
        }
        match units {
            Ok(all) => {
                found.extend(
                    all.into_iter()
                        .filter(|u| u.load != "not-found")
                        .map(|u| Resource {
                            id: format!("unit:{}", u.name),
                            name: u.name,
                            kind: ResourceKind::Unit,
                            detail: u.sub,
                            ..Resource::default()
                        }),
                )
            }
            Err(e) => failures.push(e),
        }
        // Not having docker or systemd is not a failure.
        failures.retain(|e| e.code != ErrorCode::Unsupported);
        match failures.pop() {
            Some(e) if found.is_empty() => Err(e),
            _ => Ok(found),
        }
    }

    async fn error(&self, id: &str, range: TimeRange) -> Result<ErrorDetail> {
        logs::error(self.channels.as_ref(), id, range).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::DirectChannels;
    use command::line;

    fn last_hour() -> TimeRange {
        let to_ms = history::now_ms();
        TimeRange {
            from_ms: to_ms - 3_600_000,
            to_ms,
        }
    }

    fn start(script: &str) -> String {
        line(script, &[]).trim_end_matches(" sh").to_owned()
    }

    fn source<const N: usize>(
        commands: [(&str, u32, &str); N],
    ) -> (Arc<DirectChannels>, HostSource) {
        let commands = commands.map(|(script, code, out)| (start(script), code, out));
        let commands = commands.each_ref().map(|(s, c, o)| (s.as_str(), *c, *o));
        let channels = Arc::new(DirectChannels::with_commands(commands));
        (channels.clone(), HostSource::new(channels))
    }

    async fn ask(source: &HostSource, preset: &str) -> Result<QueryResult> {
        let query = ObserveQuery {
            preset: preset.into(),
            ..ObserveQuery::default()
        };
        source.query(&query, last_hour(), 100, 2).await
    }

    fn series(result: QueryResult) -> Vec<Series> {
        match result {
            QueryResult::Series { series } => series,
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn presets_together_share_one_reading() {
        let (channels, host) = source([(system::READING, 0, system::tests::DEBIAN)]);
        let (cpu, disk, load, summary) = tokio::join!(
            ask(&host, "cpu"),
            ask(&host, "disk"),
            ask(&host, "load"),
            host.summary()
        );
        assert_eq!(channels.ran().len(), 1);
        assert!(channels.ran()[0].ends_with(" sh '2'"));
        let cpu = series(cpu.unwrap());
        // The clock of the sample is in the past: the point has the time of the host.
        assert_eq!(cpu[0].points, [(1_765_000_001_000, Some(25.0))]);
        let disk = series(disk.unwrap());
        assert_eq!((disk[0].name.as_str(), disk.len()), ("/srv/my data", 3));
        assert_eq!(series(load.unwrap()).len(), 3);
        let summary = summary.unwrap();
        assert_eq!((summary.cpu, summary.disk), (Some(25.0), Some(80.0)));
        assert_eq!(
            host.test().await.unwrap().description,
            "Linux 6.1.0-28-amd64"
        );
    }

    #[tokio::test]
    async fn containers_in_a_table_and_in_series() {
        let (channels, host) = source([(containers::CONTAINERS, 0, containers::tests::DOCKER)]);
        let QueryResult::Table { columns, rows, .. } = ask(&host, "containers").await.unwrap()
        else {
            panic!()
        };
        assert_eq!((columns.len(), rows.len()), (7, 2));
        assert_eq!(rows[0][4].as_deref(), Some("19.5 MiB"));
        assert_eq!(rows[1][5].as_deref(), Some("7"));
        let cpu = series(ask(&host, "containerCpu").await.unwrap());
        assert_eq!((cpu.len(), cpu[0].points[0].1), (1, Some(12.5)));
        assert_eq!(channels.ran().len(), 1);
    }

    #[tokio::test]
    async fn docker_denied_does_not_hide_the_units() {
        let denied = "permission denied while trying to connect to the Docker daemon socket";
        let (channels, host) = source([
            (containers::CONTAINERS, 1, denied),
            (units::UNITS, 0, units::tests::SAMPLE),
        ]);
        let e = ask(&host, "containers").await.unwrap_err();
        assert_eq!(e.code, ErrorCode::PermissionDenied);
        // The failure also holds for the presets asked together.
        assert!(ask(&host, "containerCpu").await.is_err());
        assert_eq!(channels.ran().len(), 1);
        let found = host.resources("").await.unwrap();
        let ids: Vec<&str> = found.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["unit:cron.service", "unit:nginx.service"]);
    }

    #[tokio::test]
    async fn neither_docker_nor_systemd() {
        let (_, host) = source([]);
        let e = ask(&host, "containers").await.unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
        assert_eq!(e.message, "docker is not installed on this host");
        assert!(host.resources("").await.unwrap().is_empty());
        assert_eq!(
            ask(&host, "cpu").await.unwrap_err().code,
            ErrorCode::Unsupported
        );
        assert_eq!(
            ask(&host, "nope").await.unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn nothing_asks_for_more_rights_or_changes_the_host() {
        for script in [
            system::READING,
            system::PROCESSES,
            containers::CONTAINERS,
            units::UNITS,
            logs::CONTAINER_LOGS,
            logs::JOURNAL,
        ] {
            for word in ["sudo", " rm ", " kill", "restart ", " > /", "exec "] {
                assert!(!script.contains(word), "{word}: {script}");
            }
        }
    }
}
