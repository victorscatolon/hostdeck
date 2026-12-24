//! Motor de sincronização. Cada passo pode ser interrompido e repetido: o que já foi feito é
//! reconhecido pelo estado salvo no banco e pelos objetos no storage.
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::stream::BoxStream;
use futures::{StreamExt, TryStreamExt};
use hostdeck_core::model::EntityKind;
use hostdeck_core::sync::{SyncDevice, SyncPhase, SyncProviderConfig, SyncStatus};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_store::{Change, SavedSyncConfig, Store};
use hostdeck_vault::{PasswordSlot, SymmetricKey};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};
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

/// Objetos baixados ao mesmo tempo de um log.
const PARALLEL: usize = 8;
/// Vezes que a lista é refeita quando uma compactação alheia apaga objetos durante a leitura.
const RELIST: usize = 5;
const INFO_INTERVAL_MS: u64 = 60 * 60 * 1000;

/// Constrói o provedor a partir da configuração. O app usa [`crate::Providers`].
#[async_trait]
pub trait ProviderFactory: Send + Sync {
    async fn open(&self, config: &SyncProviderConfig) -> Result<Arc<dyn SyncProvider>>;
}

#[derive(Debug, Clone)]
pub struct SyncOptions {
    /// Nome deste dispositivo na lista de dispositivos (só visível a quem tem a chave).
    pub device_name: String,
    pub platform: String,
    /// Itens no log próprio que disparam a compactação.
    pub compact_after: usize,
    /// Tamanho aproximado de cada objeto, antes de comprimir.
    pub batch_bytes: usize,
    /// Limite de cada operação no provedor.
    pub timeout: Duration,
}

impl SyncOptions {
    pub fn new(device_name: impl Into<String>, platform: impl Into<String>) -> Self {
        Self {
            device_name: device_name.into(),
            platform: platform.into(),
            compact_after: 64,
            batch_bytes: 1024 * 1024,
            timeout: Duration::from_secs(180),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Objetos enviados e recebidos.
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

/// Vínculo deste dispositivo com um repositório. Fica cifrado no banco local.
#[derive(Clone, Serialize, Deserialize)]
struct Attachment {
    config: SavedSyncConfig,
    /// Muda a cada troca de chave ou de provedor; separa os objetos de uma chave dos de outra.
    epoch: String,
    key: SyncKey,
    /// Prefixo em que só este dispositivo escreve. Novo a cada vínculo.
    stream: String,
    next_seq: u64,
    /// `last_seen` publicado por último.
    info_at: Option<u64>,
    /// Metadados já verificados.
    meta_name: String,
    /// Envelope da senha local já publicado (ou o que valia ao entrar): se mudar, a senha
    /// mestra foi trocada aqui e os metadados precisam ser refeitos.
    slot: PasswordSlot,
    last_sync: Option<u64>,
    /// Épocas substituídas por este dispositivo, a apagar do storage.
    #[serde(default)]
    old_epochs: Vec<String>,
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

/// Lote já cifrado, salvo antes do envio: depois de uma queda, a nova tentativa manda
/// exatamente os mesmos bytes no mesmo nome.
#[derive(Serialize, Deserialize)]
struct Inflight {
    stream: String,
    seq: u64,
    last: i64,
    data: String,
}

/// Objetos presentes no storage.
#[derive(Default)]
struct Listing {
    /// Do mais novo para o mais antigo.
    metas: Vec<(u64, String)>,
    epochs: BTreeMap<String, BTreeMap<String, Stream>>,
}

#[derive(Default)]
struct Stream {
    logs: BTreeMap<u64, String>,
    /// (seq, id) -> partes presentes e total esperado.
    snapshots: BTreeMap<(u64, String), (BTreeMap<u32, String>, u32)>,
    infos: BTreeMap<u64, String>,
    removed: Vec<String>,
}

impl Stream {
    /// Snapshots com todas as partes presentes, do mais novo para o mais antigo.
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
    fn data_names(&self) -> impl Iterator<Item = &String> {
        let snapshots = self.snapshots.values().flat_map(|(p, _)| p.values());
        snapshots.chain(self.logs.values())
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

    fn is_removed(&self, epoch: &str, stream: &str) -> bool {
        self.epochs
            .get(epoch)
            .is_some_and(|s| s.values().any(|s| s.removed.iter().any(|r| r == stream)))
    }
}

/// Limita o tempo de cada operação, qualquer que seja o provedor.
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
    /// Uma operação por vez.
    op: Mutex<()>,
    /// Provedor aberto, para reaproveitar conexões e tokens.
    provider: std::sync::Mutex<Option<Arc<dyn SyncProvider>>>,
    kick: Notify,
}

/// Barato de clonar.
#[derive(Clone)]
pub struct SyncEngine(Arc<Inner>);

enum Step {
    Done(SyncReport),
    /// O vínculo mudou no meio do caminho: recomeçar com o novo.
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
        }))
    }

    pub(crate) fn store(&self) -> &Store {
        &self.0.store
    }

    pub(crate) fn kicked(&self) -> impl Future<Output = ()> + '_ {
        self.0.kick.notified()
    }

    /// Estado atual e suas mudanças.
    pub fn status(&self) -> watch::Receiver<SyncStatus> {
        self.0.status.subscribe()
    }

    /// Relê do banco os números do status. Com o cofre trancado, mantém os últimos.
    pub async fn refresh_status(&self) -> Result<()> {
        let att = match self.attachment().await {
            Err(e) if e.code == ErrorCode::VaultLocked => return Ok(()),
            other => other?,
        };
        let pending = self.0.store.pending_ops().await?;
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

    /// Pede uma sincronização ao agendador, sem esperar por ela.
    pub fn request_sync(&self) {
        self.0.kick.notify_one();
    }

    /// Passa a guardar os dados no provedor, criando um repositório novo nele.
    ///
    /// Com `migrate`, primeiro traz tudo do provedor atual e, no fim, avisa nele que os dados
    /// mudaram de lugar; os outros dispositivos precisam entrar no novo. Se o destino for o
    /// repositório já em uso, só atualiza a configuração (credenciais novas, por exemplo). Se for
    /// outro já existente, falha com `AlreadyExists`: o caminho é [`SyncEngine::join`].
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
                // Pasta local que ainda não existe é criada na primeira escrita.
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
                        "the destination already has Hostdeck data",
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
                // Só um aviso: a migração já está concluída e não falha por causa dele.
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

    /// Entra em um repositório criado por outro dispositivo, com a senha mestra dele. Os dados
    /// locais são combinados com os remotos.
    pub async fn join(
        &self,
        config: SyncProviderConfig,
        password: Secret,
        cancel: &CancellationToken,
    ) -> Result<()> {
        self.exclusive(cancel, async {
            // Falha cedo se o cofre estiver trancado.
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

    /// Para de sincronizar. Os dados locais ficam, e o que está no provedor também.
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

    /// Uma sincronização completa: recebe, envia e, se for hora, compacta. Interromper em
    /// qualquer ponto é seguro.
    pub async fn sync_once(&self, cancel: &CancellationToken) -> Result<SyncReport> {
        self.exclusive(cancel, self.run_sync()).await
    }

    /// Ligar envia também os segredos já existentes. Desligar não apaga os já enviados; para
    /// isso, troque a chave.
    pub async fn set_include_secrets(&self, enabled: bool) -> Result<()> {
        self.0.store.set_include_secrets(enabled).await?;
        self.refresh_status().await?;
        self.request_sync();
        Ok(())
    }

    /// Dispositivos do repositório, deste para os vistos há mais tempo.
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
                // Quem saiu e voltou aparece em mais de um stream.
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

    /// Remove um dispositivo do repositório. O que ele publicou é preservado e ele para de
    /// sincronizar, mas continua com o que já baixou e com a chave: para barrar o acesso, use
    /// depois [`SyncEngine::rotate_key`].
    pub async fn remove_device(&self, id: &str, cancel: &CancellationToken) -> Result<()> {
        if id == self.0.store.device_id() {
            return Err(Error::invalid("use disable to leave from this device"));
        }
        self.exclusive(cancel, async {
            self.run_sync().await?;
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
            // Salvo antes de começar: se cair no meio, a próxima sincronização termina.
            let mut removals: BTreeSet<String> = self.removals().await?;
            removals.extend(targets);
            self.0.store.state_set(REMOVALS, &removals).await?;
            self.run_sync().await.map(drop)
        })
        .await
    }

    /// Gera uma chave de sync nova e regrava os dados com ela. Os outros dispositivos param até
    /// entrarem de novo com a senha mestra deste; nada que tenham de pendente se perde.
    pub async fn rotate_key(&self, password: Secret, cancel: &CancellationToken) -> Result<()> {
        self.0.store.verify_password(password).await?;
        self.exclusive(cancel, async {
            // Também conclui uma troca anterior interrompida, da qual só este banco tem a chave.
            self.run_sync().await?;
            let (old, provider) = self.current().await?;
            let mut att =
                self.new_attachment(old.config.0.clone(), SymmetricKey::random()?, random_hex()?)?;
            att.old_epochs = old.old_epochs.clone();
            att.old_epochs.push(old.epoch.clone());
            let listing = Listing::fetch(&*provider).await?;
            let generation = listing.next_generation();
            // A chave nova precisa estar salva antes de o repositório apontar para ela.
            self.0.store.state_set(ROTATION, &att).await?;
            att.meta_name = self
                .publish_meta(&*provider, &att, generation, false)
                .await?;
            self.attach(&att).await?;
            self.run_sync().await.map(drop)
        })
        .await
    }

    // Suporte

    /// Uma operação por vez, cancelável, refletida no status.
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
        // Se a operação não concluir uma sincronização (ou for descartada no meio), o status
        // volta ao que era.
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
            // A conexão pode ter caído: a próxima tentativa abre outra.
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

    /// Confere se o repositório ainda é o mesmo a que este dispositivo está vinculado. Devolve o
    /// nome dos metadados em vigor.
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

    async fn run_sync(&self) -> Result<SyncReport> {
        let result = async {
            // Cada reinício troca o vínculo por um que não volta a precisar disso.
            for _ in 0..4 {
                if let Step::Done(report) = self.sync_step().await? {
                    return Ok(report);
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

        // Alguém escreveu no nosso prefixo: o banco foi copiado ou restaurado de outra máquina.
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

        // Um log danificado não impede os outros, nem o envio; o erro aparece no fim.
        let (received, damaged) = self.pull(&att, p, &mut listing).await?;
        let mut report = SyncReport { sent: 0, received };
        if !self.push(&mut att, p, inflight, &mut report).await? {
            self.new_identity(&att).await?;
            return Ok(Step::Restart);
        }
        for target in self.removals().await? {
            if !self
                .finish_removal(&mut att, p, &target, &mut report)
                .await?
            {
                self.new_identity(&att).await?;
                return Ok(Step::Restart);
            }
        }
        self.clean_old_epochs(&mut att, p, &listing).await?;
        self.compact(&att, p).await?;
        if let Some(e) = damaged {
            return Err(e);
        }
        att.last_sync = Some(self.0.store.now());
        self.0.store.state_set(ATTACHMENT, &att).await?;
        Ok(Step::Done(report))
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

    /// Republica os metadados se a senha mestra mudou aqui e apaga os superados, que ainda
    /// abririam com a senha antiga.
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
        // Do atual para trás; um mais novo que não abriu pode ser de outro dispositivo.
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

    /// Info mais recente de cada stream que ainda não foi removido.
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
                // Substituída neste instante pelo dono; a próxima consulta a encontra.
                Err(e) if e.code == ErrorCode::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    /// Aplica o que há de novo nos outros streams. O segundo valor é o primeiro dano encontrado.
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
                    // Compactado enquanto era lido: o snapshot novo cobre o que sumiu.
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
        // O snapshot só é preciso quando a sequência do log já não alcança este dispositivo.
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
        // Só até a primeira lacuna: serviços de arquivo podem entregar fora de ordem.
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

    /// Lote preparado e ainda não confirmado deste vínculo.
    async fn inflight(&self, att: &Attachment) -> Result<Option<Inflight>> {
        let saved: Option<Inflight> = self.0.store.state_get(INFLIGHT).await?;
        Ok(saved.filter(|i| i.stream == att.stream && i.seq == att.next_seq))
    }

    /// Envia toda a outbox. `false` se outro dispositivo estiver usando este stream.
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

    /// Conteúdo combinado de um stream, em ordem estável, e até onde ele vai. Com `skip_damaged`,
    /// ignora o que não abrir.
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
                // Compactar por cima de uma lacuna apagaria dados sem volta.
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

    /// Troca o log próprio por um snapshot dele. Só o dono compacta, e a partir do que está no
    /// storage, então nenhum dispositivo depende de quando os outros sincronizam.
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
        // Segredo excluído por outro dispositivo também sai daqui.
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
        // O snapshot já está completo: a partir daqui uma queda só deixa sobras para a próxima.
        for name in own.data_names() {
            p.delete(name).await?;
        }
        Ok(())
    }

    /// Republica no próprio stream o conteúdo de um stream removido e o apaga. `false` se a
    /// identidade deste dispositivo estiver em uso por outro.
    async fn finish_removal(
        &self,
        att: &mut Attachment,
        p: &dyn SyncProvider,
        target: &str,
        report: &mut SyncReport,
    ) -> Result<bool> {
        // A marca vem antes da leitura: depois dela o removido não escreve mais.
        let marker = att.name(Part::Removed(target.to_owned()));
        let sealed = format::seal(&att.key.0, &marker, &())?;
        match p.put(&marker, sealed).await {
            Err(e) if e.code != ErrorCode::AlreadyExists => return Err(e),
            _ => {}
        }
        let listing = Listing::fetch(p).await?;
        if let Some(objects) = listing.stream(&att.epoch, target) {
            let (changes, _) = self.fold(att, p, objects, true).await?;
            self.0.store.outbox_add(&changes).await?;
            if !self.push(att, p, None, report).await? {
                return Ok(false);
            }
            let markers = objects.removed.iter().map(|r| {
                Name::Object {
                    epoch: att.epoch.clone(),
                    stream: target.to_owned(),
                    part: Part::Removed(r.clone()),
                }
                .to_string()
            });
            // As marcas que ele criou continuam valendo, agora em nosso nome.
            for (old, removed) in markers.zip(&objects.removed) {
                let own = att.name(Part::Removed(removed.clone()));
                match p.put(&own, format::seal(&att.key.0, &own, &())?).await {
                    Err(e) if e.code != ErrorCode::AlreadyExists => return Err(e),
                    _ => p.delete(&old).await?,
                }
            }
            for name in objects.data_names().chain(objects.infos.values()) {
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
        listing: &Listing,
    ) -> Result<()> {
        if att.old_epochs.is_empty() {
            return Ok(());
        }
        for epoch in &att.old_epochs {
            for (stream, objects) in listing.epochs.get(epoch).into_iter().flatten() {
                for name in objects.data_names().chain(objects.infos.values()) {
                    p.delete(name).await?;
                }
                for target in &objects.removed {
                    let part = Part::Removed(target.clone());
                    let name = Name::Object {
                        epoch: epoch.clone(),
                        stream: stream.clone(),
                        part,
                    };
                    p.delete(&name.to_string()).await?;
                }
            }
        }
        att.old_epochs.clear();
        self.0.store.state_set(ATTACHMENT, att).await
    }
}

enum EpochCheck {
    Same(String),
    FinishRotation(Box<Attachment>),
}

fn missing_repository() -> Error {
    Error::new(ErrorCode::NotFound, "no Hostdeck data at this location")
        .with_detail(detail::REPOSITORY_MISSING)
}

fn moved() -> Error {
    Error::new(
        ErrorCode::Conflict,
        "sync data was moved to another provider",
    )
    .with_detail(detail::MOVED)
}

/// Lê todas as partes antes de devolver qualquer coisa.
async fn read_all(p: &dyn SyncProvider, key: &SymmetricKey, names: &[&str]) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    let mut downloads = download(p, names.iter().map(|n| (0, *n)).collect());
    while let Some((_, name, data)) = downloads.try_next().await? {
        changes.extend(format::open::<Batch>(key, name, &data)?.changes);
    }
    Ok(changes)
}

/// `None` para um snapshot danificado (um envio que parou no meio), guardando o erro. O dono só
/// apaga o log depois de um snapshot inteiro, então sempre há outro caminho até os dados.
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

/// Metadados em vigor: os mais novos que estejam inteiros. Um envio interrompido não pode
/// inutilizar o repositório.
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

/// Baixa em paralelo, entregando na ordem pedida.
fn download<'a>(
    p: &'a dyn SyncProvider,
    names: Vec<(u64, &'a str)>,
) -> BoxStream<'a, Result<(u64, &'a str, Vec<u8>)>> {
    futures::stream::iter(names)
        .map(move |(seq, name)| async move { p.get(name).await.map(|data| (seq, name, data)) })
        .buffered(PARALLEL)
        .boxed()
}

/// Grava um item do próprio log. `false` se já houver outro conteúdo válido no lugar.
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
    // Ou a confirmação do envio anterior se perdeu, ou ele parou no meio.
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

/// Divide em partes de até `max` bytes de JSON; ao menos uma, mesmo vazia.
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
