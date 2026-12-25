//! Docker and Podman engines that are known: where they were found, their state and how to reach
//! them. What was found in WSL and on hosts is remembered in a file of this computer, so that
//! looking for engines never has to turn a distribution on or connect to a host.
use crate::observe::OpenHost;
use crate::state::{Connector, lock};
use async_trait::async_trait;
use futures::StreamExt;
use hostdeck_containers::{Dial, Distro, Engine, Found, LocalDial, RemoteDial, StdioDial};
use hostdeck_core::containers::*;
use hostdeck_core::model::Host;
use hostdeck_core::ssh::{ConnectionState, SshChannels, TerminalSize};
use hostdeck_core::{Error, ErrorCode, Result};
use hostdeck_ssh::LocalTerminalOptions;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// Only joins requests that come together: the interface already spaces the ones it makes by itself,
/// and who has just turned the engine on must see it when asking again.
const MIN_INTERVAL: Duration = Duration::from_secs(2);
const DETECT_TIMEOUT: Duration = Duration::from_secs(15);
const HOSTS_AT_ONCE: usize = 8;
/// Without quotes, backslashes or `$`: it goes through `wsl.exe` and the shell of the host.
const SHELL: &str = "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi";

/// What the registry needs from the outside.
#[async_trait]
pub trait Places: Send + Sync + 'static {
    async fn local(&self, cancel: &CancellationToken) -> Result<Vec<Found>>;
    async fn distros(&self, cancel: &CancellationToken) -> Result<Vec<Distro>>;
    async fn wsl(&self, distro: &str, cancel: &CancellationToken) -> Result<Vec<Found>>;
    /// Never connects.
    async fn host(&self, host_id: &str, cancel: &CancellationToken) -> Result<Vec<Found>>;
    /// Saved hosts. Fails with the vault locked.
    async fn hosts(&self) -> Result<HashSet<String>>;
    fn connected(&self) -> HashSet<String>;
    /// Connects if needed, which may ask the user something.
    async fn open(&self, host_id: &str, cancel: &CancellationToken)
    -> Result<Arc<dyn SshChannels>>;
}

struct System(Arc<Connector>);

impl System {
    fn channels(&self, host_id: &str) -> OpenHost {
        OpenHost {
            connector: self.0.clone(),
            host_id: host_id.to_owned(),
        }
    }
}

#[async_trait]
impl Places for System {
    async fn local(&self, cancel: &CancellationToken) -> Result<Vec<Found>> {
        hostdeck_containers::detect_local(cancel).await
    }
    async fn distros(&self, cancel: &CancellationToken) -> Result<Vec<Distro>> {
        hostdeck_containers::wsl_distros(cancel).await
    }
    async fn wsl(&self, distro: &str, cancel: &CancellationToken) -> Result<Vec<Found>> {
        hostdeck_containers::detect_wsl(distro, cancel).await
    }
    async fn host(&self, host_id: &str, cancel: &CancellationToken) -> Result<Vec<Found>> {
        hostdeck_containers::detect_remote(&self.channels(host_id), cancel).await
    }
    async fn hosts(&self) -> Result<HashSet<String>> {
        let hosts = self.0.store.list::<Host>().await?;
        Ok(hosts.into_iter().map(|h| h.id).collect())
    }
    fn connected(&self) -> HashSet<String> {
        self.0
            .ssh
            .connections()
            .into_iter()
            .filter(|c| matches!(c.state, ConnectionState::Connected))
            .map(|c| c.host_id)
            .collect()
    }
    async fn open(
        &self,
        host_id: &str,
        cancel: &CancellationToken,
    ) -> Result<Arc<dyn SshChannels>> {
        self.0.open(host_id, cancel).await?;
        Ok(Arc::new(self.channels(host_id)))
    }
}

#[derive(Clone, Default)]
struct Entry {
    /// `None` until it is seen in this run of the app.
    state: Option<ContainerEngineState>,
    version: Option<String>,
    local: Option<LocalDial>,
    program: Option<String>,
}

#[derive(Default)]
struct Known {
    entries: BTreeMap<ContainerSource, Entry>,
    /// Distributions that are on.
    running: HashSet<String>,
}

impl Known {
    /// Tolerates anything: at worst the engines are found again.
    fn parse(text: &str) -> Self {
        let saved: Vec<serde_json::Value> = serde_json::from_str(text).unwrap_or_else(|e| {
            tracing::warn!("saved container engines: line {}: ignored", e.line());
            Vec::new()
        });
        let entries = saved
            .into_iter()
            .filter_map(|v| serde_json::from_value::<ContainerSource>(v).ok())
            .filter(|s| s.place != ContainerPlace::Local)
            .map(|s| (s, Entry::default()))
            .collect();
        Self {
            entries,
            running: HashSet::new(),
        }
    }

    fn to_save(&self) -> Vec<ContainerSource> {
        let elsewhere = |s: &&ContainerSource| s.place != ContainerPlace::Local;
        self.entries.keys().filter(elsewhere).cloned().collect()
    }

    fn list(&self, connected: &HashSet<String>) -> Vec<ContainerEngineInfo> {
        let awake = |place: &ContainerPlace| match place {
            ContainerPlace::Local => true,
            ContainerPlace::Wsl { distro } => self.running.contains(distro),
            ContainerPlace::Host { host_id } => connected.contains(host_id),
        };
        self.entries
            .iter()
            .map(|(source, entry)| {
                let state = entry
                    .state
                    .filter(|_| awake(&source.place))
                    .unwrap_or(ContainerEngineState::Asleep);
                let version = entry
                    .version
                    .clone()
                    .filter(|_| state == ContainerEngineState::Ready);
                ContainerEngineInfo {
                    source: source.clone(),
                    state,
                    version,
                }
            })
            .collect()
    }

    /// Everything there is in a place.
    fn replace(&mut self, place: &ContainerPlace, found: Vec<Found>) {
        self.entries.retain(|s, _| s.place != *place);
        for f in found {
            let source = ContainerSource {
                place: place.clone(),
                engine: f.engine,
            };
            let entry = Entry {
                state: Some(f.state),
                version: f.version,
                local: f.local,
                program: f.program,
            };
            self.entries.insert(source, entry);
        }
    }

    fn set_distros(&mut self, distros: &[Distro]) {
        self.entries.retain(|s, _| match &s.place {
            ContainerPlace::Wsl { distro } => distros.iter().any(|d| d.name == *distro),
            _ => true,
        });
        let on = distros.iter().filter(|d| d.running);
        self.running = on.map(|d| d.name.clone()).collect();
    }

    fn keep_hosts(&mut self, hosts: &HashSet<String>) {
        self.entries.retain(|s, _| match &s.place {
            ContainerPlace::Host { host_id } => hosts.contains(host_id),
            _ => true,
        });
    }
}

/// What an engine that stopped answering says about its state. `None` when the error is about
/// something else.
fn state_after(error: &Error) -> Option<ContainerEngineState> {
    match error.code {
        ErrorCode::PermissionDenied => Some(ContainerEngineState::Denied),
        // The last two: the distribution or the program are gone, which the next look confirms.
        ErrorCode::Network
        | ErrorCode::Timeout
        | ErrorCode::Io
        | ErrorCode::NotFound
        | ErrorCode::Unsupported => Some(ContainerEngineState::Stopped),
        _ => None,
    }
}

pub struct Containers {
    places: Arc<dyn Places>,
    file: PathBuf,
    interval: Duration,
    known: Mutex<Known>,
    engines: Mutex<HashMap<ContainerSource, Engine>>,
    /// End of the last refresh. Held during one, so that whoever arrives shares it.
    refreshed: tokio::sync::Mutex<Option<Instant>>,
    /// What the file has.
    saved: tokio::sync::Mutex<Vec<ContainerSource>>,
    changes: watch::Sender<Vec<ContainerEngineInfo>>,
    stop: CancellationToken,
}

impl Containers {
    pub fn new(connector: Arc<Connector>, file: PathBuf) -> Arc<Self> {
        Self::with(Arc::new(System(connector)), file, MIN_INTERVAL)
    }

    fn with(places: Arc<dyn Places>, file: PathBuf, interval: Duration) -> Arc<Self> {
        let known = match std::fs::read(&file) {
            Ok(bytes) => Known::parse(&String::from_utf8_lossy(&bytes)),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!("saved container engines not read: {e}");
                }
                Known::default()
            }
        };
        let saved = known.to_save();
        let first = known.list(&HashSet::new());
        Arc::new(Self {
            places,
            file,
            interval,
            known: Mutex::new(known),
            engines: Mutex::default(),
            refreshed: tokio::sync::Mutex::default(),
            saved: tokio::sync::Mutex::new(saved),
            changes: watch::Sender::new(first),
            stop: CancellationToken::new(),
        })
    }

    pub fn list(&self) -> Vec<ContainerEngineInfo> {
        let connected = self.places.connected();
        lock(&self.known).list(&connected)
    }

    pub fn subscribe(&self) -> watch::Receiver<Vec<ContainerEngineInfo>> {
        self.changes.subscribe()
    }

    pub fn stop(&self) {
        self.stop.cancel();
    }

    fn publish(&self) {
        self.changes.send_if_modified(|last| {
            let now = self.list();
            let changed = *last != now;
            *last = now;
            changed
        });
    }

    async fn changed(&self) {
        self.publish();
        if let Err(e) = self.save().await {
            tracing::warn!("container engines not saved: {}", e.message);
        }
    }

    async fn save(&self) -> Result<()> {
        let mut saved = self.saved.lock().await;
        let now = lock(&self.known).to_save();
        if *saved == now {
            return Ok(());
        }
        let (file, data) = (self.file.clone(), serde_json::to_vec(&now)?);
        tokio::task::spawn_blocking(move || write(&file, &data))
            .await
            .map_err(|e| Error::internal(format!("task failed: {e}")))??;
        *saved = now;
        Ok(())
    }

    /// Looks again everywhere that is on, unless it was done a moment ago.
    pub async fn refresh(&self) {
        let mut last = self.refreshed.lock().await;
        if last.is_some_and(|at| at.elapsed() < self.interval) {
            return;
        }
        let hosts = async {
            self.prune_hosts().await;
            let connected = self.places.connected();
            futures::stream::iter(connected)
                .for_each_concurrent(HOSTS_AT_ONCE, |id| async move {
                    self.detect_host(&id).await;
                })
                .await;
        };
        let wsl = async {
            let running = self.look_at_distros().await;
            futures::future::join_all(running.into_iter().map(|distro| async move {
                let found = self.places.wsl(&distro, &self.stop);
                self.detect(
                    ContainerPlace::Wsl {
                        distro: distro.clone(),
                    },
                    found,
                )
                .await;
            }))
            .await;
        };
        tokio::join!(self.detect_local(), wsl, hosts);
        *last = Some(Instant::now());
    }

    /// Keeps what was known if it fails, and only then.
    async fn detect(&self, place: ContainerPlace, found: impl Future<Output = Result<Vec<Found>>>) {
        match in_time(found).await {
            Ok(found) => {
                let before = self.local_dials();
                lock(&self.known).replace(&place, found);
                if place == ContainerPlace::Local && self.local_dials() != before {
                    self.forget_engines(&place);
                }
                self.changed().await;
            }
            Err(e) => tracing::debug!("container engines not detected: {}", e.message),
        }
    }

    async fn detect_local(&self) {
        self.detect(ContainerPlace::Local, self.places.local(&self.stop))
            .await;
    }

    /// Does nothing if the host is not connected.
    pub async fn detect_host(&self, host_id: &str) {
        if !self.places.connected().contains(host_id) {
            return;
        }
        let place = ContainerPlace::Host {
            host_id: host_id.to_owned(),
        };
        self.detect(place, self.places.host(host_id, &self.stop))
            .await;
        // It may have been deleted meanwhile.
        self.prune_hosts().await;
    }

    /// Updates which distributions exist and are on, and returns the latter.
    async fn look_at_distros(&self) -> Vec<String> {
        match in_time(self.places.distros(&self.stop)).await {
            Ok(distros) => {
                lock(&self.known).set_distros(&distros);
                self.changed().await;
                let on = distros.into_iter().filter(|d| d.running);
                on.map(|d| d.name).collect()
            }
            Err(e) => {
                tracing::debug!("WSL distributions not listed: {}", e.message);
                Vec::new()
            }
        }
    }

    /// Forgets the engines of deleted hosts.
    pub async fn prune_hosts(&self) {
        let any = |s: &ContainerSource| matches!(s.place, ContainerPlace::Host { .. });
        if !lock(&self.known).entries.keys().any(any) {
            return;
        }
        if let Ok(hosts) = self.places.hosts().await {
            lock(&self.known).keep_hosts(&hosts);
            self.changed().await;
        }
    }

    /// The connection of a host changed. Channels of an earlier one are of no use, and the host may
    /// now have another address.
    pub fn connection_changed(&self, host_id: &str, connected: bool) {
        if !connected {
            self.forget_engines(&ContainerPlace::Host {
                host_id: host_id.to_owned(),
            });
        }
        self.publish();
    }

    fn forget_engines(&self, place: &ContainerPlace) {
        lock(&self.engines).retain(|s, _| s.place != *place);
    }

    fn local_dials(&self) -> Vec<(ContainerEngine, Option<LocalDial>)> {
        let known = lock(&self.known);
        let local = known
            .entries
            .iter()
            .filter(|(s, _)| s.place == ContainerPlace::Local);
        local.map(|(s, e)| (s.engine, e.local.clone())).collect()
    }

    /// Engine of this computer. Looks again when nobody did or it had no address.
    async fn local(&self, engine: ContainerEngine) -> Result<Entry> {
        let source = ContainerSource {
            place: ContainerPlace::Local,
            engine,
        };
        let find = || lock(&self.known).entries.get(&source).cloned();
        if let Some(entry) = find().filter(|e| e.local.is_some()) {
            return Ok(entry);
        }
        self.detect_local().await;
        find().ok_or_else(|| Error::not_found("container engine"))
    }

    /// Turns the distribution on or connects to the host: only for what the user chose.
    pub async fn engine(
        &self,
        source: &ContainerSource,
        cancel: &CancellationToken,
    ) -> Result<Engine> {
        let dial: Arc<dyn Dial> = match &source.place {
            ContainerPlace::Local => {
                let entry = self.local(source.engine).await?;
                Arc::new(entry.local.ok_or_else(|| {
                    Error::new(ErrorCode::Network, "the container engine is not running")
                })?)
            }
            ContainerPlace::Wsl { distro } => Arc::new(StdioDial::wsl(distro, source.engine)),
            ContainerPlace::Host { host_id } => Arc::new(RemoteDial {
                channels: self.places.open(host_id, cancel).await?,
                engine: source.engine,
            }),
        };
        Ok(lock(&self.engines)
            .entry(source.clone())
            .or_insert_with(|| Engine::new(dial))
            .clone())
    }

    /// An engine being followed answered.
    pub fn answered(self: &Arc<Self>, source: &ContainerSource, engine: &Engine) {
        let version = {
            let mut known = lock(&self.known);
            if let ContainerPlace::Wsl { distro } = &source.place {
                known.running.insert(distro.clone());
            }
            let entry = known.entries.entry(source.clone()).or_default();
            entry.state = Some(ContainerEngineState::Ready);
            entry.version.clone()
        };
        self.publish();
        let (this, source, engine) = (self.clone(), source.clone(), engine.clone());
        tokio::spawn(async move {
            if version.is_none()
                && let Ok(version) = in_time(engine.version(&this.stop)).await
                && let Some(entry) = lock(&this.known).entries.get_mut(&source)
            {
                entry.version = Some(version);
            }
            this.changed().await;
        });
    }

    /// An engine being followed could not be reached or stopped answering.
    pub fn failed(self: &Arc<Self>, source: &ContainerSource, error: &Error) {
        let Some(state) = state_after(error) else {
            return;
        };
        let this = self.clone();
        match &source.place {
            // The cause may be the connection and not the engine, and it takes a moment to know.
            ContainerPlace::Host { host_id } if state != ContainerEngineState::Denied => {
                let host_id = host_id.clone();
                tokio::spawn(async move { this.detect_host(&host_id).await });
                return;
            }
            ContainerPlace::Wsl { .. } => {
                tokio::spawn(async move { this.look_at_distros().await });
            }
            _ => {}
        }
        if let Some(entry) = lock(&self.known).entries.get_mut(source) {
            entry.state = Some(state);
            entry.version = None;
        }
        self.publish();
    }

    /// Terminal in a container of this computer or of WSL.
    pub async fn local_terminal(
        &self,
        source: &ContainerSource,
        container_id: &str,
        size: TerminalSize,
    ) -> Result<LocalTerminalOptions> {
        let command = exec_command(source.engine, container_id)?;
        let (program, args, env) = match &source.place {
            ContainerPlace::Local => {
                let entry = self.local(source.engine).await?;
                let program = entry.program.ok_or_else(|| {
                    let name = program(source.engine);
                    let message = format!("the program {name} was not found on this computer");
                    Error::new(ErrorCode::Unsupported, message)
                })?;
                let env = entry.local.map(|l| address(source.engine, &l.path));
                (program, command[1..].to_vec(), env.unwrap_or_default())
            }
            ContainerPlace::Wsl { distro } => {
                let mut args = vec!["-d".to_owned(), distro.clone(), "-e".to_owned()];
                args.extend(command);
                ("wsl.exe".to_owned(), args, Vec::new())
            }
            ContainerPlace::Host { .. } => {
                return Err(Error::internal("a host is not reached from here"));
            }
        };
        Ok(LocalTerminalOptions {
            size,
            program: Some(program),
            args,
            env,
            ..LocalTerminalOptions::default()
        })
    }
}

async fn in_time<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(DETECT_TIMEOUT, work)
        .await
        .unwrap_or_else(|_| Err(Error::new(ErrorCode::Timeout, "no answer in time")))
}

/// Through a partial file, so that a failure never leaves half a file.
fn write(file: &Path, data: &[u8]) -> Result<()> {
    let partial = file.with_extension("partial");
    let mut out = std::fs::File::create(&partial)?;
    out.write_all(data)?;
    out.sync_all()?;
    drop(out);
    std::fs::rename(&partial, file)?;
    Ok(())
}

/// The ids come from the engine, which may be on a hostile host, and end up in command lines.
pub fn check_id(id: &str) -> Result<()> {
    let inside = |b: u8| b.is_ascii_alphanumeric() || b"_.-".contains(&b);
    if id.starts_with(|c: char| c.is_ascii_alphanumeric()) && id.bytes().all(inside) {
        return Ok(());
    }
    Err(Error::invalid("not the id of a container"))
}

fn program(engine: ContainerEngine) -> &'static str {
    match engine {
        ContainerEngine::Docker => "docker",
        ContainerEngine::Podman => "podman",
    }
}

/// Opens bash in a container, or sh if there is no bash.
fn exec_command(engine: ContainerEngine, container_id: &str) -> Result<Vec<String>> {
    check_id(container_id)?;
    let command = [
        program(engine),
        "exec",
        "-it",
        container_id,
        "sh",
        "-c",
        SHELL,
    ];
    Ok(command.map(str::to_owned).to_vec())
}

/// The same on a host, whose PATH without a login lacks the folders where macOS and rootless Docker
/// keep the programs. They are the ones `hostdeck-containers` looks in.
pub fn remote_exec_command(engine: ContainerEngine, container_id: &str) -> Result<Vec<String>> {
    let script = concat!(
        "PATH=\"$PATH:/usr/local/bin:/opt/homebrew/bin:/opt/podman/bin:$HOME/bin:$HOME/.docker/bin",
        ":$HOME/.orbstack/bin:$HOME/.rd/bin\"; export PATH; exec \"$@\""
    );
    let mut command = ["sh", "-c", script, "sh"].map(str::to_owned).to_vec();
    command.extend(exec_command(engine, container_id)?);
    Ok(command)
}

/// Points the program to the engine that was detected, whatever its configuration says.
fn address(engine: ContainerEngine, path: &str) -> Vec<(String, OsString)> {
    let pipe = path.starts_with(r"\\") || path.starts_with("//");
    let url = if pipe {
        format!("npipe://{}", path.replace('\\', "/"))
    } else {
        format!("unix://{path}")
    };
    // An empty context makes `docker` use the address.
    let mut env = vec![
        ("DOCKER_HOST".to_owned(), url.clone().into()),
        ("DOCKER_CONTEXT".to_owned(), OsString::new()),
    ];
    // Podman does not accept named pipes; on Windows it finds its machine by itself.
    if engine == ContainerEngine::Podman && !pipe {
        env.push(("CONTAINER_HOST".to_owned(), url.into()));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use hostdeck_core::ssh::{BoxStream, RemoteProcess};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// `None` fails.
    #[derive(Default)]
    struct Fake {
        local: Mutex<Option<Vec<Found>>>,
        distros: Mutex<Option<Vec<Distro>>>,
        wsl: Mutex<Option<Vec<Found>>>,
        host: Mutex<Option<Vec<Found>>>,
        hosts: Mutex<Option<HashSet<String>>>,
        connected: Mutex<HashSet<String>>,
        looks: AtomicUsize,
        wsl_asked: Mutex<Vec<String>>,
    }

    fn answer<T: Clone>(value: &Mutex<Option<T>>) -> Result<T> {
        lock(value)
            .clone()
            .ok_or_else(|| Error::new(ErrorCode::Timeout, "no answer"))
    }

    struct NoChannels;
    #[async_trait]
    impl SshChannels for NoChannels {
        async fn open_subsystem(&self, _: &str) -> Result<BoxStream> {
            Err(Error::cancelled())
        }
        async fn open_tcp(&self, _: &str, _: u16) -> Result<BoxStream> {
            Err(Error::cancelled())
        }
        async fn exec(&self, _: &str) -> Result<RemoteProcess> {
            Err(Error::cancelled())
        }
    }

    #[async_trait]
    impl Places for Fake {
        async fn local(&self, _: &CancellationToken) -> Result<Vec<Found>> {
            self.looks.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(20)).await;
            answer(&self.local)
        }
        async fn distros(&self, _: &CancellationToken) -> Result<Vec<Distro>> {
            answer(&self.distros)
        }
        async fn wsl(&self, distro: &str, _: &CancellationToken) -> Result<Vec<Found>> {
            lock(&self.wsl_asked).push(distro.to_owned());
            answer(&self.wsl)
        }
        async fn host(&self, _: &str, _: &CancellationToken) -> Result<Vec<Found>> {
            answer(&self.host)
        }
        async fn hosts(&self) -> Result<HashSet<String>> {
            answer(&self.hosts)
        }
        fn connected(&self) -> HashSet<String> {
            lock(&self.connected).clone()
        }
        async fn open(&self, _: &str, _: &CancellationToken) -> Result<Arc<dyn SshChannels>> {
            Ok(Arc::new(NoChannels))
        }
    }

    fn found(state: ContainerEngineState) -> Found {
        Found {
            engine: ContainerEngine::Docker,
            state,
            version: (state == ContainerEngineState::Ready).then(|| "29.1.3".into()),
            local: None,
            program: None,
        }
    }
    fn distro(name: &str, running: bool) -> Distro {
        Distro {
            name: name.into(),
            running,
        }
    }
    fn on(place: ContainerPlace) -> ContainerSource {
        ContainerSource {
            place,
            engine: ContainerEngine::Docker,
        }
    }
    fn wsl(distro: &str) -> ContainerSource {
        on(ContainerPlace::Wsl {
            distro: distro.into(),
        })
    }
    fn host(host_id: &str) -> ContainerSource {
        on(ContainerPlace::Host {
            host_id: host_id.into(),
        })
    }
    fn ids(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|i| (*i).to_owned()).collect()
    }
    fn set<T>(value: &Mutex<T>, to: T) {
        *lock(value) = to;
    }

    struct Setup {
        fake: Arc<Fake>,
        registry: Arc<Containers>,
        dir: tempfile::TempDir,
    }
    impl Setup {
        /// Docker ready in the distribution `on` and on the host `h`; `off` was never seen.
        async fn new() -> Self {
            let ready = || Mutex::new(Some(vec![found(ContainerEngineState::Ready)]));
            let fake = Arc::new(Fake {
                local: Mutex::new(Some(Vec::new())),
                distros: Mutex::new(Some(vec![distro("on", true), distro("off", false)])),
                wsl: ready(),
                host: ready(),
                hosts: Mutex::new(Some(ids(&["h"]))),
                connected: Mutex::new(ids(&["h"])),
                ..Fake::default()
            });
            let dir = tempfile::tempdir().unwrap();
            let this = Self {
                registry: Self::open(&fake, dir.path(), Duration::ZERO),
                fake,
                dir,
            };
            this.registry.refresh().await;
            this
        }
        fn open(fake: &Arc<Fake>, dir: &Path, interval: Duration) -> Arc<Containers> {
            Containers::with(fake.clone(), dir.join("containers.json"), interval)
        }
        fn states(&self) -> Vec<(ContainerSource, ContainerEngineState)> {
            let list = self.registry.list();
            list.into_iter().map(|e| (e.source, e.state)).collect()
        }
        fn again(&self) -> Arc<Containers> {
            Self::open(&self.fake, self.dir.path(), Duration::ZERO)
        }
    }

    use ContainerEngineState::{Asleep, Denied, Ready, Stopped};

    #[tokio::test]
    async fn what_is_off_is_remembered_and_never_turned_on() {
        let s = Setup::new().await;
        assert_eq!(s.states(), [(wsl("on"), Ready), (host("h"), Ready)]);
        assert_eq!(*lock(&s.fake.wsl_asked), ["on"]);

        set(&s.fake.distros, Some(vec![distro("on", false)]));
        set(&s.fake.connected, HashSet::new());
        s.registry.refresh().await;
        assert_eq!(s.states(), [(wsl("on"), Asleep), (host("h"), Asleep)]);
        assert!(s.registry.list().iter().all(|e| e.version.is_none()));
        assert_eq!(lock(&s.fake.wsl_asked).len(), 1);

        // Another run of the app, before looking anywhere.
        let list = s.again().list();
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|e| e.state == Asleep));
    }

    #[tokio::test]
    async fn a_failure_keeps_and_a_success_forgets() {
        let s = Setup::new().await;
        for gone in [&s.fake.wsl, &s.fake.host] {
            set(gone, None);
        }
        set(&s.fake.hosts, None);
        s.registry.refresh().await;
        assert_eq!(s.states(), [(wsl("on"), Ready), (host("h"), Ready)]);

        set(&s.fake.distros, None);
        s.registry.refresh().await;
        assert_eq!(s.states().len(), 2);

        set(&s.fake.distros, Some(vec![distro("on", true)]));
        set(&s.fake.wsl, Some(Vec::new()));
        set(&s.fake.host, Some(vec![found(Stopped)]));
        s.registry.refresh().await;
        assert_eq!(s.states(), [(host("h"), Stopped)]);
        assert_eq!(s.again().list().len(), 1);
    }

    #[tokio::test]
    async fn deleted_hosts_and_distributions_disappear() {
        let s = Setup::new().await;
        set(&s.fake.distros, Some(vec![distro("off", false)]));
        set(&s.fake.hosts, Some(HashSet::new()));
        s.registry.prune_hosts().await;
        assert_eq!(s.states(), [(wsl("on"), Ready)]);
        s.registry.refresh().await;
        assert!(s.states().is_empty());
        assert!(s.again().list().is_empty());
    }

    #[tokio::test]
    async fn a_refresh_is_shared_and_not_repeated_too_soon() {
        let fake = Arc::new(Fake::default());
        let dir = tempfile::tempdir().unwrap();
        let registry = Setup::open(&fake, dir.path(), Duration::from_secs(60));
        tokio::join!(registry.refresh(), registry.refresh(), registry.refresh());
        registry.refresh().await;
        assert_eq!(fake.looks.load(Ordering::Relaxed), 1);

        let registry = Setup::open(&fake, dir.path(), Duration::ZERO);
        registry.refresh().await;
        registry.refresh().await;
        assert_eq!(fake.looks.load(Ordering::Relaxed), 3);
    }

    #[tokio::test]
    async fn a_damaged_file_does_not_get_in_the_way() {
        let good = serde_json::to_string(&wsl("a")).unwrap();
        for (text, kept) in [
            ("", 0),
            ("{", 0),
            ("{\"a\":1}", 0),
            ("\u{0}\u{0}", 0),
            (&format!("[{good},{{\"engine\":\"other\"}},3]"), 1),
        ] {
            assert_eq!(Known::parse(text).entries.len(), kept, "{text:?}");
        }
        let s = Setup::new().await;
        std::fs::write(s.dir.path().join("containers.json"), [0xff, 0xfe, b'[']).unwrap();
        let registry = s.again();
        assert!(registry.list().is_empty());
        registry.refresh().await;
        assert_eq!(s.again().list().len(), 2);
        assert!(!s.dir.path().join("containers.partial").exists());
    }

    #[tokio::test]
    async fn changes_are_announced_once() {
        let s = Setup::new().await;
        let mut changes = s.registry.subscribe();
        changes.mark_unchanged();
        s.registry.refresh().await;
        s.registry.connection_changed("h", true);
        assert!(!changes.has_changed().unwrap());
        set(&s.fake.connected, HashSet::new());
        s.registry.connection_changed("h", false);
        assert_eq!(changes.borrow_and_update()[1].state, Asleep);
    }

    #[tokio::test]
    async fn following_an_engine_updates_its_state() {
        let s = Setup::new().await;
        s.registry
            .failed(&wsl("on"), &Error::new(ErrorCode::Network, "gone"));
        assert_eq!(s.states()[0].1, Stopped);
        let denied = Error::new(ErrorCode::PermissionDenied, "no");
        s.registry.failed(&host("h"), &denied);
        assert_eq!(s.states()[1].1, Denied);
        // About a container, not about the engine.
        s.registry.failed(&wsl("on"), &Error::invalid("bad id"));
        assert_eq!(s.states()[0].1, Stopped);

        let cancel = CancellationToken::new();
        let engine = s.registry.engine(&host("h"), &cancel).await.unwrap();
        s.registry.answered(&host("h"), &engine);
        assert_eq!(s.states()[1].1, Ready);

        // On a host the connection may be to blame: it is looked at again.
        set(&s.fake.host, Some(vec![found(Stopped)]));
        let lost = Error::new(ErrorCode::Network, "gone");
        s.registry.failed(&host("h"), &lost);
        let mut changes = s.registry.subscribe();
        let stopped = |list: &Vec<ContainerEngineInfo>| list[1].state == Stopped;
        tokio::time::timeout(Duration::from_secs(5), changes.wait_for(stopped))
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn engines_are_kept_until_the_connection_changes() {
        let s = Setup::new().await;
        let cancel = CancellationToken::new();
        s.registry.engine(&host("h"), &cancel).await.unwrap();
        s.registry.engine(&host("h"), &cancel).await.unwrap();
        s.registry.connection_changed("h", true);
        assert_eq!(lock(&s.registry.engines).len(), 1);
        s.registry.connection_changed("h", false);
        assert!(lock(&s.registry.engines).is_empty());
    }

    #[test]
    fn only_plain_ids_reach_a_command() {
        for id in ["3fa9", "my-app_1.db", "A"] {
            assert!(check_id(id).is_ok(), "{id}");
        }
        for id in [
            "", "-it", ".a", "_a", "a b", "a;b", "$(a)", "a\n", "é", "a/b", "a\0",
        ] {
            assert!(check_id(id).is_err(), "{id:?}");
        }
        assert!(exec_command(ContainerEngine::Docker, "--privileged").is_err());
        assert!(remote_exec_command(ContainerEngine::Docker, "a b").is_err());
        let remote = remote_exec_command(ContainerEngine::Podman, "3fa9").unwrap();
        assert_eq!(remote[3..8], ["sh", "podman", "exec", "-it", "3fa9"]);
        assert!(!SHELL.contains(['\'', '"', '\\', '$', '!']));
    }

    #[tokio::test]
    async fn terminal_commands() {
        let s = Setup::new().await;
        let size = TerminalSize { cols: 80, rows: 24 };
        let o = s.registry.local_terminal(&wsl("on"), "3fa9", size).await;
        let o = o.unwrap();
        assert_eq!(o.program.as_deref(), Some("wsl.exe"));
        assert_eq!(
            o.args,
            [
                "-d", "on", "-e", "docker", "exec", "-it", "3fa9", "sh", "-c", SHELL
            ]
        );

        let here = on(ContainerPlace::Local);
        let none = s.registry.local_terminal(&here, "3fa9", size).await;
        assert_eq!(none.unwrap_err().code, ErrorCode::NotFound);

        let mut engine = found(Ready);
        engine.local = Some(LocalDial {
            path: "/run/docker.sock".into(),
        });
        set(&s.fake.local, Some(vec![engine.clone()]));
        let none = s.registry.local_terminal(&here, "3fa9", size).await;
        assert_eq!(none.unwrap_err().code, ErrorCode::Unsupported);

        engine.program = Some("/usr/bin/docker".into());
        set(&s.fake.local, Some(vec![engine]));
        s.registry.refresh().await;
        let o = s.registry.local_terminal(&here, "3fa9", size).await;
        let o = o.unwrap();
        assert_eq!(o.program.as_deref(), Some("/usr/bin/docker"));
        assert_eq!(o.args[..3], ["exec", "-it", "3fa9"]);
        assert_eq!(
            o.env[0],
            ("DOCKER_HOST".into(), "unix:///run/docker.sock".into())
        );
    }

    #[test]
    fn addresses_of_sockets_and_pipes() {
        let docker = address(ContainerEngine::Docker, r"\\.\pipe\docker_engine");
        assert_eq!(docker[0].1, "npipe:////./pipe/docker_engine");
        let names = |engine, path| {
            let env = address(engine, path);
            env.into_iter().map(|(k, _)| k).collect::<Vec<_>>()
        };
        let podman = ContainerEngine::Podman;
        assert!(names(podman, "/run/podman.sock").contains(&"CONTAINER_HOST".into()));
        assert!(!names(podman, r"\\.\pipe\podman").contains(&"CONTAINER_HOST".into()));
    }
}
