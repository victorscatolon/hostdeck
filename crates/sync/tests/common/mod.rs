#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use async_trait::async_trait;
use hostdeck_core::model::Host;
use hostdeck_core::sync::SyncProviderConfig;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_store::Store;
use hostdeck_sync::{ProviderFactory, SyncEngine, SyncOptions, SyncProvider};
use hostdeck_vault::KdfParams;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

/// Gerador determinístico: uma falha se reproduz pela semente.
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
}

type Hook = Box<dyn FnOnce() -> futures::future::BoxFuture<'static, ()> + Send>;

/// Storage em memória compartilhado, com vários "locais" (um por caminho).
#[derive(Default)]
pub struct Cloud {
    pub places: Mutex<BTreeMap<String, BTreeMap<String, Vec<u8>>>>,
}

impl Cloud {
    pub fn objects(&self, place: &str) -> BTreeMap<String, Vec<u8>> {
        self.places
            .lock()
            .unwrap()
            .get(place)
            .cloned()
            .unwrap_or_default()
    }
    pub fn insert(&self, place: &str, name: &str, data: Vec<u8>) {
        let mut places = self.places.lock().unwrap();
        places
            .entry(place.into())
            .or_default()
            .insert(name.into(), data);
    }
}

/// Acesso de um dispositivo ao [`Cloud`], com falhas injetáveis.
pub struct Link {
    pub cloud: Arc<Cloud>,
    pub rng: Mutex<Rng>,
    /// Chance de falha por operação, em %.
    pub fault_rate: AtomicU64,
    pub offline: AtomicBool,
    /// Sinal da tentativa atual: uma "queda" cancela no meio da operação.
    pub crash: Mutex<CancellationToken>,
    pub before_get: Mutex<Option<Hook>>,
    pub written: Mutex<Vec<String>>,
}

impl Link {
    pub fn new(cloud: Arc<Cloud>, seed: u64) -> Arc<Self> {
        Arc::new(Self {
            cloud,
            rng: Mutex::new(Rng::new(seed)),
            fault_rate: AtomicU64::new(0),
            offline: AtomicBool::new(false),
            crash: Mutex::default(),
            before_get: Mutex::default(),
            written: Mutex::default(),
        })
    }
}

enum Fault {
    None,
    Before,
    After,
    Truncated,
    CrashBefore,
    CrashAfter,
}

struct MemoryProvider {
    link: Arc<Link>,
    place: String,
}

impl MemoryProvider {
    fn fault(&self) -> Fault {
        let mut rng = self.link.rng.lock().unwrap();
        if rng.below(100) >= self.link.fault_rate.load(Ordering::SeqCst) {
            return Fault::None;
        }
        match rng.below(5) {
            0 => Fault::Before,
            1 => Fault::After,
            2 => Fault::Truncated,
            3 => Fault::CrashBefore,
            _ => Fault::CrashAfter,
        }
    }

    async fn run<T>(
        &self,
        op: impl FnOnce(&mut BTreeMap<String, Vec<u8>>, bool) -> Result<T>,
    ) -> Result<T> {
        let network = || Error::new(ErrorCode::Network, "simulated failure");
        if self.link.offline.load(Ordering::SeqCst) {
            return Err(network());
        }
        let apply = |truncate| {
            let mut places = self.link.cloud.places.lock().unwrap();
            op(places.entry(self.place.clone()).or_default(), truncate)
        };
        let crash = async || {
            let token = self.link.crash.lock().unwrap().clone();
            token.cancel();
            std::future::pending::<()>().await;
        };
        match self.fault() {
            Fault::None => apply(false),
            Fault::Before => Err(network()),
            Fault::After => apply(false).and(Err(network())),
            Fault::Truncated => apply(true).and(Err(network())),
            Fault::CrashBefore => {
                crash().await;
                Err(network())
            }
            Fault::CrashAfter => {
                let _ = apply(false);
                crash().await;
                Err(network())
            }
        }
    }
}

#[async_trait]
impl SyncProvider for MemoryProvider {
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<()> {
        self.link.written.lock().unwrap().push(name.into());
        self.run(|objects, truncate| {
            if objects.contains_key(name) {
                return Err(Error::new(ErrorCode::AlreadyExists, "exists"));
            }
            let len = if truncate { data.len() / 2 } else { data.len() };
            objects.insert(name.into(), data[..len].to_vec());
            Ok(())
        })
        .await
    }
    async fn get(&self, name: &str) -> Result<Vec<u8>> {
        let hook = self.link.before_get.lock().unwrap().take();
        if let Some(hook) = hook {
            hook().await;
        }
        self.run(|objects, _| {
            objects
                .get(name)
                .cloned()
                .ok_or_else(|| Error::not_found("object"))
        })
        .await
    }
    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        self.run(|objects, _| {
            Ok(objects
                .keys()
                .filter(|n| n.starts_with(prefix))
                .cloned()
                .collect())
        })
        .await
    }
    async fn delete(&self, name: &str) -> Result<()> {
        self.run(|objects, _| {
            objects.remove(name);
            Ok(())
        })
        .await
    }
}

pub struct Factory(pub Arc<Link>);

#[async_trait]
impl ProviderFactory for Factory {
    async fn open(&self, config: &SyncProviderConfig) -> Result<Arc<dyn SyncProvider>> {
        let SyncProviderConfig::Folder { path } = config else {
            panic!("only folders in tests");
        };
        Ok(Arc::new(MemoryProvider {
            link: self.0.clone(),
            place: path.clone(),
        }))
    }
}

pub fn place(name: &str) -> SyncProviderConfig {
    SyncProviderConfig::Folder { path: name.into() }
}

pub fn pw(s: &str) -> Secret {
    Secret::new(s)
}

pub struct Device {
    pub dir: TempDir,
    pub name: String,
    pub store: Store,
    pub engine: SyncEngine,
    pub link: Arc<Link>,
    pub clock: Arc<AtomicU64>,
    options: SyncOptions,
}

pub const PASSWORD: &str = "master";
pub const NOW: u64 = 1_800_000_000_000;

impl Device {
    pub async fn new(cloud: &Arc<Cloud>, name: &str) -> Self {
        Self::with(cloud, name, 7, NOW, |_| {}).await
    }

    pub async fn with(
        cloud: &Arc<Cloud>,
        name: &str,
        seed: u64,
        now: u64,
        tune: impl FnOnce(&mut SyncOptions),
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(AtomicU64::new(now));
        let store = Self::open_store(dir.path(), &clock).await;
        store
            .create_vault_with(pw(PASSWORD), KdfParams::INSECURE_FAST)
            .await
            .unwrap();
        let link = Link::new(cloud.clone(), seed);
        let mut options = SyncOptions::new(name, "test");
        tune(&mut options);
        let engine = SyncEngine::new(
            store.clone(),
            Arc::new(Factory(link.clone())),
            options.clone(),
        );
        Self {
            dir,
            name: name.into(),
            store,
            engine,
            link,
            clock,
            options,
        }
    }

    pub async fn open_store(dir: &std::path::Path, clock: &Arc<AtomicU64>) -> Store {
        let clock = clock.clone();
        Store::open_with_time(&dir.join("deck.db"), move || clock.load(Ordering::SeqCst))
            .await
            .unwrap()
    }

    /// Encerra e abre de novo a partir do disco, como depois de uma queda.
    pub async fn restart(&mut self) {
        self.store.close().await;
        self.store = Self::open_store(self.dir.path(), &self.clock).await;
        self.store.unlock(pw(PASSWORD)).await.unwrap();
        self.engine = SyncEngine::new(
            self.store.clone(),
            Arc::new(Factory(self.link.clone())),
            self.options.clone(),
        );
    }

    pub async fn sync(&self) -> Result<hostdeck_sync::SyncReport> {
        let token = CancellationToken::new();
        *self.link.crash.lock().unwrap() = token.clone();
        self.engine.sync_once(&token).await
    }

    pub async fn create(&self) {
        self.engine
            .configure(place("a"), false, &CancellationToken::new())
            .await
            .unwrap();
        self.sync().await.unwrap();
    }

    pub async fn join(&self) {
        self.engine
            .join(place("a"), pw(PASSWORD), &CancellationToken::new())
            .await
            .unwrap();
        self.sync().await.unwrap();
    }

    pub async fn save_host(&self, id: &str, edit: impl FnOnce(&mut Host)) -> Host {
        let mut host = self.store.get::<Host>(id).await.unwrap_or(Host {
            id: id.into(),
            ..Host::default()
        });
        edit(&mut host);
        self.store.save(&host).await.unwrap()
    }

    pub async fn host_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .store
            .list::<Host>()
            .await
            .unwrap()
            .into_iter()
            .map(|h| h.name)
            .collect();
        names.sort();
        names
    }
}

pub async fn assert_converged(devices: &[&Device]) {
    let first = devices[0].store.sync_snapshot().await.unwrap();
    for d in &devices[1..] {
        let other = d.store.sync_snapshot().await.unwrap();
        for (a, b) in first.iter().zip(&other) {
            assert_eq!(
                String::from_utf8_lossy(a),
                String::from_utf8_lossy(b),
                "{} e {} divergem",
                devices[0].name,
                d.name
            );
        }
        assert_eq!(first.len(), other.len());
    }
}
