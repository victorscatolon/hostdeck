//! Sessão SFTP crua e conjunto de sessões por host.
use crate::endpoint::Endpoint;
use crate::ftp::{FtpClient, FtpTarget};
use crate::names;
use async_trait::async_trait;
use hostdeck_core::ssh::{BoxStream, SshChannels, SshDelegate};
use hostdeck_core::{Error, ErrorCode, Result};
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::rawsession::Limits;
use russh_sftp::client::{Config, RawSftpSession};
use russh_sftp::extensions;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use std::collections::HashMap;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// De onde vêm as conexões. A camada do app liga isto ao gerenciador de `hostdeck-ssh`, que
/// reaproveita ou reabre a conexão do host.
#[async_trait]
pub trait RemoteProvider: Send + Sync {
    async fn channels(&self, host_id: &str) -> Result<Arc<dyn SshChannels>>;

    /// Dados de conexão, se o host for FTP. `None` para os que usam SSH.
    async fn ftp(&self, _host_id: &str) -> Result<Option<FtpTarget>> {
        Ok(None)
    }
    /// Quem aprova e guarda certificados de servidores FTPS.
    fn ftp_delegate(&self) -> Result<Arc<dyn SshDelegate>> {
        Err(Error::internal("no certificate store"))
    }
    /// Um host FTP passou a ter alguma conexão, ou perdeu a última.
    fn ftp_changed(&self, _host_id: &str, _connected: bool) {}
}

/// Sem a extensão `limits`, 32 KiB é o que todo servidor aceita.
const SAFE_CHUNK: u64 = 32 * 1024;
const MAX_CHUNK: u64 = 256 * 1024;
const REQUEST_TIMEOUT: u64 = 60;
/// Uma sessão usa um núcleo no servidor; várias dividem a carga, mas o OpenSSH limita canais
/// por conexão (`MaxSessions`, 10 por padrão) e os terminais usam os mesmos.
const TRANSFER_SESSIONS: usize = 4;

pub(crate) struct SftpClient {
    pub raw: RawSftpSession,
    dead: Arc<AtomicBool>,
    pub posix_rename: bool,
    pub read_chunk: usize,
    pub write_chunk: usize,
    load: AtomicUsize,
    // Mantém viva a conexão enquanto a sessão existir.
    _channels: Arc<dyn SshChannels>,
}

impl SftpClient {
    async fn open(channels: Arc<dyn SshChannels>) -> Result<Arc<Self>> {
        let stream = channels.open_subsystem("sftp").await?;
        let dead = Arc::new(AtomicBool::new(false));
        let stream = Watched {
            stream,
            dead: dead.clone(),
        };
        let config = Config {
            max_packet_len: 512 * 1024,
            request_timeout_secs: REQUEST_TIMEOUT,
            ..Config::default()
        };
        let mut raw = RawSftpSession::new_with_config(stream, config);
        let version = raw.init().await.map_err(|e| map(e, "sftp"))?;
        let has = |name: &str, v: &str| version.extensions.get(name).is_some_and(|x| x == v);
        let posix_rename = has(extensions::POSIX_RENAME, "1");
        let mut limits = Limits::default();
        if has(extensions::LIMITS, "1")
            && let Ok(reply) = raw.limits().await
        {
            limits = Limits::from(reply);
            raw.set_limits(limits);
        }
        let chunk = |limit: Option<u64>| limit.unwrap_or(SAFE_CHUNK).clamp(1, MAX_CHUNK) as usize;
        Ok(Arc::new(Self {
            raw,
            dead,
            posix_rename,
            read_chunk: chunk(limits.read_len),
            write_chunk: chunk(limits.write_len),
            load: AtomicUsize::new(0),
            _channels: channels,
        }))
    }

    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }

    /// Traduz o erro e, se a sessão ficou inútil, deixa de reaproveitá-la.
    pub fn error(&self, e: SftpError, path: &str) -> Error {
        let e = map(e, path);
        if matches!(e.code, ErrorCode::Network | ErrorCode::Timeout) {
            self.dead.store(true, Ordering::Relaxed);
        }
        e
    }

    /// Abre um arquivo. Roda à parte para o servidor não ficar com o handle aberto se quem pediu
    /// for cancelado antes da resposta.
    pub async fn open_file(
        self: &Arc<Self>,
        path: &str,
        flags: OpenFlags,
        mode: Option<u32>,
    ) -> Result<Handle> {
        let (client, path) = (self.clone(), path.to_owned());
        spawned(async move {
            let attrs = FileAttributes {
                permissions: mode,
                ..FileAttributes::empty()
            };
            match client.raw.open(names::encode(&path), flags, attrs).await {
                Ok(h) => Ok(Handle::new(&client, h.handle.as_ref())),
                Err(e) => Err(client.error(e, &path)),
            }
        })
        .await
    }

    pub async fn open_dir(self: &Arc<Self>, path: &str) -> Result<Handle> {
        let (client, path) = (self.clone(), path.to_owned());
        spawned(async move {
            match client.raw.opendir(names::encode(&path)).await {
                Ok(h) => Ok(Handle::new(&client, h.handle.as_ref())),
                Err(e) => Err(client.error(e, &path)),
            }
        })
        .await
    }
}

/// Roda até o fim mesmo que quem espera seja cancelado.
pub(crate) async fn spawned<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    tokio::spawn(work)
        .await
        .map_err(|e| Error::internal(format!("background task failed: {e}")))?
}

fn map(e: SftpError, path: &str) -> Error {
    let (code, text) = match e {
        SftpError::Status(s) => {
            let code = match s.status_code {
                StatusCode::NoSuchFile => ErrorCode::NotFound,
                StatusCode::PermissionDenied => ErrorCode::PermissionDenied,
                StatusCode::OpUnsupported => ErrorCode::Unsupported,
                StatusCode::NoConnection | StatusCode::ConnectionLost => ErrorCode::Network,
                _ => ErrorCode::Io,
            };
            let text = if s.error_message.is_empty() {
                s.status_code.to_string()
            } else {
                s.error_message
            };
            (code, text)
        }
        SftpError::Timeout => (ErrorCode::Timeout, "server did not answer in time".into()),
        SftpError::Limited(m) => (ErrorCode::Io, m),
        SftpError::IO(m) | SftpError::UnexpectedBehavior(m) => (ErrorCode::Network, m),
        SftpError::UnexpectedPacket => (ErrorCode::Network, "unexpected SFTP reply".into()),
    };
    Error::new(code, format!("{text}: {path}"))
}

/// Fecha o handle no servidor ao ser descartado.
pub(crate) struct Handle {
    client: Arc<SftpClient>,
    pub id: Vec<u8>,
    open: bool,
}

impl Handle {
    fn new(client: &Arc<SftpClient>, id: &[u8]) -> Self {
        Self {
            client: client.clone(),
            id: id.to_vec(),
            open: true,
        }
    }

    pub fn client(&self) -> &Arc<SftpClient> {
        &self.client
    }

    /// Alguns servidores só relatam falha de gravação (cota, disco cheio) ao fechar.
    pub async fn close(mut self, path: &str) -> Result<()> {
        self.open = false;
        match self.client.raw.close(self.id.clone()).await {
            Ok(_) => Ok(()),
            Err(e) => Err(self.client.error(e, path)),
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if self.open
            && !self.client.is_dead()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            let (client, id) = (self.client.clone(), std::mem::take(&mut self.id));
            rt.spawn(async move {
                let _ = client.raw.close(id).await;
            });
        }
    }
}

/// Marca a sessão como morta assim que o canal fecha, para não ser reaproveitada.
struct Watched {
    stream: BoxStream,
    dead: Arc<AtomicBool>,
}

impl Watched {
    fn check<T>(&self, poll: Poll<io::Result<T>>) -> Poll<io::Result<T>> {
        if let Poll::Ready(Err(_)) = poll {
            self.dead.store(true, Ordering::Relaxed);
        }
        poll
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.dead.store(true, Ordering::Relaxed);
    }
}

impl AsyncRead for Watched {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let poll = Pin::new(&mut self.stream).poll_read(cx, buf);
        if matches!(poll, Poll::Ready(Ok(())))
            && buf.filled().len() == before
            && buf.remaining() > 0
        {
            self.dead.store(true, Ordering::Relaxed);
        }
        self.check(poll)
    }
}

impl AsyncWrite for Watched {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let poll = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.check(poll)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let poll = Pin::new(&mut self.stream).poll_flush(cx);
        self.check(poll)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let poll = Pin::new(&mut self.stream).poll_shutdown(cx);
        self.check(poll)
    }
}

#[derive(Default)]
struct Sessions {
    /// Navegação: não disputa a fila de pedidos com as transferências.
    browse: Option<Arc<SftpClient>>,
    transfer: Vec<Arc<SftpClient>>,
    /// Host FTP: um cliente só, que cuida das próprias conexões.
    ftp: Option<Arc<FtpClient>>,
}

pub(crate) struct Pool {
    provider: Arc<dyn RemoteProvider>,
    hosts: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Sessions>>>>,
}

/// Uso de uma sessão por uma transferência; serve para distribuir a carga.
pub(crate) struct Lease(Arc<SftpClient>);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.load.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Pool {
    pub fn new(provider: Arc<dyn RemoteProvider>) -> Self {
        Self {
            provider,
            hosts: Mutex::default(),
        }
    }

    fn host(&self, host_id: &str) -> Arc<tokio::sync::Mutex<Sessions>> {
        let mut hosts = lock(&self.hosts);
        hosts.entry(host_id.to_owned()).or_default().clone()
    }

    async fn open(&self, host_id: &str) -> Result<Arc<SftpClient>> {
        SftpClient::open(self.provider.channels(host_id).await?).await
    }

    /// Cliente do host, se ele for FTP.
    async fn ftp(&self, host_id: &str, sessions: &mut Sessions) -> Result<Option<Endpoint>> {
        if let Some(client) = sessions.ftp.as_ref().filter(|c| !c.is_dead()) {
            return Ok(Some(Endpoint::Ftp(client.clone())));
        }
        sessions.ftp = None;
        if sessions.browse.is_some() || !sessions.transfer.is_empty() {
            return Ok(None);
        }
        let Some(target) = self.provider.ftp(host_id).await? else {
            return Ok(None);
        };
        let client = FtpClient::open(target, self.provider.clone(), host_id).await?;
        sessions.ftp = Some(client.clone());
        Ok(Some(Endpoint::Ftp(client)))
    }

    pub async fn browse(&self, host_id: &str) -> Result<Endpoint> {
        let host = self.host(host_id);
        let mut sessions = host.lock().await;
        if let Some(ftp) = self.ftp(host_id, &mut sessions).await? {
            return Ok(ftp);
        }
        if let Some(client) = sessions.browse.as_ref().filter(|c| !c.is_dead()) {
            return Ok(Endpoint::Remote(client.clone()));
        }
        sessions.browse = None;
        let client = self.open(host_id).await?;
        sessions.browse = Some(client.clone());
        Ok(Endpoint::Remote(client))
    }

    pub async fn transfer(&self, host_id: &str) -> Result<(Endpoint, Option<Lease>)> {
        let host = self.host(host_id);
        let mut sessions = host.lock().await;
        if let Some(ftp) = self.ftp(host_id, &mut sessions).await? {
            return Ok((ftp, None));
        }
        sessions.transfer.retain(|c| !c.is_dead());
        let idlest = sessions
            .transfer
            .iter()
            .min_by_key(|c| c.load.load(Ordering::Relaxed))
            .cloned();
        let busy = idlest
            .as_ref()
            .is_none_or(|c| c.load.load(Ordering::Relaxed) > 0);
        let client = if busy && sessions.transfer.len() < TRANSFER_SESSIONS {
            match self.open(host_id).await {
                Ok(client) => {
                    sessions.transfer.push(client.clone());
                    client
                }
                // Servidor no limite de canais: divide uma sessão que já existe.
                Err(e) => idlest
                    .or_else(|| sessions.browse.clone())
                    .filter(|c| !c.is_dead())
                    .ok_or(e)?,
            }
        } else {
            idlest.ok_or_else(|| Error::internal("no SFTP session"))?
        };
        client.load.fetch_add(1, Ordering::Relaxed);
        Ok((Endpoint::Remote(client.clone()), Some(Lease(client))))
    }

    /// Fecha as sessões de transferência sem uso.
    pub async fn release_idle(&self) {
        let hosts: Vec<_> = lock(&self.hosts).values().cloned().collect();
        for host in hosts {
            let mut sessions = host.lock().await;
            if let Some(ftp) = &sessions.ftp {
                ftp.release_idle();
            }
            sessions
                .transfer
                .retain(|c| c.load.load(Ordering::Relaxed) > 0 && !c.is_dead());
        }
    }

    pub fn forget(&self, host_id: &str) {
        let host = lock(&self.hosts).remove(host_id);
        // Ocupado só durante a abertura; nesse caso, quem abre fica com a única referência.
        if let Some(mut sessions) = host.as_ref().and_then(|h| h.try_lock().ok())
            && let Some(ftp) = sessions.ftp.take()
        {
            ftp.close();
        }
    }
}

/// Os dados protegidos continuam válidos mesmo se outra tarefa caiu com a trava.
pub(crate) fn lock<T: ?Sized>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
