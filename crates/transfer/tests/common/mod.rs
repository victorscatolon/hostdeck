//! Minimal connection to the OpenSSH of `docker/compose.yml`, through a proxy that simulates
//! latency and drops.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use async_trait::async_trait;
use portopus_core::files::*;
use portopus_core::ssh::{BoxStream, RemoteProcess, SshChannels, SshDelegate};
use portopus_core::{Error, ErrorCode, Result};
use portopus_transfer::{Files, FtpTarget, RemoteProvider, TransferManager, TransferOptions};
use russh::ChannelMsg;
use russh::client::{self, Handle};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// `PORTOPUS_TEST_SSH` changes the address; see docs/decisions/0034.
fn server() -> String {
    std::env::var("PORTOPUS_TEST_SSH").unwrap_or_else(|_| "127.0.0.1:42022".to_owned())
}
pub const NEVER: fn() -> CancellationToken = CancellationToken::new;

struct Accept;
impl client::Handler for Accept {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        _: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

fn net(e: russh::Error) -> Error {
    Error::new(ErrorCode::Network, e.to_string())
}

pub struct Ssh {
    handle: Handle<Accept>,
    /// Command in place of the subsystem, to test a server with fewer features.
    command: Option<&'static str>,
}

#[async_trait]
impl SshChannels for Ssh {
    async fn open_subsystem(&self, name: &str) -> Result<BoxStream> {
        let channel = self.handle.channel_open_session().await.map_err(net)?;
        match self.command {
            Some(command) => channel.exec(true, command).await.map_err(net)?,
            None => channel.request_subsystem(true, name).await.map_err(net)?,
        }
        Ok(Box::new(channel.into_stream()))
    }
    async fn open_tcp(&self, _: &str, _: u16) -> Result<BoxStream> {
        Err(Error::new(ErrorCode::Unsupported, "test helper"))
    }
    async fn exec(&self, _: &str) -> Result<RemoteProcess> {
        Err(Error::new(ErrorCode::Unsupported, "test helper"))
    }
}

/// Forwards to the server with a delay in each direction; `cut` drops the open connections.
pub struct Proxy {
    pub port: u16,
    delay_ms: AtomicU64,
    cut: tokio::sync::watch::Sender<u64>,
}

impl Proxy {
    async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = Arc::new(Self {
            port: listener.local_addr().unwrap().port(),
            delay_ms: AtomicU64::new(0),
            cut: tokio::sync::watch::Sender::new(0),
        });
        let shared = proxy.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let shared = shared.clone();
                tokio::spawn(async move {
                    let server = TcpStream::connect(server()).await.unwrap();
                    client.set_nodelay(true).unwrap();
                    server.set_nodelay(true).unwrap();
                    let (cr, cw) = client.into_split();
                    let (sr, sw) = server.into_split();
                    let mut cut = shared.cut.subscribe();
                    let delay = Duration::from_millis(shared.delay_ms.load(Ordering::Relaxed));
                    tokio::select! {
                        () = forward(cr, sw, delay) => {}
                        () = forward(sr, cw, delay) => {}
                        _ = cut.changed() => {}
                    }
                });
            }
        });
        proxy
    }

    pub fn cut(&self) {
        self.cut.send_modify(|n| *n += 1);
    }
}

async fn forward(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    delay: Duration,
) {
    // The channel limit matches what would fit in flight on a real link.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(Instant, Vec<u8>)>(1024);
    let read = async move {
        loop {
            let mut buf = vec![0; 64 * 1024];
            match from.read(&mut buf).await {
                Ok(n) if n > 0 => {
                    buf.truncate(n);
                    if tx.send((Instant::now() + delay, buf)).await.is_err() {
                        return;
                    }
                }
                _ => return,
            }
        }
    };
    let write = async move {
        while let Some((due, data)) = rx.recv().await {
            if !delay.is_zero() {
                tokio::time::sleep_until(due).await;
            }
            if to.write_all(&data).await.is_err() {
                return;
            }
        }
    };
    tokio::join!(read, write);
}

pub struct Provider {
    port: u16,
    command: Option<&'static str>,
    current: tokio::sync::Mutex<Option<Arc<Ssh>>>,
    pub connections: AtomicUsize,
    pub ftp: Option<Ftp>,
}

/// FTP host: the account, who checks the certificate and the container where the test's commands
/// run.
pub struct Ftp {
    pub target: FtpTarget,
    pub delegate: Arc<dyn SshDelegate>,
    pub container: &'static str,
}

impl Provider {
    async fn ssh(&self) -> Result<Arc<Ssh>> {
        let mut current = self.current.lock().await;
        if let Some(ssh) = current.as_ref().filter(|s| !s.handle.is_closed()) {
            return Ok(ssh.clone());
        }
        let mut config = client::Config::default();
        config.nodelay = true;
        let address = ("127.0.0.1", self.port);
        let mut handle = client::connect(Arc::new(config), address, Accept)
            .await
            .map_err(net)?;
        let auth = handle.authenticate_password("deck", "deck-test").await;
        assert!(auth.map_err(net)?.success());
        self.connections.fetch_add(1, Ordering::Relaxed);
        let ssh = Arc::new(Ssh {
            handle,
            command: self.command,
        });
        *current = Some(ssh.clone());
        Ok(ssh)
    }
}

#[async_trait]
impl RemoteProvider for Provider {
    async fn channels(&self, host_id: &str) -> Result<Arc<dyn SshChannels>> {
        assert_eq!(host_id, "h");
        Ok(self.ssh().await?)
    }
    async fn ftp(&self, _: &str) -> Result<Option<FtpTarget>> {
        Ok(self.ftp.as_ref().map(|f| f.target.clone()))
    }
    fn ftp_delegate(&self) -> Result<Arc<dyn SshDelegate>> {
        Ok(self.ftp.as_ref().unwrap().delegate.clone())
    }
    fn ftp_changed(&self, _: &str, connected: bool) {
        self.connections.store(connected.into(), Ordering::Relaxed);
    }
}

/// `bash` in the container, reading the commands from its input. On Windows, Docker lives in WSL.
fn docker_bash(container: &str, user: &str) -> tokio::process::Child {
    let mut docker = if cfg!(windows) {
        let mut wsl = tokio::process::Command::new("wsl");
        wsl.args(["-e", "docker"]);
        wsl
    } else {
        tokio::process::Command::new("docker")
    };
    docker.args(["exec", "-i", "-u", user, container, "bash"]);
    docker.stdin(std::process::Stdio::piped());
    docker.stdout(std::process::Stdio::piped());
    docker.stderr(std::process::Stdio::piped());
    docker.spawn().unwrap()
}

/// Delivers the command, waits for it to finish and returns the output.
async fn docker_sh(mut bash: tokio::process::Child, command: &str) -> (bool, String) {
    let mut stdin = bash.stdin.take().unwrap();
    stdin.write_all(command.as_bytes()).await.unwrap();
    drop(stdin);
    let out = bash.wait_with_output().await.unwrap();
    let text = [out.stdout, out.stderr].concat();
    let text = String::from_utf8_lossy(&text).trim_end().to_owned();
    (out.status.success(), text)
}

/// Drops all of the server's FTP connections, but not whoever accepts them. The process is already
/// open, so that the drop happens exactly when requested.
pub struct Killer(tokio::process::Child);

impl Killer {
    pub async fn fire(self) {
        let script = r#"for d in /proc/[0-9]*; do
            read -r name < $d/comm; case $name in vsftpd|proftpd) ;; *) continue;; esac
            # A failed read must not leave the previous parent: it would kill whoever accepts them.
            parent=; read -r _ _ _ ppid _ < $d/stat && read -r parent < /proc/$ppid/comm
            [ "$parent" = "$name" ] && kill -9 ${d#/proc/}
        done 2>/dev/null; true"#;
        docker_sh(self.0, script).await;
    }
}

/// FTP provider without a test folder on the server.
pub fn provider(ftp: Ftp) -> Arc<Provider> {
    Arc::new(Provider {
        port: 0,
        command: None,
        current: Default::default(),
        connections: AtomicUsize::new(0),
        ftp: Some(ftp),
    })
}

/// Local and remote folders exclusive to the test, removed at the end.
pub struct Env {
    pub provider: Arc<Provider>,
    pub proxy: Arc<Proxy>,
    pub files: Files,
    pub manager: TransferManager,
    pub local: tempfile::TempDir,
    pub remote: String,
}

impl Env {
    pub async fn new() -> Self {
        Self::with(None, 0, TransferOptions::default()).await
    }

    pub async fn with(
        command: Option<&'static str>,
        delay_ms: u64,
        options: TransferOptions,
    ) -> Self {
        Self::build(command, delay_ms, options, None).await
    }

    pub async fn ftp(ftp: Ftp, options: TransferOptions) -> Self {
        Self::build(None, 0, options, Some(ftp)).await
    }

    async fn build(
        command: Option<&'static str>,
        delay_ms: u64,
        options: TransferOptions,
        ftp: Option<Ftp>,
    ) -> Self {
        let proxy = Proxy::start().await;
        proxy.delay_ms.store(delay_ms, Ordering::Relaxed);
        let provider = Arc::new(Provider {
            port: proxy.port,
            command,
            current: Default::default(),
            connections: AtomicUsize::new(0),
            ftp,
        });
        let files = Files::new(provider.clone());
        let env = Self {
            manager: TransferManager::new(files.clone(), options),
            files,
            provider,
            proxy,
            local: tempfile::tempdir().unwrap(),
            remote: format!("/home/deck/t-{}", portopus_core::new_id()),
        };
        env.sh(&format!("mkdir '{}'", env.remote)).await;
        env
    }

    /// Runs on the server and returns the output.
    pub async fn sh(&self, command: &str) -> String {
        if let Some(ftp) = &self.provider.ftp {
            let (ok, out) = docker_sh(docker_bash(ftp.container, "deck"), command).await;
            assert!(ok, "{command}: {out}");
            return out;
        }
        let ssh = self.provider.ssh().await.unwrap();
        let mut channel = ssh.handle.channel_open_session().await.unwrap();
        channel.exec(true, command).await.unwrap();
        let (mut out, mut code) = (Vec::new(), None);
        while let Some(message) = channel.wait().await {
            match message {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                    out.extend_from_slice(&data);
                }
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                _ => {}
            }
        }
        let out = String::from_utf8_lossy(&out).trim_end().to_owned();
        assert_eq!(code, Some(0), "{command}: {out}");
        out
    }

    pub async fn killer(&self) -> Killer {
        let container = self.provider.ftp.as_ref().unwrap().container;
        let mut bash = docker_bash(container, "root");
        bash.stdin
            .as_mut()
            .unwrap()
            .write_all(b"echo\n")
            .await
            .unwrap();
        bash.stdout.as_mut().unwrap().read_u8().await.unwrap();
        Killer(bash)
    }

    /// Call at the end of the test; on failure, the remote folder stays for inspection.
    pub async fn finish(self) {
        self.sh(&format!(
            "chmod -R u+rwX '{0}' && rm -rf '{0}'",
            self.remote
        ))
        .await;
    }

    pub fn r(&self, path: &str) -> FileRef {
        let path = match path {
            "" => self.remote.clone(),
            path => format!("{}/{path}", self.remote),
        };
        FileRef {
            side: FileSide::Remote {
                host_id: "h".into(),
            },
            path,
        }
    }

    pub fn l(&self, path: &str) -> FileRef {
        FileRef {
            side: FileSide::Local,
            path: self.path(path).to_str().unwrap().to_owned(),
        }
    }

    pub fn path(&self, path: &str) -> PathBuf {
        path.split('/')
            .filter(|p| !p.is_empty())
            .fold(self.local.path().to_owned(), |acc, p| acc.join(p))
    }

    pub fn put(&self, path: &str, data: impl AsRef<[u8]>) {
        let path = self.path(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }

    pub fn get(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.path(path)).unwrap()
    }

    pub async fn remote_sha(&self, path: &str) -> String {
        let out = self
            .sh(&format!("sha256sum < '{}/{path}'", self.remote))
            .await;
        out.split_whitespace().next().unwrap().to_owned()
    }

    pub fn start(&self, source: FileRef, target: FileRef, policy: OverwritePolicy) -> String {
        let request = TransferRequest {
            source,
            target,
            policy,
        };
        self.manager.enqueue(vec![request]).remove(0)
    }

    pub fn info(&self, id: &str) -> TransferInfo {
        let list = self.manager.list();
        list.into_iter().find(|t| t.id == id).unwrap()
    }

    pub async fn until(&self, id: &str, check: impl Fn(&TransferInfo) -> bool) -> TransferInfo {
        let limit = Instant::now() + Duration::from_secs(300);
        loop {
            let info = self.info(id);
            if check(&info) {
                return info;
            }
            assert!(Instant::now() < limit, "timed out: {info:?}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Waits for it to stop (completed, failed, conflict...).
    pub async fn settled(&self, id: &str) -> TransferInfo {
        self.until(id, |t| {
            !matches!(
                t.state,
                TransferState::Queued | TransferState::Scanning | TransferState::Running
            )
        })
        .await
    }

    pub async fn copy(&self, source: FileRef, target: FileRef) -> TransferInfo {
        let id = self.start(source, target, OverwritePolicy::Ask);
        let info = self.settled(&id).await;
        assert_eq!(info.state, TransferState::Done, "{info:?}");
        assert_eq!(info.done_bytes, info.total_bytes);
        assert_eq!(info.done_files, info.total_files);
        info
    }

    pub async fn remote_names(&self) -> Vec<String> {
        let out = self.sh(&format!("ls -A '{}'", self.remote)).await;
        out.lines().map(str::to_owned).collect()
    }
}

/// Content that does not repeat, so that a misplaced block does not go unnoticed.
pub fn random(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(len);
    out
}

pub fn sha(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha_file(path: &Path) -> String {
    sha(&std::fs::read(path).unwrap())
}

pub fn mbps(bytes: u64, time: Duration) -> f64 {
    bytes as f64 / 1_048_576.0 / time.as_secs_f64()
}
