use crate::error::timeout;
use crate::manager::{Phase, SshConnection, SshManager};
use crate::session::{Incoming, Registration, Session, lock};
use crate::socks;
use crate::stream::Counted;
use hostdeck_core::model::{Forward, ForwardKind};
use hostdeck_core::ssh::{ActiveForward, SshChannels};
use hostdeck_core::{Error, ErrorCode, Result, new_id};
use russh::ChannelOpenFailure;
use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, copy_bidirectional_with_sizes};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio_util::sync::{CancellationToken, DropGuard};

const COPY_BUFFER: usize = 64 * 1024;
const RETRY_LISTEN: Duration = Duration::from_secs(5);

pub(crate) struct ForwardEntry {
    config: Forward,
    host_id: String,
    port: AtomicU16,
    connections: AtomicU32,
    bytes_in: AtomicU64,
    bytes_out: AtomicU64,
    error: Mutex<Option<String>>,
    cancel: CancellationToken,
    done: CancellationToken,
    changed: watch::Sender<u64>,
}

fn host_port(address: &str, port: u16) -> String {
    if address.contains(':') {
        format!("[{address}]:{port}")
    } else {
        format!("{address}:{port}")
    }
}

impl ForwardEntry {
    fn new(config: Forward, host_id: &str, changed: watch::Sender<u64>) -> Arc<Self> {
        Arc::new(Self {
            port: AtomicU16::new(config.bind_port),
            config,
            host_id: host_id.to_owned(),
            connections: AtomicU32::new(0),
            bytes_in: AtomicU64::new(0),
            bytes_out: AtomicU64::new(0),
            error: Mutex::default(),
            cancel: CancellationToken::new(),
            done: CancellationToken::new(),
            changed,
        })
    }

    fn snapshot(&self) -> ActiveForward {
        let c = &self.config;
        ActiveForward {
            id: c.id.clone(),
            host_id: self.host_id.clone(),
            name: c.name.clone(),
            kind: c.kind,
            bind_address: c.bind_address.clone(),
            bind_port: self.port.load(Ordering::Relaxed),
            target: (c.kind != ForwardKind::Dynamic)
                .then(|| host_port(&c.target_address, c.target_port)),
            connections: self.connections.load(Ordering::Relaxed),
            bytes_in: self.bytes_in.load(Ordering::Relaxed),
            bytes_out: self.bytes_out.load(Ordering::Relaxed),
            error: lock(&self.error).clone(),
        }
    }

    fn notify(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    fn set_error(&self, error: Option<String>) {
        let mut current = lock(&self.error);
        if *current != error {
            *current = error;
            drop(current);
            self.notify();
        }
    }

    fn track(self: &Arc<Self>) -> Active {
        self.connections.fetch_add(1, Ordering::Relaxed);
        self.notify();
        Active(self.clone())
    }

    /// `remote` é o canal SSH: o que se lê dele é entrada, o que se escreve é saída.
    async fn relay<L, R>(self: &Arc<Self>, mut local: L, remote: R)
    where
        L: AsyncRead + AsyncWrite + Unpin,
        R: AsyncRead + AsyncWrite + Unpin,
    {
        let _active = self.track();
        self.set_error(None);
        let mut remote = Counted {
            inner: remote,
            read: &self.bytes_in,
            written: &self.bytes_out,
        };
        // Um lado que corta a conexão é fim normal, não falha do túnel.
        let _ =
            copy_bidirectional_with_sizes(&mut local, &mut remote, COPY_BUFFER, COPY_BUFFER).await;
    }
}

/// Conexão em andamento; sai da contagem ao ser descartada.
struct Active(Arc<ForwardEntry>);

impl Drop for Active {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::Relaxed);
        self.0.notify();
    }
}

async fn bind(address: &str, port: u16) -> Result<TcpListener> {
    let host = match address {
        "localhost" => "127.0.0.1",
        "*" => "0.0.0.0",
        a => a.trim_start_matches('[').trim_end_matches(']'),
    };
    TcpListener::bind((host, port)).await.map_err(|e| {
        let code = match e.kind() {
            std::io::ErrorKind::AddrInUse => ErrorCode::AlreadyExists,
            std::io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
            _ => ErrorCode::Io,
        };
        Error::new(
            code,
            format!("could not listen on {}", host_port(host, port)),
        )
        .with_detail(e.to_string())
    })
}

/// Atende um listener local até o cancelamento ou o fim da conexão. As conexões abertas caem junto.
async fn serve_local(listener: TcpListener, connection: SshConnection, entry: Arc<ForwardEntry>) {
    let mut tasks = JoinSet::new();
    let ended = connection.ended();
    tokio::pin!(ended);
    loop {
        tokio::select! {
            biased;
            () = entry.cancel.cancelled() => break,
            () = &mut ended => break,
            Some(_) = tasks.join_next() => {}
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let _ = stream.set_nodelay(true);
                    tasks.spawn(serve_client(stream, connection.clone(), entry.clone()));
                }
                // Falha passageira, como falta de descritores: não derruba o túnel nem gira em falso.
                Err(e) => {
                    entry.set_error(Some(e.to_string()));
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }
    tasks.shutdown().await;
}

async fn serve_client(mut stream: TcpStream, connection: SshConnection, entry: Arc<ForwardEntry>) {
    let socks = entry.config.kind == ForwardKind::Dynamic;
    let (host, port) = if socks {
        match tokio::time::timeout(Duration::from_secs(15), socks::accept(&mut stream)).await {
            Ok(Ok(target)) => target,
            _ => return,
        }
    } else {
        (
            entry.config.target_address.clone(),
            entry.config.target_port,
        )
    };
    match connection.open_tcp(&host, port).await {
        Ok(remote) => {
            if !socks || socks::reply(&mut stream, socks::OK).await.is_ok() {
                entry.relay(stream, remote).await;
            }
        }
        Err(e) => {
            if socks {
                let code = match e.code {
                    ErrorCode::PermissionDenied => socks::NOT_ALLOWED,
                    ErrorCode::Network => socks::HOST_UNREACHABLE,
                    _ => socks::FAILURE,
                };
                let _ = socks::reply(&mut stream, code).await;
            }
            entry.set_error(Some(format!("{}: {}", host_port(&host, port), e.message)));
        }
    }
}

/// Porta em 127.0.0.1 ligada a um destino visto do servidor. Fecha tudo ao ser descartada.
pub struct LocalTunnel {
    port: u16,
    entry: Arc<ForwardEntry>,
    _stop: DropGuard,
}

impl LocalTunnel {
    pub fn port(&self) -> u16 {
        self.port
    }
    /// Última falha ao alcançar o destino; o cliente TCP só enxerga a conexão fechada.
    pub fn last_error(&self) -> Option<String> {
        lock(&self.entry.error).clone()
    }
}

impl SshConnection {
    /// Túnel efêmero para `address:port`, visto do servidor. Sobrevive a reconexões.
    pub async fn open_local_tunnel(&self, address: &str, port: u16) -> Result<LocalTunnel> {
        let config = Forward {
            target_address: address.to_owned(),
            target_port: port,
            ..Forward::default()
        };
        let listener = bind("127.0.0.1", 0).await?;
        let port = listener.local_addr()?.port();
        let entry = ForwardEntry::new(config, self.host_id(), watch::channel(0).0);
        tokio::spawn(serve_local(listener, self.clone(), entry.clone()));
        Ok(LocalTunnel {
            port,
            _stop: entry.cancel.clone().drop_guard(),
            entry,
        })
    }
}

/// Endereço no formato do protocolo: vazio escuta em todas as interfaces.
fn remote_bind(address: &str) -> &str {
    if address == "*" { "" } else { address }
}

type Listening = (Arc<Session>, mpsc::Receiver<Incoming>, Registration);

async fn listen(session: Arc<Session>, entry: &ForwardEntry) -> Result<Listening> {
    let address = remote_bind(&entry.config.bind_address);
    let (tx, rx) = mpsc::channel(64);
    // Com porta automática, tenta manter a mesma depois de uma reconexão.
    let last = entry.port.load(Ordering::Relaxed);
    let (port, registration) = match session.listen(address, last, tx.clone()).await {
        Err(_) if entry.config.bind_port == 0 && last != 0 && !session.is_closed() => {
            session.listen(address, 0, tx).await?
        }
        result => result?,
    };
    entry.port.store(port, Ordering::Relaxed);
    Ok((session, rx, registration))
}

async fn serve_remote(
    connection: SshConnection,
    entry: Arc<ForwardEntry>,
    mut ready: oneshot::Sender<Result<()>>,
) {
    let session = tokio::select! {
        () = ready.closed() => return,
        s = connection.wait_session() => s,
    };
    // Daqui em diante sem cancelar: um pedido abandonado deixaria a porta aberta no servidor.
    let first = match session {
        Ok(session) => listen(session, &entry).await,
        Err(e) => Err(e),
    };
    let mut listening = match first {
        Ok(l) => l,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    if ready.send(Ok(())).is_err() {
        entry.cancel.cancel();
    }
    let mut tasks = JoinSet::new();
    let ended = connection.ended();
    tokio::pin!(ended);
    let release = loop {
        let (session, incoming, _registration) = &mut listening;
        tokio::select! {
            biased;
            () = entry.cancel.cancelled() => break Some(session.clone()),
            () = &mut ended => break None,
            () = session.closed.cancelled() => {
                let again = async {
                    loop {
                        let result = match connection.wait_session().await {
                            Ok(session) => listen(session, &entry).await,
                            Err(e) => Err(e),
                        };
                        match result {
                            Ok(l) => break l,
                            // O servidor pode ainda segurar a porta da sessão que caiu.
                            Err(e) => {
                                entry.set_error(Some(e.message));
                                tokio::time::sleep(RETRY_LISTEN).await;
                            }
                        }
                    }
                };
                listening = tokio::select! {
                    () = entry.cancel.cancelled() => {
                        // O pedido na sessão nova pode já ter chegado ao servidor.
                        if let Phase::Connected(s) = &*connection.phase().borrow() {
                            break Some(s.clone());
                        }
                        break None;
                    }
                    () = &mut ended => break None,
                    l = again => l,
                };
                entry.set_error(None);
                entry.notify();
            }
            Some(_) = tasks.join_next() => {}
            Some(conn) = incoming.recv() => {
                tasks.spawn(serve_incoming(conn, session.clone(), entry.clone()));
            }
        }
    };
    if let Some(session) = release {
        let port = entry.port.load(Ordering::Relaxed);
        session
            .unlisten(remote_bind(&entry.config.bind_address), port)
            .await;
    }
    tasks.shutdown().await;
}

async fn serve_incoming(conn: Incoming, session: Arc<Session>, entry: Arc<ForwardEntry>) {
    let Incoming { channel, reply } = conn;
    let (host, port) = (&entry.config.target_address, entry.config.target_port);
    let connect = tokio::time::timeout(
        Duration::from_secs(10),
        TcpStream::connect((host.as_str(), port)),
    );
    let error = match connect.await {
        Ok(Ok(local)) => {
            let _ = local.set_nodelay(true);
            reply.accept().await;
            let remote = session.wrap(channel);
            drop(session);
            entry.relay(local, remote).await;
            return;
        }
        Ok(Err(e)) => e.to_string(),
        Err(_) => timeout("connecting to the target").message,
    };
    reply.reject(ChannelOpenFailure::ConnectFailed).await;
    entry.set_error(Some(format!("{}: {error}", host_port(host, port))));
}

fn validate(forward: &mut Forward) -> Result<()> {
    if forward.id.is_empty() {
        forward.id = new_id();
    }
    if forward.bind_address.is_empty() {
        forward.bind_address = "localhost".into();
    }
    if forward.kind != ForwardKind::Dynamic
        && (forward.target_address.is_empty() || forward.target_port == 0)
    {
        return Err(Error::invalid(
            "the forward needs a target address and port",
        ));
    }
    Ok(())
}

impl SshManager {
    /// Atalho para `connection(host_id)` seguido de `SshConnection::open_local_tunnel`.
    pub async fn open_local_tunnel(
        &self,
        host_id: &str,
        address: &str,
        port: u16,
    ) -> Result<LocalTunnel> {
        self.connection(host_id)
            .ok_or_else(|| Error::not_found(format!("SSH connection {host_id}")))?
            .open_local_tunnel(address, port)
            .await
    }

    /// Ativa um forward sobre uma conexão aberta. Ele se refaz após reconexões e termina com
    /// `stop_forward` ou com a desconexão definitiva do host.
    pub async fn start_forward(
        &self,
        connection: &SshConnection,
        mut forward: Forward,
    ) -> Result<ActiveForward> {
        validate(&mut forward)?;
        let id = forward.id.clone();
        let entry = ForwardEntry::new(
            forward,
            connection.host_id(),
            self.inner.forwards_changed.clone(),
        );
        {
            let mut active = lock(&self.inner.forwards);
            if active.contains_key(&id) {
                return Err(Error::new(
                    ErrorCode::AlreadyExists,
                    "this forward is already active",
                ));
            }
            active.insert(id.clone(), entry.clone());
        }
        let (ready, started) = oneshot::channel();
        let (connection, inner, task) = (
            connection.clone(),
            Arc::downgrade(&self.inner),
            entry.clone(),
        );
        tokio::spawn(async move {
            let _done = task.done.clone().drop_guard();
            if task.config.kind == ForwardKind::Remote {
                serve_remote(connection, task.clone(), ready).await;
            } else {
                match bind(&task.config.bind_address, task.config.bind_port).await {
                    Ok(listener) => {
                        let port = listener
                            .local_addr()
                            .map_or(task.config.bind_port, |a| a.port());
                        task.port.store(port, Ordering::Relaxed);
                        if ready.send(Ok(())).is_ok() {
                            serve_local(listener, connection, task.clone()).await;
                        }
                    }
                    Err(e) => {
                        let _ = ready.send(Err(e));
                    }
                }
            }
            if let Some(inner) = inner.upgrade() {
                lock(&inner.forwards).remove(&task.config.id);
            }
            task.notify();
        });
        started
            .await
            .map_err(|_| Error::internal("the forward task ended early"))??;
        entry.notify();
        Ok(entry.snapshot())
    }

    /// Para o forward e só volta quando a porta foi liberada.
    pub async fn stop_forward(&self, id: &str) -> Result<()> {
        let entry = lock(&self.inner.forwards)
            .get(id)
            .cloned()
            .ok_or_else(|| Error::not_found(format!("forward {id}")))?;
        entry.cancel.cancel();
        entry.done.cancelled().await;
        Ok(())
    }

    pub fn forwards(&self) -> Vec<ActiveForward> {
        lock(&self.inner.forwards)
            .values()
            .map(|e| e.snapshot())
            .collect()
    }

    /// Muda quando um forward entra, sai, troca de porta, de erro ou de número de conexões. Os bytes
    /// não disparam aviso: leia `forwards()` periodicamente enquanto o painel estiver visível.
    pub fn watch_forwards(&self) -> watch::Receiver<u64> {
        self.inner.forwards_changed.subscribe()
    }
}
