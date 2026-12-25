use crate::auth;
use crate::channel::OpenChannel;
use crate::error::{HandlerError, connection_lost, from_russh, timeout};
use crate::hostkey::{self, Verdict};
use crate::manager::SshOptions;
use crate::stream::Guarded;
use crate::x11::X11Clients;
use hostdeck_core::ssh::{BoxStream, HostKeyDecision, SshDelegate, SshTarget};
use hostdeck_core::{Error, ErrorCode, Result};

use russh::client::{self, ChannelOpenHandle, DisconnectReason, Msg};
use russh::keys::{PublicKey, PublicKeyOrCertificate};
use russh::{Channel, Disconnect, SshId};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::{CancellationToken, DropGuard};

const MAX_HOPS: usize = 16;

/// The protected data stays valid even if another task panicked holding the lock.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Connection coming from a remote forward, not yet accepted.
pub(crate) struct Incoming {
    pub channel: Channel<Msg>,
    pub reply: ChannelOpenHandle,
}

type Listeners = HashMap<u32, Vec<(String, mpsc::Sender<Incoming>)>>;

/// Where the connections the server opens on ports forwarded by this session go.
#[derive(Default)]
pub(crate) struct RemoteForwards(Mutex<Listeners>);

impl RemoteForwards {
    fn find(&self, address: &str, port: u32) -> Option<mpsc::Sender<Incoming>> {
        let map = lock(&self.0);
        let list = map.get(&port)?;
        list.iter()
            .find(|(a, _)| a == address)
            .or(list.first())
            .map(|(_, tx)| tx.clone())
    }
}

/// Registration of a forwarded port; vanishes when dropped.
pub(crate) struct Registration {
    forwards: Arc<RemoteForwards>,
    address: String,
    port: u32,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut map = lock(&self.forwards.0);
        if let Some(list) = map.get_mut(&self.port) {
            list.retain(|(a, _)| *a != self.address);
            if list.is_empty() {
                map.remove(&self.port);
            }
        }
    }
}

pub(crate) struct ClientHandler {
    address: String,
    port: u16,
    known: Vec<PublicKey>,
    delegate: Arc<dyn SshDelegate>,
    kill: CancellationToken,
    waiting: Arc<AtomicBool>,
    reason: Arc<Mutex<Option<String>>>,
    forwards: Arc<RemoteForwards>,
    x11: X11Clients,
    /// russh drops the handler when the session task ends, before releasing the channels.
    _closed: DropGuard,
}

impl ClientHandler {
    async fn ask(&self, key: &PublicKey) -> Result<()> {
        let info = hostkey::info(&self.address, self.port, key)?;
        match self.delegate.confirm_new_key(info.clone()).await? {
            HostKeyDecision::Accept => self.delegate.remember_key(info).await,
            HostKeyDecision::Reject => Err(Error::new(
                ErrorCode::HostKeyUnknown,
                format!(
                    "the server key of {}:{} was not accepted",
                    self.address, self.port
                ),
            )
            .with_detail(format!("{} {}", info.algorithm, info.fingerprint))),
        }
    }
}

impl client::Handler for ClientHandler {
    type Error = HandlerError;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, HandlerError> {
        let key = key.public_key();
        match hostkey::check(&self.address, self.port, &self.known, &key) {
            Verdict::Known => Ok(true),
            Verdict::Changed(e) => Err(HandlerError::App(e)),
            Verdict::Unknown => {
                let _waiting = Waiting::start(&self.waiting);
                tokio::select! {
                    r = self.ask(&key) => r.map(|()| true).map_err(HandlerError::App),
                    () = self.kill.cancelled() => Err(HandlerError::App(Error::cancelled())),
                }
            }
        }
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), HandlerError> {
        // Without a destination, or with the queue full, `reply` is dropped and russh refuses the
        // channel.
        if let Some(tx) = self.forwards.find(connected_address, connected_port) {
            let _ = tx.try_send(Incoming { channel, reply });
        }
        Ok(())
    }

    async fn server_channel_open_x11(
        &mut self,
        channel: Channel<Msg>,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), HandlerError> {
        // Without a terminal that asked for X11, `reply` is dropped and russh refuses the channel.
        if let Some(slot) = self.x11.admit() {
            tokio::spawn(self.x11.clone().serve(channel, reply, slot));
        }
        Ok(())
    }

    async fn disconnected(
        &mut self,
        reason: DisconnectReason<HandlerError>,
    ) -> Result<(), HandlerError> {
        let text = match reason {
            DisconnectReason::ReceivedDisconnect(info) => {
                format!("closed by the server: {}", info.message)
            }
            DisconnectReason::Error(e) => Error::from(e).message,
        };
        *lock(&self.reason) = Some(text);
        Ok(())
    }
}

/// Suspends the handshake deadline while the decision is with the user or the agent.
pub(crate) struct Waiting<'a>(&'a AtomicBool);

impl<'a> Waiting<'a> {
    pub fn start(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::Relaxed);
        Self(flag)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

async fn with_deadline<T>(
    limit: Duration,
    paused: &AtomicBool,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    const TICK: Duration = Duration::from_millis(250);
    tokio::pin!(work);
    let mut left = limit;
    loop {
        tokio::select! {
            r = &mut work => return r,
            () = tokio::time::sleep(TICK.min(left)) => {
                if !paused.load(Ordering::Relaxed) {
                    left = left.saturating_sub(TICK);
                    if left.is_zero() {
                        return Err(timeout("SSH handshake"));
                    }
                }
            }
        }
    }
}

/// An authenticated SSH session, with the jumps that support it.
pub(crate) struct Session {
    handle: client::Handle<ClientHandler>,
    /// Fires when the session task has ended, for whatever reason.
    pub closed: CancellationToken,
    kill: CancellationToken,
    reason: Arc<Mutex<Option<String>>>,
    forwards: Arc<RemoteForwards>,
    pub x11: X11Clients,
    via: Option<Arc<Session>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.kill.cancel();
    }
}

fn flatten<'a>(target: &'a SshTarget, hops: &mut Vec<&'a SshTarget>) -> Result<()> {
    for jump in &target.jumps {
        flatten(jump, hops)?;
    }
    hops.push(target);
    if hops.len() > MAX_HOPS {
        return Err(Error::invalid("too many jump hosts"));
    }
    Ok(())
}

/// Opens a TCP connection, trying every address of the name.
pub async fn dial(address: &str, port: u16, limit: Duration) -> Result<TcpStream> {
    let host = address.trim_start_matches('[').trim_end_matches(']');
    let addresses: Vec<_> = tokio::time::timeout(limit, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| timeout("name resolution"))?
        .map_err(|e| {
            Error::new(ErrorCode::Network, format!("could not resolve {host}"))
                .with_detail(e.to_string())
        })?
        .collect();
    // Splits the deadline so that an unreachable address (IPv6 without a route) does not consume
    // that of the others.
    let each = limit / u32::try_from(addresses.len().max(1)).unwrap_or(1);
    let mut last = Error::new(ErrorCode::Network, format!("no address found for {host}"));
    for addr in addresses {
        match tokio::time::timeout(each, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => {
                stream.set_nodelay(true)?;
                return Ok(stream);
            }
            Ok(Err(e)) => {
                last = Error::new(ErrorCode::Network, format!("could not connect to {addr}"))
                    .with_detail(e.to_string());
            }
            Err(_) => last = timeout(&format!("connecting to {addr}")),
        }
    }
    Err(last)
}

impl Session {
    pub async fn establish(
        target: &SshTarget,
        delegate: &Arc<dyn SshDelegate>,
        options: &SshOptions,
    ) -> Result<Arc<Self>> {
        let mut hops = Vec::new();
        flatten(target, &mut hops)?;
        let many = hops.len() > 1;
        let mut via: Option<Arc<Session>> = None;
        for hop in hops {
            let result = async {
                let limit = options.connect_timeout;
                let stream: BoxStream = match &via {
                    None => Box::new(dial(&hop.address, hop.port, limit).await?),
                    Some(prev) => {
                        tokio::time::timeout(limit, prev.open_tcp(&hop.address, hop.port))
                            .await
                            .map_err(|_| timeout("connecting through the jump host"))??
                    }
                };
                Self::handshake(stream, hop, delegate, options).await
            }
            .await;
            let mut session = result.map_err(|mut e: Error| {
                if many {
                    e.message = format!("{}: {}", hop.label, e.message);
                }
                e
            })?;
            session.via = via.take();
            via = Some(Arc::new(session));
        }
        via.ok_or_else(connection_lost)
    }

    async fn handshake(
        stream: BoxStream,
        hop: &SshTarget,
        delegate: &Arc<dyn SshDelegate>,
        options: &SshOptions,
    ) -> Result<Self> {
        let known = hostkey::parse_known(&delegate.known_keys(&hop.address, hop.port).await?)?;
        let mut config = client::Config::default();
        config.client_id =
            SshId::Standard(concat!("SSH-2.0-Hostdeck_", env!("CARGO_PKG_VERSION")).into());
        config.preferred = hostkey::preferred(&known);
        config.keepalive_interval =
            (hop.keepalive_secs > 0).then(|| Duration::from_secs(hop.keepalive_secs.into()));
        config.keepalive_max = 3;

        let kill = CancellationToken::new();
        // If this future is abandoned, the task russh already created ends with it.
        let abandon = kill.clone().drop_guard();
        let closed = CancellationToken::new();
        let waiting = Arc::new(AtomicBool::new(false));
        let reason = Arc::new(Mutex::new(None));
        let forwards = Arc::new(RemoteForwards::default());
        let x11 = X11Clients::new(closed.clone());
        let handler = ClientHandler {
            address: hop.address.clone(),
            port: hop.port,
            known,
            delegate: delegate.clone(),
            kill: kill.clone(),
            waiting: waiting.clone(),
            reason: reason.clone(),
            forwards: forwards.clone(),
            x11: x11.clone(),
            _closed: closed.clone().drop_guard(),
        };
        let stream = Guarded::transport(stream, kill.clone());
        let handle = with_deadline(options.handshake_timeout, &waiting, async {
            let mut handle = client::connect_stream(Arc::new(config), stream, handler)
                .await
                .map_err(Error::from)?;
            auth::authenticate(&mut handle, hop, delegate, options, &waiting, &reason).await?;
            Ok(handle)
        })
        .await?;
        abandon.disarm();
        Ok(Self {
            handle,
            closed,
            kill,
            reason,
            forwards,
            x11,
            via: None,
        })
    }

    pub fn is_closed(&self) -> bool {
        self.closed.is_cancelled()
    }

    pub fn close_reason(&self) -> Error {
        let mut e = connection_lost();
        e.detail = lock(&self.reason).clone();
        e
    }

    /// Closes with a notice to the server and guarantees the end of the task even if the network
    /// does not respond.
    pub async fn shutdown(&self) {
        let mut next = Some(self);
        while let Some(session) = next {
            let _ = tokio::time::timeout(Duration::from_secs(1), async {
                let _ = session
                    .handle
                    .disconnect(Disconnect::ByApplication, "", "")
                    .await;
                session.closed.cancelled().await;
            })
            .await;
            session.kill.cancel();
            next = session.via.as_deref();
        }
    }

    /// Round trip measured with a request answered by the SSH server itself.
    pub async fn ping(&self) -> Option<Duration> {
        let start = Instant::now();
        self.handle.send_ping().await.ok()?;
        (!self.is_closed()).then(|| start.elapsed())
    }

    /// The opening runs in its own task: if the caller gives up, a channel confirmed later is
    /// closed instead of staying open on the server.
    async fn open<F, Fut>(self: &Arc<Self>, open: F) -> Result<OpenChannel>
    where
        F: FnOnce(Arc<Self>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<Channel<Msg>, russh::Error>> + Send,
    {
        let (tx, rx) = oneshot::channel();
        let session = self.clone();
        tokio::spawn(async move {
            let closed = session.closed.clone();
            let result = tokio::select! {
                r = open(session) => r.map(|c| OpenChannel::new(c, closed)).map_err(from_russh),
                () = closed.cancelled() => Err(connection_lost()),
            };
            let _ = tx.send(result);
        });
        rx.await.map_err(|_| connection_lost())?
    }

    pub async fn open_session(self: &Arc<Self>) -> Result<OpenChannel> {
        self.open(|s| async move { s.handle.channel_open_session().await })
            .await
    }

    pub async fn open_tcp(self: &Arc<Self>, address: &str, port: u16) -> Result<BoxStream> {
        let address = address.to_owned();
        let channel = self
            .open(move |s| async move {
                s.handle
                    .channel_open_direct_tcpip(address, port.into(), "127.0.0.1", 0)
                    .await
            })
            .await?;
        self.stream(channel)
    }

    pub async fn open_subsystem(self: &Arc<Self>, name: &str) -> Result<BoxStream> {
        let mut channel = self.open_session().await?;
        channel
            .get()?
            .request_subsystem(true, name)
            .await
            .map_err(from_russh)?;
        channel.expect_success(&format!("subsystem {name}")).await?;
        self.stream(channel)
    }

    fn stream(&self, channel: OpenChannel) -> Result<BoxStream> {
        Ok(self.wrap(channel.into_channel()?))
    }

    pub fn wrap(&self, channel: Channel<Msg>) -> BoxStream {
        Box::new(Guarded::channel(channel.into_stream(), self.closed.clone()))
    }

    fn register(&self, address: &str, port: u32, tx: mpsc::Sender<Incoming>) -> Registration {
        lock(&self.forwards.0)
            .entry(port)
            .or_default()
            .push((address.to_owned(), tx));
        Registration {
            forwards: self.forwards.clone(),
            address: address.to_owned(),
            port,
        }
    }

    /// Asks the server to listen on `address:port` (0 = it chooses) and returns the effective port.
    pub async fn listen(
        &self,
        address: &str,
        port: u16,
        tx: mpsc::Sender<Incoming>,
    ) -> Result<(u16, Registration)> {
        // Registering first avoids refusing a connection that arrives together with the
        // confirmation.
        let early = (port != 0).then(|| self.register(address, port.into(), tx.clone()));
        let bound = tokio::time::timeout(
            Duration::from_secs(15),
            self.handle.tcpip_forward(address, port.into()),
        )
        .await
        .map_err(|_| timeout("remote port forwarding"))?
        .map_err(|e| match e {
            russh::Error::RequestDenied => Error::new(
                ErrorCode::PermissionDenied,
                format!("the server refused to listen on port {port}"),
            ),
            e => from_russh(e),
        })?;
        if let Some(registration) = early {
            return Ok((port, registration));
        }
        let port = u16::try_from(bound)
            .ok()
            .filter(|p| *p != 0)
            .ok_or_else(|| {
                Error::new(
                    ErrorCode::Network,
                    "the server did not report the chosen port",
                )
            })?;
        Ok((port, self.register(address, port.into(), tx)))
    }

    pub async fn unlisten(&self, address: &str, port: u16) {
        let _ = tokio::time::timeout(
            Duration::from_secs(3),
            self.handle.cancel_tcpip_forward(address, port.into()),
        )
        .await;
    }
}
