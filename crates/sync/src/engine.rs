//! Synchronization engine. Every step can be interrupted and repeated: what was already done is
//! recognised from the state saved in the database and from the objects in the storage.
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::stream::BoxStream;
use futures::{StreamExt, TryStreamExt};
use portopus_core::model::EntityKind;
use portopus_core::sync::{SyncDevice, SyncPhase, SyncProviderConfig, SyncStatus};
use portopus_core::{Error, ErrorCode, Result, Secret};
use portopus_store::{BlobState, Change, NoteContent, SavedSyncConfig, Store};
use portopus_vault::{PasswordSlot, SymmetricKey};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::future::Future;
use std::sync::{Arc, PoisonError};
use std::time::Duration;
use tokio::sync::{Mutex, Notify, watch};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::detail;
use crate::format::{self, Batch, BatchRef, Info, Meta, Name, Part, random_hex};
use crate::provider::{SyncProvider, describe};

const ATTACHMENT: &str = "sync.attachment";
const INFLIGHT: &str = "sync.inflight";
const ROTATION: &str = "sync.rotation";
const REMOVALS: &str = "sync.removals";

/// Objects downloaded at the same time from a log.
const PARALLEL: usize = 8;
/// Times the listing is redone when someone else's compaction deletes objects during the read.
const RELIST: usize = 5;
const INFO_INTERVAL_MS: u64 = 60 * 60 * 1000;
/// How long the content of an attachment nobody uses is kept: a device that was offline may still
/// bring its record back.
const BLOB_GRACE_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// Builds the provider from the configuration. The app uses [`crate::Providers`].
#[async_trait]
pub trait ProviderFactory: Send + Sync {
    async fn open(&self, config: &SyncProviderConfig) -> Result<Arc<dyn SyncProvider>>;
}

#[derive(Debug, Clone)]
pub struct SyncOptions {
    /// Name of this device in the device list (only visible to whoever has the key).
    pub device_name: String,
    pub platform: String,
    /// Items in our own log that trigger the compaction.
    pub compact_after: usize,
    /// Approximate size of each object, before compression.
    pub batch_bytes: usize,
    /// Size of each piece of an attachment. Also what is lost when an upload is interrupted.
    pub blob_part_bytes: usize,
    /// Time limit of each operation at the provider.
    pub timeout: Duration,
}

impl SyncOptions {
    pub fn new(device_name: impl Into<String>, platform: impl Into<String>) -> Self {
        Self {
            device_name: device_name.into(),
            platform: platform.into(),
            compact_after: 64,
            batch_bytes: 1024 * 1024,
            blob_part_bytes: 4 * 1024 * 1024,
            timeout: Duration::from_secs(180),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Objects sent and received.
    pub sent: usize,
    pub received: usize,
}

#[derive(Clone)]
struct SyncKey(SymmetricKey);

impl Serialize for SyncKey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&Zeroizing::new(STANDARD.encode(self.0.expose())))
    }
}
impl<'de> Deserialize<'de> for SyncKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = Zeroizing::new(String::deserialize(d)?);
        STANDARD
            .decode(&*text)
            .ok()
            .and_then(|b| SymmetricKey::from_slice(&Zeroizing::new(b)).ok())
            .map(Self)
            .ok_or_else(|| serde::de::Error::custom("invalid key"))
    }
}

/// This device's attachment to a repository. Kept encrypted in the local database.
#[derive(Clone, Serialize, Deserialize)]
struct Attachment {
    config: SavedSyncConfig,
    /// Changes with every key or provider change; separates one key's objects from another's.
    epoch: String,
    key: SyncKey,
    /// Prefix only this device writes to. New on every attachment.
    stream: String,
    next_seq: u64,
    /// Last `last_seen` published.
    info_at: Option<u64>,
    /// Metadata already verified.
    meta_name: String,
    /// Envelope of the local password already published (or the one in force when joining): if it
    /// changes, the master password was changed here and the metadata must be rebuilt.
    slot: PasswordSlot,
    last_sync: Option<u64>,
    /// Epochs replaced by this device, to be deleted from the storage.
    #[serde(default)]
    old_epochs: Vec<String>,
    /// Keys of those epochs, to save the attachments that are only there.
    #[serde(default)]
    old_keys: BTreeMap<String, SyncKey>,
}

impl Attachment {
    fn name(&self, part: Part) -> String {
        Name::Object {
            epoch: self.epoch.clone(),
            stream: self.stream.clone(),
            part,
        }
        .to_string()
    }
}

/// Batch already encrypted, saved before sending: after a crash, the retry sends exactly the same
/// bytes under the same name.
#[derive(Serialize, Deserialize)]
struct Inflight {
    stream: String,
    seq: u64,
    last: i64,
    data: String,
}

/// Objects present in the storage.
#[derive(Default)]
struct Listing {
    /// From the newest to the oldest.
    metas: Vec<(u64, String)>,
    epochs: BTreeMap<String, BTreeMap<String, Stream>>,
}

#[derive(Default)]
struct Stream {
    logs: BTreeMap<u64, String>,
    /// (seq, id) -> parts present and total expected.
    snapshots: BTreeMap<(u64, String), (BTreeMap<u32, String>, u32)>,
    infos: BTreeMap<u64, String>,
    removed: Vec<String>,
    /// (content id, total) -> parts present.
    blobs: BTreeMap<(String, u32), BTreeMap<u32, String>>,
}

impl Stream {
    /// Snapshots with all parts present, from the newest to the oldest.
    fn complete_snapshots(&self) -> impl Iterator<Item = (u64, Vec<&str>)> {
        self.snapshots
            .iter()
            .rev()
            .filter(|(_, (parts, total))| parts.len() == *total as usize)
            .map(|((seq, _), (parts, _))| (*seq, parts.values().map(String::as_str).collect()))
    }
    fn last_seq(&self) -> u64 {
        let log = self.logs.keys().next_back().copied().unwrap_or(0);
        let snap = self.snapshots.keys().next_back().map_or(0, |(s, _)| *s);
        log.max(snap)
    }
    /// The changes, which are what a compaction replaces.
    fn data_names(&self) -> impl Iterator<Item = &String> {
        let snapshots = self.snapshots.values().flat_map(|(p, _)| p.values());
        snapshots.chain(self.logs.values())
    }
    /// Everything except the marks of removed streams.
    fn content_names(&self) -> impl Iterator<Item = &String> {
        let blobs = self.blobs.values().flat_map(BTreeMap::values);
        self.data_names().chain(blobs).chain(self.infos.values())
    }
    /// Contents with all parts present.
    fn complete_blobs(&self) -> impl Iterator<Item = &str> {
        self.blobs
            .iter()
            .filter(|((_, total), parts)| parts.len() == *total as usize)
            .map(|((id, _), _)| id.as_str())
    }
    fn complete_blob(&self, id: &str) -> Option<&BTreeMap<u32, String>> {
        self.blobs
            .range((id.to_owned(), 0)..=(id.to_owned(), u32::MAX))
            .find(|((_, total), parts)| parts.len() == *total as usize)
            .map(|(_, parts)| parts)
    }
}

impl Listing {
    async fn fetch(p: &dyn SyncProvider) -> Result<Self> {
        let mut out = Self::default();
        for name in p.list("").await? {
            match Name::parse(&name) {
                Some(Name::Meta { generation, .. }) => out.metas.push((generation, name)),
                Some(Name::Object {
                    epoch,
                    stream,
                    part,
                }) => {
                    let s = out
                        .epochs
                        .entry(epoch)
                        .or_default()
                        .entry(stream)
                        .or_default();
                    match part {
                        Part::Log(seq) => {
                            s.logs.insert(seq, name);
                        }
                        Part::Snapshot {
                            seq,
                            id,
                            index,
                            total,
                        } => {
                            let entry = s.snapshots.entry((seq, id)).or_default();
                            entry.0.insert(index, name);
                            entry.1 = total;
                        }
                        Part::Info(n) => {
                            s.infos.insert(n, name);
                        }
                        Part::Removed(target) => s.removed.push(target),
                        Part::Blob { id, index, total } => {
                            s.blobs.entry((id, total)).or_default().insert(index, name);
                        }
                    }
                }
                None => {}
            }
        }
        out.metas.sort_by(|a, b| b.cmp(a));
        Ok(out)
    }

    fn next_generation(&self) -> u64 {
        self.metas.first().map_or(1, |(g, _)| g + 1)
    }

    fn stream(&self, epoch: &str, stream: &str) -> Option<&Stream> {
        self.epochs.get(epoch)?.get(stream)
    }

    /// Contents that streams other than `except` have. Those of a stream already marked as removed
    /// do not count: they are about to be deleted.
    fn stored_blobs(&self, epoch: &str, except: &[&str]) -> BTreeSet<&str> {
        self.epochs
            .get(epoch)
            .into_iter()
            .flatten()
            .filter(|(name, _)| !except.contains(&name.as_str()) && !self.is_removed(epoch, name))
            .flat_map(|(_, stream)| stream.complete_blobs())
            .collect()
    }

    fn is_removed(&self, epoch: &str, stream: &str) -> bool {
        self.epochs
            .get(epoch)
            .is_some_and(|s| s.values().any(|s| s.removed.iter().any(|r| r == stream)))
    }
}

/// Bounds the time of each operation, whatever the provider.
struct Timed {
    inner: Arc<dyn SyncProvider>,
    limit: Duration,
}

impl Timed {
    async fn run<T>(&self, f: impl Future<Output = Result<T>> + Send) -> Result<T> {
        tokio::time::timeout(self.limit, f)
            .await
            .map_err(|_| Error::new(ErrorCode::Timeout, "sync storage did not answer in time"))?
    }
}

#[async_trait]
impl SyncProvider for Timed {
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<()> {
        self.run(self.inner.put(name, data)).await
    }
    async fn get(&self, name: &str) -> Result<Vec<u8>> {
        self.run(self.inner.get(name)).await
    }
    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        self.run(self.inner.list(prefix)).await
    }
    async fn delete(&self, name: &str) -> Result<()> {
        self.run(self.inner.delete(name)).await
    }
}

struct Inner {
    store: Store,
    factory: Arc<dyn ProviderFactory>,
    options: SyncOptions,
    status: watch::Sender<SyncStatus>,
    /// One operation at a time.
    op: Mutex<()>,
    /// Open provider, to reuse connections and tokens.
    provider: std::sync::Mutex<Option<Arc<dyn SyncProvider>>>,
    kick: Notify,
    /// Copies of attachments whose pieces are intact but do not match the record: downloading them
    /// again would give the same.
    mismatched: std::sync::Mutex<HashSet<(String, NoteContent)>>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct SyncEngine(Arc<Inner>);

/// Result of a synchronization in which all the records were exchanged.
struct Synced {
    report: SyncReport,
    /// First damaged attachment found. It does not prevent anything else.
    damaged_blob: Option<Error>,
}

enum Step {
    Done(Synced),
    /// Changes appeared during the transfer of attachments: they go first.
    Again(SyncReport),
    /// The attachment changed halfway: start over with the new one.
    Restart,
}

impl SyncEngine {
    pub fn new(store: Store, factory: Arc<dyn ProviderFactory>, options: SyncOptions) -> Self {
        let status = SyncStatus {
            phase: SyncPhase::Off,
            provider: None,
            last_sync: None,
            pending_ops: 0,
            include_secrets: false,
        };
        Self(Arc::new(Inner {
            store,
            factory,
            options,
            status: watch::Sender::new(status),
            op: Mutex::new(()),
            provider: std::sync::Mutex::new(None),
            kick: Notify::new(),
            mismatched: std::sync::Mutex::default(),
        }))
    }

    pub(crate) fn store(&self) -> &Store {
        &self.0.store
    }

    pub(crate) fn kicked(&self) -> impl Future<Output = ()> + '_ {
        self.0.kick.notified()
    }

    /// Current state and its changes.
    pub fn status(&self) -> watch::Receiver<SyncStatus> {
        self.0.status.subscribe()
    }

    /// Rereads the status numbers from the database. With the vault locked, keeps the last ones.
    pub async fn refresh_status(&self) -> Result<()> {
        let att = match self.attachment().await {
            Err(e) if e.code == ErrorCode::VaultLocked => return Ok(()),
            other => other?,
        };
        let pending = self.0.store.pending_ops().await? + self.0.store.pending_blobs().await?;
        let include_secrets = self.0.store.include_secrets().await?;
        self.0.status.send_modify(|s| {
            s.pending_ops = pending;
            s.include_secrets = include_secrets;
            s.provider = att.as_ref().map(|a| describe(&a.config.0));
            s.last_sync = att.as_ref().and_then(|a| a.last_sync);
            match (&att, &s.phase) {
                (None, _) => s.phase = SyncPhase::Off,
                (Some(_), SyncPhase::Off) => s.phase = SyncPhase::Idle,
                _ => {}
            }
        });
        Ok(())
    }

    pub async fn is_configured(&self) -> Result<bool> {
        Ok(self.attachment().await?.is_some())
    }

    /// Asks the scheduler for a synchronization, without waiting for it.
    pub fn request_sync(&self) {
        self.0.kick.notify_one();
    }

    /// Starts storing the data at the provider, creating a new repository there.
    ///
    /// With `migrate`, first brings everything from the current provider and, at the end, leaves a
    /// notice there that the data moved; the other devices have to join the new one. If the
    /// destination is the repository already in use, it only updates the configuration (new
    /// credentials, for example). If it is another existing one, it fails with `AlreadyExists`: the
    /// way in is [`SyncEngine::join`].
    pub async fn configure(
        &self,
        config: SyncProviderConfig,
        migrate: bool,
        cancel: &CancellationToken,
    ) -> Result<()> {
        self.exclusive(cancel, async {
            let old = self.attachment().await?;
            let new = self.open_provider(&config).await?;
            let listing = match Listing::fetch(&*new).await {
                // A local folder that does not exist yet is created on the first write.
                Err(e) if e.code == ErrorCode::NotFound => Listing::default(),
                other => other?,
            };
            let generation = listing.next_generation();
            if let Some((_, meta)) = current_meta(&*new, &listing).await? {
                if let Some(old) = &old
                    && old.epoch == meta.epoch
                    && !meta.moved
                {
                    let mut att = old.clone();
                    att.config = SavedSyncConfig(config);
                    self.0.store.state_set(ATTACHMENT, &att).await?;
                    self.set_provider(Some(new));
                    return Ok(());
                }
                if !meta.moved {
                    return Err(Error::new(
                        ErrorCode::AlreadyExists,
                        "the destination already has Portopus data",
                    )
                    .with_detail(detail::REPOSITORY_EXISTS));
                }
            }
            let source = if migrate && old.is_some() {
                self.run_sync().await?;
                self.cached_provider().zip(self.attachment().await?)
            } else {
                None
            };
            let mut att = self.new_attachment(config, SymmetricKey::random()?, random_hex()?)?;
            att.meta_name = self.publish_meta(&*new, &att, generation, false).await?;
            self.attach(&att).await?;
            self.set_provider(Some(new));
            if let Some((provider, old)) = source {
                // Just a notice: the migration is already complete and does not fail because of it.
                let notice = async {
                    let next = Listing::fetch(&*provider).await?.next_generation();
                    self.publish_meta(&*provider, &old, next, true).await
                };
                if let Err(e) = notice.await {
                    tracing::warn!(code = ?e.code, "could not mark the old sync storage as moved");
                }
            }
            Ok(())
        })
        .await?;
        self.request_sync();
        Ok(())
    }

    /// Joins a repository created by another device, with that device's master password. Local data
    /// is combined with the remote data.
    pub async fn join(
        &self,
        config: SyncProviderConfig,
        password: Secret,
        cancel: &CancellationToken,
    ) -> Result<()> {
        self.exclusive(cancel, async {
            // Fails early if the vault is locked.
            self.0.store.share_envelope()?;
            let provider = self.open_provider(&config).await?;
            let listing = Listing::fetch(&*provider).await?;
            let Some((name, meta)) = current_meta(&*provider, &listing).await? else {
                return Err(missing_repository());
            };
            if meta.moved {
                return Err(moved());
            }
            let epoch = meta.epoch.clone();
            let meta_name = name.clone();
            let key = tokio::task::spawn_blocking(move || meta.unlock(&name, &password))
                .await
                .map_err(|_| Error::internal("background task failed"))??;
            let mut att = self.new_attachment(config, key, epoch)?;
            att.meta_name = meta_name;
            self.attach(&att).await?;
            self.set_provider(Some(provider));
            Ok(())
        })
        .await?;
        self.request_sync();
        Ok(())
    }

    /// Stops syncing. The local data stays, and so does what is at the provider.
    pub async fn disable(&self) -> Result<()> {
        let guard = self.0.op.lock().await;
        self.0
            .store
            .sync_detach(&[ATTACHMENT, INFLIGHT, ROTATION, REMOVALS])
            .await?;
        self.set_provider(None);
        drop(guard);
        self.set_phase(SyncPhase::Off);
        self.refresh_status().await
    }

    /// A complete synchronization: receives, sends and, if it is time, compacts. Interrupting at
    /// any point is safe.
    pub async fn sync_once(&self, cancel: &CancellationToken) -> Result<SyncReport> {
        self.exclusive(cancel, async {
            let synced = self.run_sync().await?;
            match synced.damaged_blob {
                Some(error) => {
                    self.set_phase(SyncPhase::Failed {
                        error: error.clone(),
                    });
                    Err(error)
                }
                None => Ok(synced.report),
            }
        })
        .await
    }

    /// Turning it on also sends the secrets that already exist. Turning it off does not delete
    /// those already sent; for that, rotate the key.
    pub async fn set_include_secrets(&self, enabled: bool) -> Result<()> {
        self.0.store.set_include_secrets(enabled).await?;
        self.refresh_status().await?;
        self.request_sync();
        Ok(())
    }

    /// Devices of the repository, from this one to those seen longest ago.
    pub async fn devices(&self, cancel: &CancellationToken) -> Result<Vec<SyncDevice>> {
        self.exclusive(cancel, async {
            let (att, provider) = self.current().await?;
            let listing = Listing::fetch(&*provider).await?;
            self.check_epoch(&att, &provider, &listing).await?;
            let mut devices: BTreeMap<String, SyncDevice> = BTreeMap::new();
            for (_, info) in self.infos(&att, &*provider, &listing).await? {
                let current = info.device_id == self.0.store.device_id();
                let device = SyncDevice {
                    id: info.device_id.clone(),
                    name: info.name,
                    platform: info.platform,
                    last_seen: info.last_seen,
                    current,
                };
                // Whoever left and came back appears in more than one stream.
                let entry = devices.entry(info.device_id).or_insert(device.clone());
                if device.last_seen > entry.last_seen {
                    *entry = device;
                }
            }
            let mut devices: Vec<_> = devices.into_values().collect();
            devices.sort_by_key(|d| (!d.current, std::cmp::Reverse(d.last_seen)));
            Ok(devices)
        })
        .await
    }

    /// Removes a device from the repository. What it published is preserved and it stops syncing,
    /// but it keeps what it already downloaded and the key: to block access, use
    /// [`SyncEngine::rotate_key`] afterwards.
    pub async fn remove_device(&self, id: &str, cancel: &CancellationToken) -> Result<()> {
        if id == self.0.store.device_id() {
            return Err(Error::invalid("use disable to leave from this device"));
        }
        self.exclusive(cancel, async {
            // The device being removed may be the one that left something damaged.
            if let Err(e) = self.run_sync().await
                && e.code != ErrorCode::Corrupted
            {
                return Err(e);
            }
            let (att, provider) = self.current().await?;
            let listing = Listing::fetch(&*provider).await?;
            let targets: Vec<String> = self
                .infos(&att, &*provider, &listing)
                .await?
                .into_iter()
                .filter(|(stream, info)| info.device_id == id && *stream != att.stream)
                .map(|(stream, _)| stream)
                .collect();
            if targets.is_empty() {
                return Err(Error::not_found("device"));
            }
            // Saved before starting: if it crashes halfway, the next synchronization finishes it.
            let mut removals: BTreeSet<String> = self.removals().await?;
            removals.extend(targets);
            self.0.store.state_set(REMOVALS, &removals).await?;
            match self.run_sync().await {
                Err(e) if e.code != ErrorCode::Corrupted || !self.removals().await?.is_empty() => {
                    Err(e)
                }
                _ => Ok(()),
            }
        })
        .await
    }

    /// Generates a new sync key and rewrites the data with it. The other devices stop until they
    /// join again with this one's master password; nothing they have pending is lost.
    pub async fn rotate_key(&self, password: Secret, cancel: &CancellationToken) -> Result<()> {
        self.0.store.verify_password(password).await?;
        self.exclusive(cancel, async {
            // Also completes an earlier interrupted rotation, whose key only this database has.
            self.run_sync().await?;
            let (old, provider) = self.current().await?;
            let mut att =
                self.new_attachment(old.config.0.clone(), SymmetricKey::random()?, random_hex()?)?;
            att.old_epochs = old.old_epochs.clone();
            att.old_epochs.push(old.epoch.clone());
            att.old_keys.clone_from(&old.old_keys);
            att.old_keys.insert(old.epoch.clone(), old.key.clone());
            let listing = Listing::fetch(&*provider).await?;
            let generation = listing.next_generation();
            // The new key must be saved before the repository points to it.
            self.0.store.state_set(ROTATION, &att).await?;
            att.meta_name = self
                .publish_meta(&*provider, &att, generation, false)
                .await?;
            self.attach(&att).await?;
            self.run_sync().await.map(drop)
        })
        .await
    }

    // Support

    /// One operation at a time, cancellable, reflected in the status.
    async fn exclusive<T>(
        &self,
        cancel: &CancellationToken,
        f: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let guard = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Error::cancelled()),
            guard = self.0.op.lock() => guard,
        };
        // If the operation does not complete a synchronization (or is dropped halfway), the status
        // goes back to what it was.
        struct Restore<'a>(&'a watch::Sender<SyncStatus>, SyncPhase);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                let previous = std::mem::replace(&mut self.1, SyncPhase::Idle);
                self.0.send_if_modified(|s| {
                    let syncing = matches!(s.phase, SyncPhase::Syncing);
                    if syncing {
                        s.phase = previous;
                    }
                    syncing
                });
            }
        }
        let previous = self.0.status.borrow().phase.clone();
        let restore = Restore(&self.0.status, previous);
        self.set_phase(SyncPhase::Syncing);
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(Error::cancelled()),
            r = f => r,
        };
        if result.is_err() {
            // The connection may have dropped: the next attempt opens another.
            self.set_provider(None);
        }
        drop(restore);
        drop(guard);
        self.refresh_status().await?;
        result
    }

    fn set_phase(&self, phase: SyncPhase) {
        self.0.status.send_modify(|s| s.phase = phase);
    }

    fn cached_provider(&self) -> Option<Arc<dyn SyncProvider>> {
        self.0
            .provider
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_provider(&self, provider: Option<Arc<dyn SyncProvider>>) {
        *self
            .0
            .provider
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = provider;
    }

    async fn attachment(&self) -> Result<Option<Attachment>> {
        self.0.store.state_get(ATTACHMENT).await
    }

    async fn removals(&self) -> Result<BTreeSet<String>> {
        Ok(self.0.store.state_get(REMOVALS).await?.unwrap_or_default())
    }

    async fn open_provider(&self, config: &SyncProviderConfig) -> Result<Arc<dyn SyncProvider>> {
        let limit = self.0.options.timeout;
        let inner = tokio::time::timeout(limit, self.0.factory.open(config))
            .await
            .map_err(|_| Error::new(ErrorCode::Timeout, "sync storage did not answer in time"))??;
        Ok(Arc::new(Timed { inner, limit }))
    }

    async fn current(&self) -> Result<(Attachment, Arc<dyn SyncProvider>)> {
        let att = self
            .attachment()
            .await?
            .ok_or_else(|| Error::invalid("sync is not configured"))?;
        let provider = match self.cached_provider() {
            Some(p) => p,
            None => {
                let p = self.open_provider(&att.config.0).await?;
                self.set_provider(Some(p.clone()));
                p
            }
        };
        Ok((att, provider))
    }

    fn new_attachment(
        &self,
        config: SyncProviderConfig,
        key: SymmetricKey,
        epoch: String,
    ) -> Result<Attachment> {
        Ok(Attachment {
            config: SavedSyncConfig(config),
            epoch,
            key: SyncKey(key),
            stream: random_hex()?,
            next_seq: 1,
            info_at: None,
            meta_name: String::new(),
            slot: self.0.store.share_envelope()?.0,
            last_sync: None,
            old_epochs: Vec::new(),
            old_keys: BTreeMap::new(),
        })
    }

    async fn attach(&self, att: &Attachment) -> Result<()> {
        self.0.store.sync_attach(ATTACHMENT, att).await?;
        self.0.store.state_remove(ROTATION).await?;
        self.0.store.state_remove(REMOVALS).await?;
        self.set_phase(SyncPhase::Idle);
        Ok(())
    }

    async fn publish_meta(
        &self,
        p: &dyn SyncProvider,
        att: &Attachment,
        generation: u64,
        moved: bool,
    ) -> Result<String> {
        let name = Name::Meta {
            generation,
            id: random_hex()?,
        }
        .to_string();
        let envelope = self.0.store.share_envelope()?;
        let meta = Meta::new(&name, &att.epoch, moved, &att.key.0, envelope)?;
        p.put(&name, meta.to_bytes()?).await?;
        Ok(name)
    }

    /// Checks whether the repository is still the one this device is attached to. Returns the name
    /// of the metadata in force.
    async fn check_epoch(
        &self,
        att: &Attachment,
        provider: &Arc<dyn SyncProvider>,
        listing: &Listing,
    ) -> Result<EpochCheck> {
        let mut current = att.meta_name.clone();
        let newest = listing.metas.first().map(|(_, name)| name);
        if newest != Some(&att.meta_name) {
            let Some((name, meta)) = current_meta(&**provider, listing).await? else {
                return Err(missing_repository());
            };
            let name = &name;
            if meta.epoch != att.epoch {
                let pending: Option<Attachment> = self.0.store.state_get(ROTATION).await?;
                return match pending {
                    Some(mut p) if p.epoch == meta.epoch => {
                        meta.verify(name, &p.key.0)?;
                        p.meta_name = name.clone();
                        Ok(EpochCheck::FinishRotation(Box::new(p)))
                    }
                    _ => Err(Error::new(
                        ErrorCode::Conflict,
                        "the sync key was replaced on another device",
                    )
                    .with_detail(detail::KEY_ROTATED)),
                };
            }
            meta.verify(name, &att.key.0)?;
            if meta.moved {
                return Err(moved());
            }
            current.clone_from(name);
        }
        if listing.is_removed(&att.epoch, &att.stream) {
            return Err(Error::new(
                ErrorCode::PermissionDenied,
                "this device was removed from sync",
            )
            .with_detail(detail::DEVICE_REMOVED));
        }
        Ok(EpochCheck::Same(current))
    }

    async fn run_sync(&self) -> Result<Synced> {
        let result = async {
            let (mut sent, mut received, mut restarts) = (0, 0, 0);
            // Each restart replaces the attachment with one that will not need this again.
            while restarts < 4 {
                match self.sync_step().await? {
                    Step::Done(mut synced) => {
                        synced.report.sent += sent;
                        synced.report.received += received;
                        return Ok(synced);
                    }
                    // At least one attachment was transferred, so this ends.
                    Step::Again(report) => {
                        sent += report.sent;
                        received += report.received;
                    }
                    Step::Restart => restarts += 1,
                }
            }
            Err(Error::new(
                ErrorCode::Conflict,
                "another device keeps writing with this identity",
            ))
        }
        .await;
        match &result {
            Ok(_) => self.set_phase(SyncPhase::Idle),
            Err(e) if e.code == ErrorCode::VaultLocked => {}
            Err(e) => self.set_phase(SyncPhase::Failed { error: e.clone() }),
        }
        result
    }

    async fn sync_step(&self) -> Result<Step> {
        let (mut att, provider) = self.current().await?;
        let p = &*provider;
        let mut listing = Listing::fetch(p).await?;
        match self.check_epoch(&att, &provider, &listing).await? {
            EpochCheck::FinishRotation(pending) => {
                self.attach(&pending).await?;
                return Ok(Step::Restart);
            }
            EpochCheck::Same(name) => att.meta_name = name,
        }

        // Someone wrote to our prefix: the database was copied or restored from another machine.
        let inflight = self.inflight(&att).await?;
        let expected = inflight.as_ref().map_or(att.next_seq, |i| i.seq + 1);
        if listing
            .stream(&att.epoch, &att.stream)
            .is_some_and(|s| s.last_seq() >= expected)
        {
            self.new_identity(&att).await?;
            return Ok(Step::Restart);
        }

        self.refresh_password(&mut att, p, &listing).await?;
        self.publish_info(&mut att, p, &listing).await?;

        // A damaged log does not prevent the others, nor the send; the error shows up at the end.
        let (received, damaged) = self.pull(&att, p, &mut listing).await?;
        let mut report = SyncReport { sent: 0, received };
        if !self.push(&mut att, p, inflight, &mut report).await? {
            self.new_identity(&att).await?;
            return Ok(Step::Restart);
        }
        // Only after the records, which are small and must not wait for the attachments.
        let Some(unsent) = self.push_blobs(&att, p, &listing, &mut report).await? else {
            return Ok(Step::Again(report));
        };
        let Some(unread) = self.pull_blobs(&att, p, &mut listing, &mut report).await? else {
            return Ok(Step::Again(report));
        };
        for target in self.removals().await? {
            if !self
                .finish_removal(&mut att, p, &target, &mut report)
                .await?
            {
                self.new_identity(&att).await?;
                return Ok(Step::Restart);
            }
        }
        self.clean_old_epochs(&mut att, p, &mut report).await?;
        self.compact(&att, p).await?;
        // A blocked log may have records that still use a content.
        if damaged.is_none() {
            self.clean_blobs(&att, p, listing).await?;
        }
        if let Some(e) = damaged {
            return Err(e);
        }
        att.last_sync = Some(self.0.store.now());
        self.0.store.state_set(ATTACHMENT, &att).await?;
        Ok(Step::Done(Synced {
            report,
            damaged_blob: unsent.or(unread),
        }))
    }

    async fn new_identity(&self, att: &Attachment) -> Result<()> {
        tracing::warn!("sync identity is in use elsewhere; adopting a new one");
        self.0.store.reset_device_id().await?;
        let mut fresh = att.clone();
        fresh.stream = random_hex()?;
        fresh.next_seq = 1;
        fresh.info_at = None;
        self.attach(&fresh).await
    }

    /// Republishes the metadata if the master password changed here and deletes the superseded
    /// ones, which would still open with the old password.
    async fn refresh_password(
        &self,
        att: &mut Attachment,
        p: &dyn SyncProvider,
        listing: &Listing,
    ) -> Result<()> {
        let (slot, _) = self.0.store.share_envelope()?;
        if slot != att.slot {
            let generation = listing.next_generation();
            att.meta_name = self.publish_meta(p, att, generation, false).await?;
            att.slot = slot;
            self.0.store.state_set(ATTACHMENT, att).await?;
        }
        // From the current one backwards; a newer one that did not open may belong to another
        // device.
        let superseded = listing
            .metas
            .iter()
            .skip_while(|(_, name)| *name > att.meta_name)
            .filter(|(_, name)| *name != att.meta_name);
        for (_, name) in superseded {
            p.delete(name).await?;
        }
        Ok(())
    }

    async fn publish_info(
        &self,
        att: &mut Attachment,
        p: &dyn SyncProvider,
        listing: &Listing,
    ) -> Result<()> {
        let now = self.0.store.now();
        let own = listing.stream(&att.epoch, &att.stream);
        let fresh = att
            .info_at
            .is_some_and(|at| now >= at && now - at < INFO_INTERVAL_MS);
        if fresh && own.is_some_and(|s| !s.infos.is_empty()) {
            return Ok(());
        }
        let last = own.and_then(|s| s.infos.keys().next_back()).copied();
        let info = Info {
            device_id: self.0.store.device_id(),
            name: self.0.options.device_name.clone(),
            platform: self.0.options.platform.clone(),
            last_seen: now,
        };
        let name = att.name(Part::Info(last.unwrap_or(0) + 1));
        p.put(&name, format::seal(&att.key.0, &name, &info)?)
            .await?;
        for old in own.into_iter().flat_map(|s| s.infos.values()) {
            p.delete(old).await?;
        }
        att.info_at = Some(now);
        self.0.store.state_set(ATTACHMENT, att).await
    }

    /// Most recent info of each stream that has not been removed yet.
    async fn infos(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        listing: &Listing,
    ) -> Result<Vec<(String, Info)>> {
        let streams = listing.epochs.get(&att.epoch).into_iter().flatten();
        let mut out = Vec::new();
        for (stream, objects) in streams {
            let Some(name) = objects.infos.values().next_back() else {
                continue;
            };
            if listing.is_removed(&att.epoch, stream) {
                continue;
            }
            match p.get(name).await {
                Ok(data) => out.push((stream.clone(), format::open(&att.key.0, name, &data)?)),
                // Replaced at this very moment by its owner; the next query finds it.
                Err(e) if e.code == ErrorCode::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    /// Applies what is new in the other streams. The second value is the first damage found.
    async fn pull(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        listing: &mut Listing,
    ) -> Result<(usize, Option<Error>)> {
        let (mut received, mut damaged) = (0, None);
        for _ in 0..RELIST {
            let cursors = self.0.store.cursors().await?;
            let mut again = false;
            damaged = None;
            for (stream, objects) in listing.epochs.get(&att.epoch).into_iter().flatten() {
                if *stream == att.stream {
                    continue;
                }
                let from = cursors.get(stream).copied().unwrap_or(0);
                match self
                    .pull_stream(att, p, stream, objects, from, &mut received)
                    .await
                {
                    Ok(()) => {}
                    // Compacted while it was being read: the new snapshot covers what disappeared.
                    Err(e) if e.code == ErrorCode::NotFound => again = true,
                    Err(e) if e.code == ErrorCode::Corrupted => damaged = Some(e),
                    Err(e) => return Err(e),
                }
            }
            if !again {
                break;
            }
            *listing = Listing::fetch(p).await?;
        }
        Ok((received, damaged))
    }

    async fn pull_stream(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        stream: &str,
        objects: &Stream,
        mut cursor: u64,
        received: &mut usize,
    ) -> Result<()> {
        // The snapshot is only needed when the log sequence no longer reaches this device.
        let mut damaged = None;
        for (seq, parts) in objects.complete_snapshots() {
            if seq <= cursor || (cursor + 1..=seq).all(|s| objects.logs.contains_key(&s)) {
                break;
            }
            let Some(changes) =
                skip_corrupted(read_all(p, &att.key.0, &parts).await, &mut damaged)?
            else {
                continue;
            };
            self.0
                .store
                .apply_remote(changes, Some((stream, seq)))
                .await?;
            *received += parts.len();
            cursor = seq;
            damaged = None;
            break;
        }
        if let Some(e) = damaged {
            return Err(e);
        }
        // Only up to the first gap: file services may deliver out of order.
        let ready: Vec<(u64, &str)> = (cursor + 1..)
            .map_while(|seq| objects.logs.get(&seq).map(|name| (seq, name.as_str())))
            .collect();
        let mut downloads = download(p, ready);
        while let Some((seq, name, data)) = downloads.try_next().await? {
            let batch: Batch = format::open(&att.key.0, name, &data)?;
            self.0
                .store
                .apply_remote(batch.changes, Some((stream, seq)))
                .await?;
            *received += 1;
        }
        Ok(())
    }

    /// Batch of this attachment that was prepared and not yet confirmed.
    async fn inflight(&self, att: &Attachment) -> Result<Option<Inflight>> {
        let saved: Option<Inflight> = self.0.store.state_get(INFLIGHT).await?;
        Ok(saved.filter(|i| i.stream == att.stream && i.seq == att.next_seq))
    }

    /// Sends the whole outbox. `false` if another device is using this stream.
    async fn push(
        &self,
        att: &mut Attachment,
        p: &dyn SyncProvider,
        mut inflight: Option<Inflight>,
        report: &mut SyncReport,
    ) -> Result<bool> {
        let store = &self.0.store;
        loop {
            let name = att.name(Part::Log(att.next_seq));
            let item = match inflight.take() {
                Some(item) => item,
                None => {
                    let Some(batch) = store.outbox_batch(self.0.options.batch_bytes).await? else {
                        break;
                    };
                    let content = BatchRef {
                        changes: &batch.changes,
                    };
                    let item = Inflight {
                        stream: att.stream.clone(),
                        seq: att.next_seq,
                        last: batch.last,
                        data: STANDARD.encode(format::seal(&att.key.0, &name, &content)?),
                    };
                    store.state_set(INFLIGHT, &item).await?;
                    item
                }
            };
            let data = STANDARD
                .decode(&item.data)
                .map_err(|_| Error::new(ErrorCode::Corrupted, "pending sync batch is damaged"))?;
            if !put_own(p, &att.key.0, &name, data).await? {
                return Ok(false);
            }
            att.next_seq += 1;
            store.outbox_ack(item.last, ATTACHMENT, att).await?;
            report.sent += 1;
        }
        store.state_remove(INFLIGHT).await?;
        Ok(true)
    }

    /// Combined content of a stream, in a stable order, and how far it goes. With `skip_damaged`,
    /// ignores whatever does not open.
    async fn fold(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        objects: &Stream,
        skip_damaged: bool,
    ) -> Result<(Vec<Change>, u64)> {
        let mut merged: BTreeMap<(String, String), Change> = BTreeMap::new();
        let mut add = |changes: Vec<Change>| {
            for change in changes {
                let key = (change.kind.clone(), change.id.clone());
                match merged.get_mut(&key) {
                    Some(existing) => drop(existing.merge(change)),
                    None => drop(merged.insert(key, change)),
                }
            }
        };
        let (mut seq, mut damaged) = (0, None);
        for (covered, parts) in objects.complete_snapshots() {
            if let Some(changes) =
                skip_corrupted(read_all(p, &att.key.0, &parts).await, &mut damaged)?
            {
                add(changes);
                seq = covered;
                break;
            }
        }
        let logs = objects.logs.range(seq + 1..);
        let mut downloads = download(p, logs.map(|(s, n)| (*s, n.as_str())).collect());
        while let Some((s, name, data)) = downloads.try_next().await? {
            if s != seq + 1 && !skip_damaged {
                // Compacting over a gap would delete data irretrievably.
                return Err(damaged.unwrap_or_else(|| {
                    Error::new(ErrorCode::Corrupted, "sync log has a missing object")
                }));
            }
            seq = s;
            match format::open::<Batch>(&att.key.0, name, &data) {
                Ok(batch) => add(batch.changes),
                Err(e) if skip_damaged && e.code == ErrorCode::Corrupted => {
                    tracing::warn!("skipping a damaged object of a removed device");
                }
                Err(e) => return Err(e),
            }
        }
        Ok((merged.into_values().collect(), seq))
    }

    /// Replaces our own log with a snapshot of it. Only the owner compacts, and from what is in the
    /// storage, so no device depends on when the others sync.
    async fn compact(&self, att: &Attachment, p: &dyn SyncProvider) -> Result<()> {
        if att.next_seq <= self.0.options.compact_after as u64 {
            return Ok(());
        }
        let listing = Listing::fetch(p).await?;
        let Some(own) = listing.stream(&att.epoch, &att.stream) else {
            return Ok(());
        };
        if own.logs.len() < self.0.options.compact_after {
            return Ok(());
        }
        let (mut changes, seq) = self.fold(att, p, own, false).await?;
        // A secret deleted by another device leaves here too.
        let tombstones: BTreeMap<String, Change> = self
            .0
            .store
            .tombstones(EntityKind::Secret)
            .await?
            .into_iter()
            .map(|c| (c.id.clone(), c))
            .collect();
        for change in &mut changes {
            if change.kind == EntityKind::Secret.as_str()
                && let Some(tombstone) = tombstones.get(&change.id)
            {
                change.merge(tombstone.clone());
            }
        }
        let parts = split(&changes, self.0.options.batch_bytes)?;
        let id = random_hex()?;
        let total =
            u32::try_from(parts.len()).map_err(|_| Error::internal("snapshot too large"))?;
        for (index, part) in (0..).zip(parts) {
            let name = att.name(Part::Snapshot {
                seq,
                id: id.clone(),
                index,
                total,
            });
            let content = BatchRef { changes: part };
            p.put(&name, format::seal(&att.key.0, &name, &content)?)
                .await?;
        }
        // The snapshot is complete: from here on, a crash only leaves leftovers for the next run.
        for name in own.data_names() {
            p.delete(name).await?;
        }
        Ok(())
    }

    /// Republishes in our own stream the content of a removed stream and deletes it. `false` if
    /// this device's identity is in use by another.
    async fn finish_removal(
        &self,
        att: &mut Attachment,
        p: &dyn SyncProvider,
        target: &str,
        report: &mut SyncReport,
    ) -> Result<bool> {
        // The mark comes before the read: after it, the removed device writes no more.
        let marker = att.name(Part::Removed(target.to_owned()));
        let sealed = format::seal(&att.key.0, &marker, &())?;
        match p.put(&marker, sealed).await {
            Err(e) if e.code != ErrorCode::AlreadyExists => return Err(e),
            _ => {}
        }
        let listing = Listing::fetch(p).await?;
        if let Some(objects) = listing.stream(&att.epoch, target) {
            let (mut changes, _) = self.fold(att, p, objects, true).await?;
            // Refused by every device, ours included.
            changes.retain(|c| EntityKind::parse(&c.kind).is_none_or(|k| k.syncs(true)));
            // Our own stream is never read back: what the removed device wrote after our last read,
            // or after a damaged item, would be missing here.
            self.0.store.apply_remote(changes.clone(), None).await?;
            self.0.store.outbox_add(&changes).await?;
            if !self.push(att, p, None, report).await? {
                return Ok(false);
            }
            // Even what no record uses: another device may still bring the record back.
            let lost = BTreeMap::from([(target, objects)]);
            self.keep_blobs(att, p, &listing, (&lost, &att.key.0), None, report)
                .await?;
            let markers = objects.removed.iter().map(|r| {
                Name::Object {
                    epoch: att.epoch.clone(),
                    stream: target.to_owned(),
                    part: Part::Removed(r.clone()),
                }
                .to_string()
            });
            // The marks it created remain valid, now in our name.
            for (old, removed) in markers.zip(&objects.removed) {
                let own = att.name(Part::Removed(removed.clone()));
                match p.put(&own, format::seal(&att.key.0, &own, &())?).await {
                    Err(e) if e.code != ErrorCode::AlreadyExists => return Err(e),
                    _ => p.delete(&old).await?,
                }
            }
            for name in objects.content_names() {
                p.delete(name).await?;
            }
        }
        let mut removals = self.removals().await?;
        removals.remove(target);
        self.0.store.state_set(REMOVALS, &removals).await?;
        Ok(true)
    }

    async fn clean_old_epochs(
        &self,
        att: &mut Attachment,
        p: &dyn SyncProvider,
        report: &mut SyncReport,
    ) -> Result<()> {
        if att.old_epochs.is_empty() {
            return Ok(());
        }
        let used: BTreeSet<String> = self
            .0
            .store
            .note_contents()
            .await?
            .into_iter()
            .map(|c| c.id)
            .collect();
        for epoch in &att.old_epochs {
            // Again for each one: the previous may have added contents to our stream.
            let listing = Listing::fetch(p).await?;
            let streams: BTreeMap<&str, &Stream> = listing
                .epochs
                .get(epoch)
                .into_iter()
                .flatten()
                .map(|(name, stream)| (name.as_str(), stream))
                .collect();
            if let Some(key) = att.old_keys.get(epoch) {
                self.keep_blobs(att, p, &listing, (&streams, &key.0), Some(&used), report)
                    .await?;
            }
            for (stream, objects) in streams {
                for name in objects.content_names() {
                    p.delete(name).await?;
                }
                for target in &objects.removed {
                    let part = Part::Removed(target.clone());
                    let name = Name::Object {
                        epoch: epoch.clone(),
                        stream: stream.to_owned(),
                        part,
                    };
                    p.delete(&name.to_string()).await?;
                }
            }
        }
        att.old_epochs.clear();
        att.old_keys.clear();
        self.0.store.state_set(ATTACHMENT, att).await
    }

    // Attachments

    /// There is something more urgent than the next attachment.
    async fn records_waiting(&self) -> Result<bool> {
        Ok(self.0.store.pending_ops().await? > 0)
    }

    /// Sends the contents in use that no stream has. Returns the first one that cannot be read
    /// here, or `None` if it stopped because there are records to send.
    async fn push_blobs(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        listing: &Listing,
        report: &mut SyncReport,
    ) -> Result<Option<Option<Error>>> {
        let store = &self.0.store;
        let (local, sent) = (store.blob_ids().await?, store.blobs_sent().await?);
        let elsewhere = listing.stored_blobs(&att.epoch, &[&att.stream]);
        let own = listing.stream(&att.epoch, &att.stream);
        let mut stored = Vec::new();
        let mut waiting = Vec::new();
        let mut missing = Vec::new();
        for content in store.note_contents().await? {
            let id = content.id;
            let confirmed =
                sent.contains(&id) && own.is_some_and(|s| s.complete_blob(&id).is_some());
            if confirmed {
                continue;
            }
            if !local.contains(&id) {
                if own.is_none_or(|s| s.complete_blob(&id).is_none())
                    && !elsewhere.contains(id.as_str())
                {
                    missing.push(id);
                }
                continue;
            }
            if elsewhere.contains(id.as_str()) {
                stored.push(id);
            } else {
                waiting.push(id);
            }
        }
        store.blobs_mark(&stored, BlobState::Stored).await?;
        // Whatever the last listing said, these are not there now.
        store.blobs_mark(&waiting, BlobState::Pending).await?;
        store.blobs_mark(&missing, BlobState::Pending).await?;
        let mut damaged = None;
        for id in waiting {
            match self.send_blob(att, p, own, &id, report).await {
                Ok(()) => {}
                Err(e) if e.code == ErrorCode::Corrupted => damaged = damaged.or(Some(e)),
                Err(e) => return Err(e),
            }
            self.refresh_status().await?;
            if self.records_waiting().await? {
                return Ok(None);
            }
        }
        Ok(Some(damaged))
    }

    /// Sends a content of this device, from where the previous attempt stopped.
    async fn send_blob(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        own: Option<&Stream>,
        id: &str,
        report: &mut SyncReport,
    ) -> Result<()> {
        let store = &self.0.store;
        let size = store.blob_size(id).await?.unwrap_or(0);
        let part = self.0.options.blob_part_bytes.max(1);
        // An empty file still has one part.
        let total = u32::try_from(size.div_ceil(part as u64).max(1))
            .map_err(|_| Error::internal("attachment too large"))?;
        let present = own.and_then(|s| s.blobs.get(&(id.to_owned(), total)));
        for index in 0..total {
            if already_sent(present, index) {
                continue;
            }
            let data = store
                .blob_read(id, u64::from(index) * part as u64, part)
                .await?;
            self.put_blob_part(att, p, id, (index, total), &data)
                .await?;
            report.sent += 1;
        }
        store.blobs_mark(&[id.to_owned()], BlobState::Sent).await
    }

    async fn put_blob_part(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        id: &str,
        (index, total): (u32, u32),
        plain: &[u8],
    ) -> Result<()> {
        let name = att.name(Part::Blob {
            id: id.to_owned(),
            index,
            total,
        });
        let data = format::seal_bytes(&att.key.0, &name, plain)?;
        match p.put(&name, data.clone()).await {
            Err(e) if e.code == ErrorCode::AlreadyExists => {}
            other => return other,
        }
        // Encrypting again gives other bytes, so what counts is the content.
        let existing = p.get(&name).await?;
        if format::open_bytes(&att.key.0, &name, &existing).is_ok_and(|old| **old == *plain) {
            return Ok(());
        }
        p.delete(&name).await?;
        p.put(&name, data).await
    }

    /// Downloads the contents in use that are missing here, one at a time. One that nobody has
    /// finished sending just waits. Returns the first damaged one, or `None` if it stopped because
    /// there are records to send.
    async fn pull_blobs(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        listing: &mut Listing,
        report: &mut SyncReport,
    ) -> Result<Option<Option<Error>>> {
        let store = &self.0.store;
        let mut damaged = None;
        for _ in 0..RELIST {
            damaged = None;
            let mut again = false;
            let local = store.blob_ids().await?;
            for content in store.note_contents().await? {
                if local.contains(&content.id) {
                    continue;
                }
                let mut failure = None;
                for (stream, objects) in listing.epochs.get(&att.epoch).into_iter().flatten() {
                    let Some(parts) = objects.complete_blob(&content.id) else {
                        continue;
                    };
                    match self.fetch_blob(att, p, stream, parts, &content).await {
                        Ok(()) => {
                            report.received += parts.len();
                            failure = None;
                            // Just verified, wherever it came from.
                            let state = if *stream == att.stream {
                                BlobState::Sent
                            } else {
                                BlobState::Stored
                            };
                            store
                                .blobs_mark(std::slice::from_ref(&content.id), state)
                                .await?;
                            if self.records_waiting().await? {
                                return Ok(None);
                            }
                            break;
                        }
                        // Its device was removed in the meantime; someone else has it now.
                        Err(e) if e.code == ErrorCode::NotFound => again = true,
                        Err(e) if e.code == ErrorCode::Corrupted => failure = Some(e),
                        Err(e) => return Err(e),
                    }
                }
                damaged = damaged.or(failure);
            }
            if !again {
                break;
            }
            *listing = Listing::fetch(p).await?;
        }
        Ok(Some(damaged))
    }

    fn mismatched(&self) -> std::sync::MutexGuard<'_, HashSet<(String, NoteContent)>> {
        self.0
            .mismatched
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    async fn fetch_blob(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        stream: &str,
        parts: &BTreeMap<u32, String>,
        content: &NoteContent,
    ) -> Result<()> {
        let mismatch = || {
            Error::new(
                ErrorCode::Corrupted,
                "attachment content does not match its record",
            )
        };
        let copy = (stream.to_owned(), content.clone());
        if self.mismatched().contains(&copy) {
            return Err(mismatch());
        }
        let read = async |name: &str| format::open_bytes(&att.key.0, name, &p.get(name).await?);
        // An interrupted upload can only have damaged the last part. Starting with it avoids
        // downloading the rest in vain on every synchronization.
        let mut names: Vec<&str> = parts.values().map(String::as_str).collect();
        let Some(last) = names.pop() else {
            return Err(mismatch());
        };
        let tail = read(last).await?;
        let mut writer = self.0.store.blob_writer("sync", &content.id).await?;
        let mut size = tail.len() as u64;
        for name in names {
            let data = read(name).await?;
            size += data.len() as u64;
            // Never stores more than the record announces.
            if size > content.size {
                break;
            }
            writer.write(&data).await?;
        }
        if size <= content.size {
            writer.write(&tail).await?;
        }
        let result = writer.finish(content).await;
        if result
            .as_ref()
            .is_err_and(|e| e.code == ErrorCode::Corrupted)
        {
            self.mismatched().insert(copy);
        }
        result
    }

    /// Before the streams of `lost` are deleted, copies to ours the contents that would go with
    /// them. `key` is the one they were written with; `only` limits the contents.
    async fn keep_blobs(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        listing: &Listing,
        (lost, key): (&BTreeMap<&str, &Stream>, &SymmetricKey),
        only: Option<&BTreeSet<String>>,
        report: &mut SyncReport,
    ) -> Result<()> {
        let store = &self.0.store;
        let except: Vec<&str> = lost.keys().copied().chain([att.stream.as_str()]).collect();
        let mut kept: BTreeSet<String> = listing
            .stored_blobs(&att.epoch, &except)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let own = listing.stream(&att.epoch, &att.stream);
        let sent = store.blobs_sent().await?;
        let own_ids = own.into_iter().flat_map(Stream::complete_blobs);
        kept.extend(own_ids.filter(|id| sent.contains(*id)).map(str::to_owned));
        for source in lost.values() {
            for id in source.complete_blobs() {
                if kept.contains(id) || only.is_some_and(|o| !o.contains(id)) {
                    continue;
                }
                let mut result = if store.has_blob(id).await? {
                    self.send_blob(att, p, own, id, report).await
                } else {
                    Err(Error::new(ErrorCode::Corrupted, "attachment is not here"))
                };
                if result
                    .as_ref()
                    .is_err_and(|e| e.code == ErrorCode::Corrupted)
                {
                    result = self.copy_blob(att, p, own, (source, key), id, report).await;
                }
                match result {
                    Ok(()) => drop(kept.insert(id.to_owned())),
                    // Another stream may have a good copy; otherwise, nobody had one.
                    Err(e) if e.code == ErrorCode::Corrupted => {
                        tracing::warn!("a damaged attachment could not be kept");
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }

    /// From one place of the storage to our stream, without going through the local database.
    async fn copy_blob(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        own: Option<&Stream>,
        (source, key): (&Stream, &SymmetricKey),
        id: &str,
        report: &mut SyncReport,
    ) -> Result<()> {
        let Some(parts) = source.complete_blob(id) else {
            return Ok(());
        };
        let total = u32::try_from(parts.len()).map_err(|_| Error::internal("too many parts"))?;
        let present = own.and_then(|s| s.blobs.get(&(id.to_owned(), total)));
        for (index, name) in parts {
            if already_sent(present, *index) {
                continue;
            }
            let data = format::open_bytes(key, name, &p.get(name).await?)?;
            self.put_blob_part(att, p, id, (*index, total), &data)
                .await?;
            report.sent += 1;
        }
        self.0
            .store
            .blobs_mark(&[id.to_owned()], BlobState::Sent)
            .await
    }

    /// An interrupted upload that is not resumed, because this device no longer uses the content,
    /// may look complete to a device that still does. Confirms it, or stops it from looking so.
    async fn settle_blobs(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        listing: &Listing,
    ) -> Result<()> {
        let store = &self.0.store;
        let sent = store.blobs_sent().await?;
        let own = listing.stream(&att.epoch, &att.stream);
        for ((id, total), parts) in own.into_iter().flat_map(|s| &s.blobs) {
            let Some(last) = parts.values().next_back() else {
                continue;
            };
            if parts.len() != *total as usize || sent.contains(id) {
                continue;
            }
            let data = match p.get(last).await {
                Err(e) if e.code == ErrorCode::NotFound => continue,
                other => other?,
            };
            match format::open_bytes(&att.key.0, last, &data) {
                Ok(_) => {
                    store
                        .blobs_mark(std::slice::from_ref(id), BlobState::Sent)
                        .await?;
                }
                Err(e) if e.code == ErrorCode::Corrupted => p.delete(last).await?,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Deletes from our stream, and from this device, the contents that no record has used for a
    /// while, and what is left of uploads that are no longer needed.
    async fn clean_blobs(
        &self,
        att: &Attachment,
        p: &dyn SyncProvider,
        mut listing: Listing,
    ) -> Result<()> {
        let store = &self.0.store;
        self.settle_blobs(att, p, &listing).await?;
        let used: BTreeSet<String> = store
            .note_contents()
            .await?
            .into_iter()
            .map(|c| c.id)
            .collect();
        // The first pass uses the listing from the beginning; only if there is something to delete is
        // it worth another.
        for fresh in [false, true] {
            if fresh {
                listing = Listing::fetch(p).await?;
            }
            let empty = Stream::default();
            let own = listing.stream(&att.epoch, &att.stream).unwrap_or(&empty);
            let ids = own.blobs.keys().map(|(id, _)| id.clone()).collect();
            let expired = store.blobs_unused(&ids, BLOB_GRACE_MS).await?;
            let elsewhere = listing.stored_blobs(&att.epoch, &[&att.stream]);
            let leftover = |id: &String, total: u32, parts: usize| {
                parts != total as usize
                    && (!used.contains(id)
                        || elsewhere.contains(id.as_str())
                        || own.complete_blob(id).is_some())
            };
            let garbage: Vec<&String> = own
                .blobs
                .iter()
                .filter(|((id, total), parts)| {
                    expired.contains(id) || leftover(id, *total, parts.len())
                })
                .flat_map(|(_, parts)| parts.values())
                .collect();
            if garbage.is_empty() && expired.is_empty() {
                return Ok(());
            }
            if fresh {
                for name in garbage {
                    p.delete(name).await?;
                }
                store.blobs_forget(&expired).await?;
            }
        }
        Ok(())
    }
}

/// Parts are sent in order, each after the previous was confirmed: only the last one present may be
/// incomplete.
fn already_sent(present: Option<&BTreeMap<u32, String>>, index: u32) -> bool {
    present.is_some_and(|parts| {
        parts.contains_key(&index) && parts.keys().next_back().is_some_and(|last| *last > index)
    })
}

enum EpochCheck {
    Same(String),
    FinishRotation(Box<Attachment>),
}

fn missing_repository() -> Error {
    Error::new(ErrorCode::NotFound, "no Portopus data at this location")
        .with_detail(detail::REPOSITORY_MISSING)
}

fn moved() -> Error {
    Error::new(
        ErrorCode::Conflict,
        "sync data was moved to another provider",
    )
    .with_detail(detail::MOVED)
}

/// Reads all the parts before returning anything.
async fn read_all(p: &dyn SyncProvider, key: &SymmetricKey, names: &[&str]) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    let mut downloads = download(p, names.iter().map(|n| (0, *n)).collect());
    while let Some((_, name, data)) = downloads.try_next().await? {
        changes.extend(format::open::<Batch>(key, name, &data)?.changes);
    }
    Ok(changes)
}

/// `None` for a damaged snapshot (a send that stopped halfway), keeping the error. The owner only
/// deletes the log after a whole snapshot, so there is always another path to the data.
fn skip_corrupted<T>(result: Result<T>, damaged: &mut Option<Error>) -> Result<Option<T>> {
    match result {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.code == ErrorCode::Corrupted => {
            *damaged = Some(e);
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// Metadata in force: the newest that is intact. An interrupted send must not make the repository
/// unusable.
async fn current_meta(p: &dyn SyncProvider, listing: &Listing) -> Result<Option<(String, Meta)>> {
    for (_, name) in &listing.metas {
        match Meta::from_bytes(&p.get(name).await?) {
            Ok(meta) => return Ok(Some((name.clone(), meta))),
            Err(e) if e.code == ErrorCode::Corrupted => {
                tracing::warn!("ignoring damaged sync metadata");
            }
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

/// Downloads in parallel, delivering in the requested order.
fn download<'a>(
    p: &'a dyn SyncProvider,
    names: Vec<(u64, &'a str)>,
) -> BoxStream<'a, Result<(u64, &'a str, Vec<u8>)>> {
    futures::stream::iter(names)
        .map(move |(seq, name)| async move { p.get(name).await.map(|data| (seq, name, data)) })
        .buffered(PARALLEL)
        .boxed()
}

/// Writes an item of our own log. `false` if there is already other valid content in its place.
async fn put_own(
    p: &dyn SyncProvider,
    key: &SymmetricKey,
    name: &str,
    data: Vec<u8>,
) -> Result<bool> {
    match p.put(name, data.clone()).await {
        Err(e) if e.code == ErrorCode::AlreadyExists => {}
        other => return other.map(|()| true),
    }
    // Either the confirmation of the previous send was lost, or it stopped halfway.
    let existing = p.get(name).await?;
    if existing == data {
        return Ok(true);
    }
    if format::open::<Batch>(key, name, &existing).is_ok() {
        return Ok(false);
    }
    p.delete(name).await?;
    p.put(name, data).await?;
    Ok(true)
}

/// Splits into parts of up to `max` bytes of JSON; at least one, even if empty.
fn split(changes: &[Change], max: usize) -> Result<Vec<&[Change]>> {
    let (mut parts, mut start, mut size) = (Vec::new(), 0, 0);
    for (i, change) in changes.iter().enumerate() {
        let len = Zeroizing::new(serde_json::to_vec(change)?).len();
        if size > 0 && size + len > max {
            parts.push(&changes[start..i]);
            (start, size) = (i, 0);
        }
        size += len;
    }
    parts.push(&changes[start..]);
    Ok(parts)
}
