use crate::error::{connection_lost, timeout};
use crate::exec;
use crate::forward::ForwardEntry;
use crate::session::{Session, lock};
use async_trait::async_trait;
use portopus_core::ssh::{
    BoxStream, ConnectionInfo, ConnectionState, RemoteProcess, SshChannels, SshDelegate, SshTarget,
};
use portopus_core::{Error, ErrorCode, Result};
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, broadcast, watch};
use tokio_util::sync::CancellationToken;

const NO_LATENCY: u32 = u32::MAX;
/// A session shorter than this does not reset the backoff: avoids a tight loop of connecting and
/// dropping.
const STABLE_AFTER: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct SshOptions {
    /// Per jump, only for TCP.
    pub connect_timeout: Duration,
    /// Per jump, not counting the time the decision is with the user.
    pub handshake_timeout: Duration,
    pub reconnect_base: Duration,
    pub reconnect_max: Duration,
    /// How long a new operation waits for a reconnection in progress.
    pub reconnect_wait: Duration,
    /// The agent's named pipe (Windows) or socket (Unix); `None` uses the system defaults.
    pub agent_path: Option<PathBuf>,
}

impl Default for SshOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            handshake_timeout: Duration::from_secs(30),
            reconnect_base: Duration::from_millis(500),
            reconnect_max: Duration::from_secs(30),
            reconnect_wait: Duration::from_secs(30),
            agent_path: None,
        }
    }
}

#[derive(Clone)]
pub(crate) enum Phase {
    Connecting,
    Connected(Arc<Session>),
    Reconnecting {
        attempt: u32,
        delay_ms: u64,
    },
    /// Final end. `None` = requested disconnection.
    Closed(Option<Error>),
}

impl Phase {
    pub fn state(&self) -> ConnectionState {
        match self {
            Self::Connecting => ConnectionState::Connecting,
            Self::Connected(_) => ConnectionState::Connected,
            Self::Reconnecting { attempt, delay_ms } => ConnectionState::Reconnecting {
                attempt: *attempt,
                delay_ms: *delay_ms,
            },
            Self::Closed(e) => ConnectionState::Disconnected {
                reason: e.as_ref().map(|e| e.message.clone()),
            },
        }
    }
}

pub(crate) struct Host {
    id: String,
    pub auto_reconnect: bool,
    phase: watch::Sender<Phase>,
    latency: AtomicU32,
    cancel: CancellationToken,
    /// Brings the next attempt forward when someone needs the connection now.
    retry: Notify,
    /// Callers of `connect` waiting; protected by the lock of `Inner::hosts`.
    waiters: AtomicU32,
    events: broadcast::Sender<ConnectionInfo>,
    reconnect_wait: Duration,
}

impl Host {
    fn info(&self) -> ConnectionInfo {
        let latency = self.latency.load(Ordering::Relaxed);
        ConnectionInfo {
            host_id: self.id.clone(),
            state: self.phase.borrow().state(),
            latency_ms: (latency != NO_LATENCY).then_some(latency),
        }
    }

    fn set(&self, phase: Phase) {
        if !matches!(phase, Phase::Connected(_)) {
            self.latency.store(NO_LATENCY, Ordering::Relaxed);
        }
        self.phase.send_replace(phase);
        let _ = self.events.send(self.info());
    }

    fn is_over(&self) -> bool {
        self.cancel.is_cancelled() || matches!(*self.phase.borrow(), Phase::Closed(_))
    }

    /// Measures at every interval; without a configured keepalive, it measures only once.
    async fn measure(&self, session: &Session, every: Option<Duration>) {
        // Right after login the reply may be stuck behind other packets from the server (Nagle with
        // delayed ACK, ~40 ms). The first round trip only clears the queue.
        let _ = session.ping().await;
        while let Some(rtt) = session.ping().await {
            let ms = u32::try_from(rtt.as_millis()).unwrap_or(NO_LATENCY - 1);
            self.latency.store(ms, Ordering::Relaxed);
            let _ = self.events.send(self.info());
            let Some(every) = every else { break };
            tokio::time::sleep(every).await;
        }
        std::future::pending::<()>().await;
    }
}

pub(crate) struct Inner {
    delegate: Arc<dyn SshDelegate>,
    options: SshOptions,
    hosts: Mutex<HashMap<String, Arc<Host>>>,
    events: broadcast::Sender<ConnectionInfo>,
    root: CancellationToken,
    pub forwards: Mutex<BTreeMap<String, Arc<ForwardEntry>>>,
    pub forwards_changed: watch::Sender<u64>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.root.cancel();
    }
}

/// Connection pool by `host_id`. Cloning is cheap; when the last clone is dropped, everything is
/// closed. Must be used inside a Tokio runtime.
#[derive(Clone)]
pub struct SshManager {
    pub(crate) inner: Arc<Inner>,
}

/// Gives up the initial connection when nobody is waiting for it any more.
struct Waiter {
    inner: Arc<Inner>,
    host: Arc<Host>,
}

impl Drop for Waiter {
    fn drop(&mut self) {
        let mut hosts = lock(&self.inner.hosts);
        if self.host.waiters.fetch_sub(1, Ordering::Relaxed) == 1
            && matches!(*self.host.phase.borrow(), Phase::Connecting)
        {
            self.host.cancel.cancel();
            remove(&mut hosts, &self.host);
        }
    }
}

fn remove(hosts: &mut HashMap<String, Arc<Host>>, host: &Arc<Host>) {
    if hosts.get(&host.id).is_some_and(|h| Arc::ptr_eq(h, host)) {
        hosts.remove(&host.id);
    }
}

impl SshManager {
    pub fn new(delegate: Arc<dyn SshDelegate>) -> Self {
        Self::with_options(delegate, SshOptions::default())
    }

    pub fn with_options(delegate: Arc<dyn SshDelegate>, options: SshOptions) -> Self {
        Self {
            inner: Arc::new(Inner {
                delegate,
                options,
                hosts: Mutex::default(),
                events: broadcast::channel(256).0,
                root: CancellationToken::new(),
                forwards: Mutex::default(),
                forwards_changed: watch::channel(0).0,
            }),
        }
    }

    /// Returns the host's connection, opening it if needed. Concurrent calls share the same
    /// opening, which is only abandoned when all of them give up. With the host already connected,
    /// `target` is not re-evaluated: to apply an edit to the record, call `disconnect` first.
    pub async fn connect(
        &self,
        target: SshTarget,
        cancel: &CancellationToken,
    ) -> Result<SshConnection> {
        let waiter = self.join_or_start(target);
        let connection = SshConnection {
            host: waiter.host.clone(),
        };
        if matches!(*connection.host.phase.borrow(), Phase::Reconnecting { .. }) {
            connection.host.retry.notify_one();
        }
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(Error::cancelled()),
            r = connection.session() => r.map(|_| connection.clone()),
        }
    }

    fn join_or_start(&self, target: SshTarget) -> Waiter {
        let mut hosts = lock(&self.inner.hosts);
        let host = match hosts.get(&target.host_id) {
            Some(host) if !host.is_over() => host.clone(),
            _ => {
                let host = Arc::new(Host {
                    id: target.host_id.clone(),
                    auto_reconnect: target.auto_reconnect,
                    phase: watch::channel(Phase::Connecting).0,
                    latency: AtomicU32::new(NO_LATENCY),
                    cancel: self.inner.root.child_token(),
                    retry: Notify::new(),
                    waiters: AtomicU32::new(0),
                    events: self.inner.events.clone(),
                    reconnect_wait: self.inner.options.reconnect_wait,
                });
                hosts.insert(host.id.clone(), host.clone());
                let _ = host.events.send(host.info());
                tokio::spawn(supervise(
                    Arc::downgrade(&self.inner),
                    self.inner.delegate.clone(),
                    self.inner.options.clone(),
                    host.clone(),
                    target,
                ));
                host
            }
        };
        host.waiters.fetch_add(1, Ordering::Relaxed);
        Waiter {
            inner: self.inner.clone(),
            host,
        }
    }

    /// Already open (or reconnecting) connection of the host.
    pub fn connection(&self, host_id: &str) -> Option<SshConnection> {
        lock(&self.inner.hosts)
            .get(host_id)
            .filter(|h| !h.is_over())
            .map(|host| SshConnection { host: host.clone() })
    }

    pub fn connections(&self) -> Vec<ConnectionInfo> {
        lock(&self.inner.hosts).values().map(|h| h.info()).collect()
    }

    /// State and latency changes of all hosts.
    pub fn subscribe(&self) -> broadcast::Receiver<ConnectionInfo> {
        self.inner.events.subscribe()
    }

    /// Closes the connection and everything that depends on it. Without an open connection, does
    /// nothing.
    pub async fn disconnect(&self, host_id: &str) {
        let host = lock(&self.inner.hosts).get(host_id).cloned();
        if let Some(host) = host {
            host.cancel.cancel();
            let mut phase = host.phase.subscribe();
            let _ = phase.wait_for(|p| matches!(p, Phase::Closed(_))).await;
        }
    }

    /// Tries now the connections waiting for their next attempt: the network may be back.
    pub fn retry_now(&self) {
        for host in lock(&self.inner.hosts).values() {
            if matches!(*host.phase.borrow(), Phase::Reconnecting { .. }) {
                host.retry.notify_one();
            }
        }
    }

    pub async fn disconnect_all(&self) {
        let ids: Vec<String> = lock(&self.inner.hosts).keys().cloned().collect();
        futures::future::join_all(ids.iter().map(|id| self.disconnect(id))).await;
    }
}

/// Errors a new attempt does not solve, or that would repeat a question already answered.
fn is_transient(e: &Error) -> bool {
    matches!(
        e.code,
        ErrorCode::Network | ErrorCode::Timeout | ErrorCode::Io
    )
}

fn backoff(options: &SshOptions, attempt: u32) -> Duration {
    let cap = options
        .reconnect_base
        .saturating_mul(1 << attempt.saturating_sub(1).min(16))
        .min(options.reconnect_max);
    // Half fixed and half random: spreads out hosts that dropped together. The std hasher already
    // comes randomly seeded, which is enough here.
    let random = std::hash::RandomState::new().build_hasher().finish() % 1000;
    cap / 2 + (cap / 2).mul_f64(random as f64 / 1000.0)
}

async fn supervise(
    inner: Weak<Inner>,
    delegate: Arc<dyn SshDelegate>,
    options: SshOptions,
    host: Arc<Host>,
    target: SshTarget,
) {
    let every = (target.keepalive_secs > 0)
        .then(|| Duration::from_secs(target.keepalive_secs.max(5).into()));
    let mut connected_once = false;
    let mut attempt = 0;
    let end = loop {
        let result = tokio::select! {
            biased;
            () = host.cancel.cancelled() => break None,
            r = Box::pin(Session::establish(&target, &delegate, &options)) => r,
        };
        let error = match result {
            Ok(session) => {
                connected_once = true;
                host.set(Phase::Connected(session.clone()));
                let since = Instant::now();
                tokio::select! {
                    () = host.cancel.cancelled() => {
                        session.shutdown().await;
                        break None;
                    }
                    () = session.closed.cancelled() => {}
                    () = host.measure(&session, every) => {}
                }
                if since.elapsed() >= STABLE_AFTER {
                    attempt = 0;
                }
                let reason = session.close_reason();
                if !host.auto_reconnect {
                    break Some(reason);
                }
                reason
            }
            Err(e) if !connected_once || !is_transient(&e) => break Some(e),
            Err(e) => e,
        };
        attempt += 1;
        let delay = backoff(&options, attempt);
        tracing::debug!(host = %host.id, attempt, error = %error, "SSH reconnecting");
        host.set(Phase::Reconnecting {
            attempt,
            delay_ms: u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
        });
        tokio::select! {
            () = host.cancel.cancelled() => break None,
            () = tokio::time::sleep(delay) => {}
            () = host.retry.notified() => {}
        }
    };
    if let Some(inner) = inner.upgrade() {
        remove(&mut lock(&inner.hosts), &host);
    }
    host.set(Phase::Closed(end));
}

/// Connection of a host. Survives reconnections: each new channel is opened on the current session.
/// After a final disconnection, ask `SshManager::connect` for another.
#[derive(Clone)]
pub struct SshConnection {
    host: Arc<Host>,
}

impl SshConnection {
    pub fn host_id(&self) -> &str {
        &self.host.id
    }

    pub fn info(&self) -> ConnectionInfo {
        self.host.info()
    }

    pub(crate) fn auto_reconnect(&self) -> bool {
        self.host.auto_reconnect
    }

    pub(crate) fn phase(&self) -> watch::Receiver<Phase> {
        self.host.phase.subscribe()
    }

    /// Ends when the connection is gone for good.
    pub(crate) async fn ended(&self) {
        let _ = self
            .phase()
            .wait_for(|p| matches!(p, Phase::Closed(_)))
            .await;
    }

    /// Usable session, without a deadline.
    pub(crate) async fn wait_session(&self) -> Result<Arc<Session>> {
        let mut phase = self.phase();
        loop {
            match &*phase.borrow_and_update() {
                Phase::Connected(s) if !s.is_closed() => return Ok(s.clone()),
                Phase::Closed(e) => {
                    return Err(e.clone().unwrap_or_else(|| {
                        Error::new(ErrorCode::Cancelled, "the SSH connection was closed")
                    }));
                }
                _ => {}
            }
            phase.changed().await.map_err(|_| connection_lost())?;
        }
    }

    /// Usable session. The first connection has its own deadlines; a reconnection waits only
    /// `reconnect_wait`.
    async fn session(&self) -> Result<Arc<Session>> {
        if matches!(*self.host.phase.borrow(), Phase::Connecting) {
            return self.wait_session().await;
        }
        tokio::time::timeout(self.host.reconnect_wait, self.wait_session())
            .await
            .map_err(|_| timeout("waiting for the SSH connection to come back"))?
    }

    /// Retries once if the session dropped while the channel was opening.
    pub(crate) async fn with_session<T, F, Fut>(&self, open: F) -> Result<T>
    where
        F: Fn(Arc<Session>) -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        let session = self.session().await?;
        match open(session.clone()).await {
            Err(_) if session.is_closed() && self.host.auto_reconnect => {
                open(self.session().await?).await
            }
            result => result,
        }
    }
}

#[async_trait]
impl SshChannels for SshConnection {
    async fn open_subsystem(&self, name: &str) -> Result<BoxStream> {
        self.with_session(|s| async move { s.open_subsystem(name).await })
            .await
    }
    async fn open_tcp(&self, address: &str, port: u16) -> Result<BoxStream> {
        self.with_session(|s| async move { s.open_tcp(address, port).await })
            .await
    }
    async fn exec(&self, command: &str) -> Result<RemoteProcess> {
        self.with_session(|s| async move { exec::start(&s, command).await })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_is_capped_and_jittered() {
        let options = SshOptions::default();
        for _ in 0..50 {
            let first = backoff(&options, 1);
            assert!(first >= options.reconnect_base / 2 && first <= options.reconnect_base);
            for attempt in [10, 1000, u32::MAX] {
                let late = backoff(&options, attempt);
                assert!(late >= options.reconnect_max / 2 && late <= options.reconnect_max);
            }
        }
        let all: std::collections::HashSet<_> = (0..50).map(|_| backoff(&options, 8)).collect();
        assert!(all.len() > 10);
    }
}
