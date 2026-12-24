//! FTP and FTPS. Each connection serves one request or transfer at a time, so the client keeps a
//! small set of them.
mod conn;
mod parse;
mod tls;
mod transfer;

pub(crate) use transfer::{Download, Upload};

use crate::endpoint::{Attrs, Meta, exists_error};
use crate::names::{self, Style};
use crate::sftp::{RemoteProvider, lock};
use conn::{BUSY, Conn, Reply, timed_out};
use hostdeck_core::files::FileKind;
use hostdeck_core::ssh::{HostKeyDecision, HostKeyInfo};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use parse::Item;
use std::collections::HashSet;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tls::{PeerCertificate, TlsSettings};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, timeout};

/// Concurrent connections per use. The queues are separate so that a copy within the same server,
/// which reads and writes, does not wait for itself.
const READS: usize = 3;
const WRITES: usize = 3;
const CONTROLS: usize = 2;
/// A connection idle for longer than this is tested before use.
const STALE: Duration = Duration::from_secs(10);
/// Wait for a slot when the server limits connections.
const BUSY_WAIT: Duration = Duration::from_secs(45);
/// After this, try again to open more connections than the server accepted.
const CAP_TIME: Duration = Duration::from_secs(120);
const MAX_LISTING: usize = 256 * 1024 * 1024;
const MAX_LINKS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FtpTls {
    /// Unencrypted: password and files cross the network in the clear.
    None,
    /// `AUTH TLS` on the regular port.
    Explicit,
    /// Encrypted from the start, on its own port.
    Implicit,
}

/// Resolved server, password in hand. Only circulates inside the core.
#[derive(Debug, Clone)]
pub struct FtpTarget {
    pub address: String,
    pub port: u16,
    /// Empty logs in as anonymous.
    pub username: String,
    pub password: Secret,
    pub tls: FtpTls,
}

#[derive(Clone, Copy)]
pub(crate) enum Use {
    Read,
    Write,
    Control,
}

/// What all connections to the server share.
struct Info {
    features: conn::Features,
    home: String,
}

/// Count of open connections.
struct Shared {
    alive: AtomicUsize,
    freed: Notify,
    provider: Arc<dyn RemoteProvider>,
    host_id: String,
}

struct Alive(Arc<Shared>);

impl Alive {
    fn new(shared: &Arc<Shared>) -> Self {
        if shared.alive.fetch_add(1, Ordering::SeqCst) == 0 {
            shared.provider.ftp_changed(&shared.host_id, true);
        }
        Self(shared.clone())
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        if self.0.alive.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.0.provider.ftp_changed(&self.0.host_id, false);
        }
        self.0.freed.notify_one();
    }
}

struct Pooled {
    conn: Conn,
    _alive: Alive,
}

/// Exclusive use of a connection. It returns to the pool if in good order; in the middle of a
/// transfer or without the reply to a command, it is closed.
pub(crate) struct Lease {
    client: Arc<FtpClient>,
    pooled: Option<Pooled>,
    _permit: OwnedSemaphorePermit,
}

impl Deref for Lease {
    type Target = Conn;
    #[allow(clippy::expect_used)] // Only `drop` takes the connection out.
    fn deref(&self) -> &Conn {
        &self.pooled.as_ref().expect("lease in use").conn
    }
}

impl DerefMut for Lease {
    #[allow(clippy::expect_used)]
    fn deref_mut(&mut self) -> &mut Conn {
        &mut self.pooled.as_mut().expect("lease in use").conn
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(pooled) = self.pooled.take()
            && pooled.conn.is_clean()
            && !self.client.is_dead()
        {
            lock(&self.client.idle).push(pooled);
        }
        self.client.shared.freed.notify_one();
    }
}

pub(crate) struct FtpClient {
    target: FtpTarget,
    tls: Mutex<Option<TlsSettings>>,
    /// Certificate already accepted in this session. The lock also avoids two prompts at once.
    approved: tokio::sync::Mutex<Option<String>>,
    info: OnceLock<Info>,
    idle: Mutex<Vec<Pooled>>,
    shared: Arc<Shared>,
    /// Limit the server turned out to have, and when.
    cap: Mutex<Option<(usize, Instant)>>,
    reads: Arc<Semaphore>,
    writes: Arc<Semaphore>,
    controls: Arc<Semaphore>,
    dead: AtomicBool,
    no_resume: AtomicBool,
    /// Difference, in seconds, between `LIST` dates (server time zone) and UTC.
    zone: OnceLock<i64>,
}

fn ambiguous(e: &Error) -> bool {
    e.code == ErrorCode::Io
}

impl FtpClient {
    /// Connects once, so that address, certificate and password are checked right away.
    pub async fn open(
        target: FtpTarget,
        provider: Arc<dyn RemoteProvider>,
        host_id: &str,
    ) -> Result<Arc<Self>> {
        let tls = match target.tls {
            FtpTls::None => None,
            _ => Some(TlsSettings::new(&target.address, false)?),
        };
        let client = Arc::new(Self {
            target,
            tls: Mutex::new(tls),
            approved: tokio::sync::Mutex::default(),
            info: OnceLock::new(),
            idle: Mutex::default(),
            shared: Arc::new(Shared {
                alive: AtomicUsize::new(0),
                freed: Notify::new(),
                provider,
                host_id: host_id.to_owned(),
            }),
            cap: Mutex::default(),
            reads: Arc::new(Semaphore::new(READS)),
            writes: Arc::new(Semaphore::new(WRITES)),
            controls: Arc::new(Semaphore::new(CONTROLS)),
            dead: AtomicBool::new(false),
            no_resume: AtomicBool::new(false),
            zone: OnceLock::new(),
        });
        drop(client.checkout(Use::Control).await?);
        Ok(client)
    }

    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::SeqCst)
    }

    /// Closes idle connections and prevents new ones; those in use close when done.
    pub fn close(&self) {
        self.dead.store(true, Ordering::SeqCst);
        lock(&self.idle).clear();
        self.shared.freed.notify_waiters();
    }

    /// Keeps only one idle connection.
    pub fn release_idle(&self) {
        lock(&self.idle).truncate(1);
    }

    fn has(&self, feature: &str) -> bool {
        self.info.get().is_some_and(|i| i.features.has(feature))
    }

    pub fn can_resume(&self) -> bool {
        self.has("REST STREAM") && !self.no_resume.load(Ordering::Relaxed)
    }

    fn capped(&self, alive: usize) -> bool {
        let mut cap = lock(&self.cap);
        if cap.is_some_and(|(_, at)| at.elapsed() > CAP_TIME) {
            *cap = None;
        }
        cap.is_some_and(|(max, _)| alive >= max)
    }

    async fn checkout(self: &Arc<Self>, purpose: Use) -> Result<Lease> {
        let gate = match purpose {
            Use::Read => &self.reads,
            Use::Write => &self.writes,
            Use::Control => &self.controls,
        };
        let permit = gate.clone().acquire_owned().await;
        let permit = permit.map_err(|_| Error::cancelled())?;
        let started = Instant::now();
        let mut refusals = 0;
        let pooled = loop {
            if self.is_dead() {
                return Err(Error::new(ErrorCode::Network, "disconnected"));
            }
            let idle = lock(&self.idle).pop();
            if let Some(mut pooled) = idle {
                if pooled.conn.used.elapsed() < STALE {
                    break pooled;
                }
                let check = pooled.conn.command("NOOP", None);
                if matches!(timeout(STALE, check).await, Ok(Ok(r)) if r.ok()) {
                    break pooled;
                }
                continue;
            }
            let alive = self.shared.alive.load(Ordering::SeqCst);
            let mut busy = Error::new(
                ErrorCode::Network,
                "the server allows too few simultaneous connections",
            )
            .with_detail(BUSY);
            if !self.capped(alive) {
                match self.connect().await {
                    Ok(pooled) => break pooled,
                    Err(e) if e.detail.as_deref() == Some(BUSY) => {
                        busy = e;
                        refusals += 1;
                        let alive = self.shared.alive.load(Ordering::SeqCst);
                        if alive == 0 && refusals > 3 {
                            return Err(busy);
                        }
                        *lock(&self.cap) = (alive > 0).then(|| (alive, Instant::now()));
                    }
                    Err(e) => {
                        if !matches!(e.code, ErrorCode::Network | ErrorCode::Timeout) {
                            self.close();
                        }
                        return Err(e);
                    }
                }
            }
            if started.elapsed() > BUSY_WAIT {
                return Err(busy);
            }
            let _ = timeout(Duration::from_secs(1), self.shared.freed.notified()).await;
        };
        Ok(Lease {
            client: self.clone(),
            pooled: Some(pooled),
            _permit: permit,
        })
    }

    async fn connect(&self) -> Result<Pooled> {
        // The count only matters to the UI after login.
        let mut conn = self.dial().await?;
        if let Some(cert) = conn.peer_certificate()
            && self.check(&cert).await?
        {
            // The prompt may have taken longer than the server waits for a login.
            conn = self.dial().await?;
            let now = conn.peer_certificate().map(|c| c.fingerprint);
            if now.as_ref() != Some(&cert.fingerprint) {
                return Err(changed(&cert.fingerprint, &now.unwrap_or_default()));
            }
        }
        let anonymous = self.target.username.is_empty();
        if anonymous {
            conn.login("anonymous", &Secret::new("anonymous@")).await?;
        } else {
            conn.login(&self.target.username, &self.target.password)
                .await?;
        }
        self.info.get_or_init(|| Info {
            features: conn.features.clone(),
            home: conn.home.clone(),
        });
        Ok(Pooled {
            conn,
            _alive: Alive::new(&self.shared),
        })
    }

    async fn dial(&self) -> Result<Conn> {
        let t = &self.target;
        let implicit = t.tls == FtpTls::Implicit;
        let session = lock(&self.tls).as_ref().map(TlsSettings::session);
        match Conn::open(&t.address, t.port, session, implicit).await {
            Err(e) if e.detail.as_deref() == Some(tls::VERSION) => {
                let v13 = TlsSettings::new(&t.address, true)?;
                let session = v13.session();
                let Ok(conn) = Conn::open(&t.address, t.port, Some(session), implicit).await else {
                    return Err(e);
                };
                *lock(&self.tls) = Some(v13);
                Ok(conn)
            }
            other => other,
        }
    }

    /// Decides whether the certificate is accepted. Returns `true` when it had to ask.
    async fn check(&self, cert: &PeerCertificate) -> Result<bool> {
        let mut approved = self.approved.lock().await;
        if cert.trusted || approved.as_ref() == Some(&cert.fingerprint) {
            return Ok(false);
        }
        let (address, port) = (&self.target.address, self.target.port);
        let key = format!("{X509} {}", cert.fingerprint);
        let delegate = self.shared.provider.ftp_delegate()?;
        let known = delegate.known_keys(address, port).await?;
        let known: Vec<&String> = known.iter().filter(|k| k.starts_with(X509)).collect();
        let mut asked = false;
        if !known.contains(&&key) {
            if let Some(old) = known.first() {
                let old = old.split_once(' ').map_or("", |(_, fp)| fp);
                return Err(changed(old, &cert.fingerprint));
            }
            let info = HostKeyInfo {
                address: address.clone(),
                port,
                algorithm: "X.509".into(),
                fingerprint: cert.fingerprint.clone(),
                public_key: key,
            };
            match delegate.confirm_new_key(info.clone()).await? {
                HostKeyDecision::Accept => delegate.remember_key(info).await?,
                HostKeyDecision::Reject => {
                    return Err(Error::new(
                        ErrorCode::HostKeyUnknown,
                        "server certificate was not accepted",
                    ));
                }
            }
            asked = true;
        }
        *approved = Some(cert.fingerprint.clone());
        Ok(asked)
    }

    // ---- Queries ----

    /// Absolute path, resolved without the server.
    pub fn absolute(&self, path: &str) -> String {
        let home = self.info.get().map_or("/", |i| i.home.as_str());
        parse::normalize(home, path)
    }

    pub async fn list(self: &Arc<Self>, dir: &str) -> Result<Vec<Item>> {
        self.list_as(dir, self.has("MLST") || self.has("MLSD"))
            .await
    }

    /// Includes broken links, which some servers omit from `MLSD`.
    pub async fn list_everything(self: &Arc<Self>, dir: &str) -> Result<Vec<Item>> {
        let mut items = self.list(dir).await?;
        if self.exact_times() {
            let seen: HashSet<String> = items.iter().map(|i| i.listed.entry.name.clone()).collect();
            let links = self.list_as(dir, false).await?.into_iter().filter(|i| {
                i.listed.entry.kind == FileKind::Symlink && !seen.contains(&i.listed.entry.name)
            });
            items.extend(links);
        }
        Ok(items)
    }

    async fn list_as(self: &Arc<Self>, dir: &str, machine: bool) -> Result<Vec<Item>> {
        let mut c = self.checkout(Use::Control).await?;
        // `LIST` interprets spaces and hyphens in the name; entering the folder avoids that.
        let entered = c.command("CWD", Some(&names::encode(dir))).await?;
        if !entered.ok() {
            let e = entered.error(dir);
            drop(c);
            return Err(self.explain(e, dir).await);
        }
        if machine {
            match self.lines(&mut c, "MLSD", None, dir).await {
                Ok(data) => {
                    let lines = data.split(|b| *b == b'\n').map(<[u8]>::trim_ascii_end);
                    return Ok(lines.filter_map(|l| parse::mlsx(dir, l, None)).collect());
                }
                Err(e) if e.code == ErrorCode::Unsupported => {}
                Err(e) => return Err(e),
            }
        }
        let data = match self.lines(&mut c, "LIST", Some(b"-a"), dir).await {
            // Server that takes the option for a file name.
            Err(e) if matches!(e.code, ErrorCode::Network | ErrorCode::Timeout) => return Err(e),
            Err(_) => self.lines(&mut c, "LIST", None, dir).await?,
            Ok(data) => data,
        };
        let now = parse::now();
        let mut items: Vec<Item> = data
            .split(|b| *b == b'\n')
            .filter_map(|l| parse::list(dir, l, now))
            .collect();
        let zone = match self.zone.get() {
            Some(zone) => *zone,
            None => self.calibrate(&mut c, &items).await?,
        };
        for item in &mut items {
            if let Some(ms) = item.listed.entry.modified.as_mut() {
                *ms = ms.saturating_add_signed(zone * 1000);
            }
        }
        Ok(items)
    }

    async fn lines(
        &self,
        c: &mut Lease,
        verb: &str,
        arg: Option<&[u8]>,
        dir: &str,
    ) -> Result<Vec<u8>> {
        let mut stream = c.data(verb, arg, 0, dir).await?;
        let mut data = Vec::new();
        while transfer::receive(&mut stream, &mut data).await? > 0 {
            if data.len() > MAX_LISTING {
                return Err(Error::new(
                    ErrorCode::Unsupported,
                    format!("folder has too many items: {dir}"),
                ));
            }
        }
        drop(stream);
        let end = c.reply().await?;
        if end.ok() {
            Ok(data)
        } else {
            Err(end.error(dir))
        }
    }

    /// Compares a file's date in `LIST` with the one in `MDTM`, which is in UTC.
    async fn calibrate(&self, c: &mut Lease, items: &[Item]) -> Result<i64> {
        const QUARTER: i64 = 900;
        let sample = items.iter().map(|i| &i.listed.entry).find_map(|e| {
            let secs = i64::try_from(e.modified? / 1000).ok()?;
            // Midnight is usually an old date, which `ls` shows without the time.
            (e.kind == FileKind::File && secs % 86_400 != 0).then_some((&e.path, secs))
        });
        let Some((path, listed)) = sample else {
            return Ok(0);
        };
        let Some(exact) = self.time_of(c, path).await? else {
            return Ok(0);
        };
        let zone = (exact - listed + QUARTER / 2).div_euclid(QUARTER) * QUARTER;
        let zone = if zone.abs() <= 15 * 3600 { zone } else { 0 };
        Ok(*self.zone.get_or_init(|| zone))
    }

    async fn time_of(&self, c: &mut Lease, path: &str) -> Result<Option<i64>> {
        let reply = c.command("MDTM", Some(&names::encode(path))).await?;
        Ok(parse::timestamp(&reply.text).filter(|_| reply.code == 213))
    }

    /// Are the listing dates exact, rather than rounded to the minute or day?
    pub fn exact_times(&self) -> bool {
        self.has("MLST") || self.has("MLSD")
    }

    /// Exact date of a file, in milliseconds.
    pub async fn modified(self: &Arc<Self>, path: &str) -> Result<Option<u64>> {
        let mut c = self.checkout(Use::Control).await?;
        let secs = self.time_of(&mut c, path).await?;
        Ok(secs.and_then(|s| u64::try_from(s).ok()?.checked_mul(1000)))
    }

    async fn mlst(&self, c: &mut Lease, path: &str) -> Result<Option<Item>> {
        if !self.has("MLST") {
            return Ok(None);
        }
        let reply = c.command("MLST", Some(&names::encode(path))).await?;
        if !reply.ok() {
            let e = reply.error(path);
            return match e.code {
                ErrorCode::NotFound | ErrorCode::PermissionDenied | ErrorCode::Network => Err(e),
                _ => Ok(None),
            };
        }
        let (dir, name) = split(path);
        let mut lines = reply.text.lines();
        Ok(lines.find_map(|l| parse::mlsx(&dir, &names::encode(l), Some(name))))
    }

    /// Some servers (ProFTPD) describe a link in `MLST` with the type of the target but the size
    /// and mode of the link itself, always 777. Only another mode guarantees it is not one.
    fn surely_not_link(item: &Item) -> bool {
        let e = &item.listed.entry;
        e.kind != FileKind::Symlink && e.mode.is_some_and(|m| m != 0o777)
    }

    /// Folder or file the server can open, following links. `None` both for what does not exist and
    /// for what it does not explain.
    pub async fn probe(self: &Arc<Self>, path: &str) -> Result<Option<Meta>> {
        let mut c = self.checkout(Use::Control).await?;
        let told = match self.mlst(&mut c, path).await {
            Ok(Some(item)) if Self::surely_not_link(&item) => return Ok(Some(item.meta())),
            Ok(item) => item.map(|i| i.meta()),
            Err(e) if e.code == ErrorCode::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let name = names::encode(path);
        let mut meta = Meta {
            kind: FileKind::Dir,
            size: 0,
            modified: None,
            mode: None,
            owner: None,
        };
        let entered = c.command("CWD", Some(&name)).await?;
        if entered.ok() {
            return Ok(Some(meta));
        }
        fatal(&entered, path)?;
        let size = c.command("SIZE", Some(&name)).await?;
        let Some(size) = size.text.trim().parse().ok().filter(|_| size.code == 213) else {
            fatal(&size, path)?;
            return Ok(None);
        };
        let time = self.time_of(&mut c, path).await?;
        meta.kind = FileKind::File;
        meta.size = size;
        meta.modified = time.and_then(|s| u64::try_from(s).ok()?.checked_mul(1000));
        // Matches what was claimed: it really was the file, and the mode is valid.
        if let Some(told) = told.filter(|t| t.size == size && t.modified == meta.modified) {
            meta.mode = told.mode;
        }
        Ok(Some(meta))
    }

    /// Looks for the item in the listing of its folder.
    async fn find(self: &Arc<Self>, path: &str, machine: bool) -> Result<Item> {
        let (dir, name) = split(path);
        // Without `explain`: it uses this function.
        let mut c = self.checkout(Use::Control).await?;
        let entered = c.command("CWD", Some(&names::encode(&dir))).await?;
        if !entered.ok() {
            let e = entered.error(path);
            return Err(if ambiguous(&e) {
                Error::not_found(path)
            } else {
                e
            });
        }
        drop(c);
        let items = Box::pin(self.list_as(&dir, machine)).await?;
        let mut items = items.into_iter();
        items
            .find(|i| i.listed.entry.name == name)
            .ok_or_else(|| Error::not_found(path))
    }

    pub async fn stat(self: &Arc<Self>, path: &str) -> Result<Meta> {
        if let Some(meta) = self.probe(path).await? {
            return Ok(meta);
        }
        if self.has("MLST") {
            return Err(Error::not_found(path));
        }
        let meta = self.find(path, false).await?.meta();
        match meta.kind {
            FileKind::Symlink => Err(Error::not_found(path)),
            _ => Ok(meta),
        }
    }

    /// Without following links. Often only the folder listing shows that it is one.
    pub async fn lstat(self: &Arc<Self>, path: &str) -> Result<Meta> {
        if path == "/" {
            return self.stat(path).await;
        }
        let mut c = self.checkout(Use::Control).await?;
        let direct = self.mlst(&mut c, path).await?;
        drop(c);
        if let Some(item) = direct.filter(Self::surely_not_link) {
            return Ok(item.meta());
        }
        let machine = self.exact_times();
        let mut meta = self.find(path, machine).await?.meta();
        if !machine && meta.kind == FileKind::File {
            meta.modified = self.modified(path).await?.or(meta.modified);
        }
        Ok(meta)
    }

    /// Final target of a link, from the text the server shows.
    pub async fn follow(self: &Arc<Self>, path: &str) -> Result<String> {
        let mut path = self.absolute(path);
        for _ in 0..MAX_LINKS {
            let Some(link) = self.find(&path, false).await?.link else {
                return Ok(path);
            };
            path = parse::normalize(&split(&path).0, &link);
        }
        Err(Error::new(ErrorCode::Io, format!("too many links: {path}")))
    }

    /// Replaces an unexplained "failed" with the most likely reason, by querying the path.
    async fn explain(self: &Arc<Self>, e: Error, path: &str) -> Error {
        if !ambiguous(&e) {
            return e;
        }
        let code = match self.find(path, self.exact_times()).await {
            _ if path == "/" => ErrorCode::PermissionDenied,
            Ok(_) => ErrorCode::PermissionDenied,
            Err(found) if found.code == ErrorCode::NotFound => ErrorCode::NotFound,
            Err(_) => return e,
        };
        Error { code, ..e }
    }

    // ---- Changes ----

    async fn simple(self: &Arc<Self>, verb: &str, path: &str) -> Result<()> {
        let mut c = self.checkout(Use::Control).await?;
        let reply = c.command(verb, Some(&names::encode(path))).await?;
        if reply.ok() {
            Ok(())
        } else {
            Err(reply.error(path))
        }
    }

    pub async fn mkdir(self: &Arc<Self>, path: &str) -> Result<()> {
        let e = match self.simple("MKD", path).await {
            Err(e) if ambiguous(&e) => e,
            other => return other,
        };
        if self.probe(path).await?.is_some() {
            return Err(exists_error(path));
        }
        let parent = self.probe(&split(path).0).await?;
        let code = match parent {
            None => ErrorCode::NotFound,
            Some(_) => ErrorCode::PermissionDenied,
        };
        Err(Error { code, ..e })
    }

    pub async fn remove_file(self: &Arc<Self>, path: &str) -> Result<()> {
        match self.simple("DELE", path).await {
            Err(e) => Err(self.explain(e, path).await),
            ok => ok,
        }
    }

    pub async fn remove_dir(self: &Arc<Self>, path: &str) -> Result<()> {
        match self.simple("RMD", path).await {
            // If it exists, the likely reason is that it is not empty.
            Err(e) if ambiguous(&e) => match self.probe(path).await? {
                Some(_) => Err(e),
                None => Err(Error::not_found(path)),
            },
            other => other,
        }
    }

    /// `RNTO` silently replaces the destination on most servers.
    pub async fn rename_new(self: &Arc<Self>, from: &str, to: &str) -> Result<()> {
        if self.probe(to).await?.is_some() {
            return Err(exists_error(to));
        }
        match self.rename(from, to).await {
            Err(e) => Err(self.explain(e, from).await),
            ok => ok,
        }
    }

    pub async fn rename(self: &Arc<Self>, from: &str, to: &str) -> Result<()> {
        let mut c = self.checkout(Use::Control).await?;
        let reply = c.command("RNFR", Some(&names::encode(from))).await?;
        if reply.code != 350 {
            return Err(reply.error(from));
        }
        let reply = c.command("RNTO", Some(&names::encode(to))).await?;
        if reply.ok() {
            Ok(())
        } else {
            Err(reply.error(to))
        }
    }

    pub async fn set_attrs(self: &Arc<Self>, path: &str, attrs: Attrs) -> Result<()> {
        let mut c = self.checkout(Use::Control).await?;
        let done = self.apply(&mut c, path, attrs).await;
        drop(c);
        match done {
            Err(e) => Err(self.explain(e, path).await),
            ok => ok,
        }
    }

    /// FTP cannot change the owner.
    async fn apply(&self, c: &mut Lease, path: &str, attrs: Attrs) -> Result<()> {
        let name = names::encode(path);
        let with = |prefix: String| [prefix.as_bytes(), name.as_slice()].concat();
        if let Some(mode) = attrs.mode {
            let reply = c
                .command("SITE", Some(&with(format!("CHMOD {mode:o} "))))
                .await?;
            if !reply.ok() {
                return Err(reply.error(path));
            }
        }
        if let Some(ms) = attrs.modified {
            // Without `MFMT`, several servers accept the date in `MDTM`.
            let verb = if self.has("MFMT") { "MFMT" } else { "MDTM" };
            let arg = with(format!("{} ", parse::format_timestamp(ms)));
            let reply = c.command(verb, Some(&arg)).await?;
            if !reply.ok() {
                return Err(reply.error(path));
            }
        }
        Ok(())
    }
}

const X509: &str = "x509";

fn changed(expected: &str, received: &str) -> Error {
    Error::new(ErrorCode::HostKeyChanged, "server certificate changed").with_detail(format!(
        "expected X.509 {expected}\nreceived X.509 {received}"
    ))
}

/// Refusal that belongs to the connection, not to the requested path.
fn fatal(reply: &Reply, path: &str) -> Result<()> {
    let e = reply.error(path);
    match e.code {
        ErrorCode::Network | ErrorCode::AuthFailed => Err(e),
        _ => Ok(()),
    }
}

fn split(path: &str) -> (String, &str) {
    let dir = Style::Posix.parent(path).unwrap_or_else(|| "/".into());
    (dir, Style::Posix.file_name(path))
}
