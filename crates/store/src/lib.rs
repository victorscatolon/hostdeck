//! Persistência local: registros cifrados em SQLite, com merge por campo e outbox para o sync.
//!
//! [`Store`] é barato de clonar. Com o cofre trancado, tudo que lê ou grava dados devolve
//! `VaultLocked`.
mod backup;
mod change;
mod conflicts;
mod entities;
mod history;
mod known_hosts;
mod sync_config;
mod sync_state;
mod vault;
mod writer;

pub use backup::PlainRecord;
pub use change::{Cell, Change, Lost, Seen, Tombstone};
pub use history::HISTORY_LIMIT;
pub use sync_config::SavedSyncConfig;
pub use sync_state::OutboxBatch;

use hostdeck_core::model::{EntityKind, VaultState};
use hostdeck_core::{Clock, Error, ErrorCode, Hlc, Result};
use hostdeck_vault::Vault;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, SqlitePool};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use tokio::sync::broadcast;

type TimeSource = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Aviso emitido depois do commit. Quem ficar para trás no canal deve recarregar tudo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreEvent {
    Vault(VaultState),
    /// `remote` indica alteração vinda do sync.
    Changed {
        kind: EntityKind,
        id: String,
        remote: bool,
    },
    /// A lista de conflitos mudou.
    Conflicts,
    /// Há algo novo a enviar.
    Outbox,
}

struct Inner {
    pool: SqlitePool,
    vault: RwLock<Option<Arc<Vault>>>,
    clock: Mutex<Arc<Clock>>,
    now: TimeSource,
    /// Serializa escritas: o instante de cada alteração segue a ordem dos commits.
    write: tokio::sync::Mutex<()>,
    events: broadcast::Sender<StoreEvent>,
}

#[derive(Clone)]
pub struct Store(Arc<Inner>);

impl Store {
    /// Abre ou cria o banco e aplica as migrations. Banco de uma versão mais nova é recusado com
    /// `NewerFormat`.
    pub async fn open(path: &Path) -> Result<Self> {
        Self::open_with_time(path, now_ms).await
    }

    /// Como [`Store::open`], com fonte de tempo (ms desde 1970) injetável.
    pub async fn open_with_time(
        path: &Path,
        now: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Result<Self> {
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            // Um lote confirmado no provedor não pode sumir do banco numa queda de energia.
            .synchronous(SqliteSynchronous::Full)
            .pragma("secure_delete", "ON")
            .busy_timeout(std::time::Duration::from_secs(10));
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .map_err(db)?;
        sqlx::migrate!().run(&pool).await.map_err(migrate)?;

        let now: TimeSource = Arc::new(now);
        sqlx::query("INSERT OR IGNORE INTO meta (key, value) VALUES ('device_id', ?)")
            .bind(hostdeck_core::new_id())
            .execute(&pool)
            .await
            .map_err(db)?;
        let clock = load_clock(&pool, &now).await?;
        Ok(Self(Arc::new(Inner {
            pool,
            vault: RwLock::new(None),
            clock: Mutex::new(Arc::new(clock)),
            now,
            write: tokio::sync::Mutex::new(()),
            events: broadcast::channel(1024).0,
        })))
    }

    /// Fecha as conexões e consolida o WAL.
    pub async fn close(&self) {
        self.lock();
        self.0.pool.close().await;
    }

    pub fn subscribe(&self) -> broadcast::Receiver<StoreEvent> {
        self.0.events.subscribe()
    }

    pub fn device_id(&self) -> String {
        self.clock().device().to_owned()
    }

    /// Instante atual segundo a fonte de tempo do banco.
    pub fn now(&self) -> u64 {
        (self.0.now)()
    }

    fn clock(&self) -> Arc<Clock> {
        self.0
            .clock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Assume uma identidade nova. Necessário quando o banco foi copiado de outro dispositivo:
    /// dois autores com o mesmo id quebrariam a ordem do relógio.
    pub async fn reset_device_id(&self) -> Result<String> {
        let _guard = self.0.write.lock().await;
        let id = hostdeck_core::new_id();
        sqlx::query("UPDATE meta SET value = ? WHERE key = 'device_id'")
            .bind(&id)
            .execute(&self.0.pool)
            .await
            .map_err(db)?;
        let clock = load_clock(&self.0.pool, &self.0.now).await?;
        *self.0.clock.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(clock);
        Ok(id)
    }

    fn unlocked(&self) -> Result<Arc<Vault>> {
        self.0
            .vault
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| Error::new(ErrorCode::VaultLocked, "vault is locked"))
    }

    fn emit(&self, event: StoreEvent) {
        // Sem assinantes não há o que avisar.
        let _ = self.0.events.send(event);
    }
}

async fn load_clock(pool: &SqlitePool, now: &TimeSource) -> Result<Clock> {
    let device: String =
        sqlx::query("SELECT CAST(value AS TEXT) FROM meta WHERE key = 'device_id'")
            .fetch_one(pool)
            .await
            .and_then(|r| r.try_get(0))
            .map_err(db)?;
    let last = sqlx::query("SELECT ms, counter FROM seen ORDER BY ms DESC, counter DESC LIMIT 1")
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    let last = match last {
        Some(row) => Some(Hlc {
            ms: get_u64(&row, 0)?,
            counter: row.try_get(1).map_err(db)?,
            device: String::new(),
        }),
        None => None,
    };
    let now = now.clone();
    Ok(Clock::with_source(device, last.as_ref(), move || now()))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn get_u64(row: &sqlx::sqlite::SqliteRow, column: usize) -> Result<u64> {
    let v: i64 = row.try_get(column).map_err(db)?;
    u64::try_from(v).map_err(|_| Error::new(ErrorCode::Corrupted, "negative value in database"))
}

/// SQLite só tem inteiros com sinal.
fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// Os textos do SQLite citam só nomes do esquema, nunca valores.
fn db(e: sqlx::Error) -> Error {
    let code = match &e {
        // 11 = CORRUPT, 26 = NOTADB.
        sqlx::Error::Database(d) if matches!(d.code().as_deref(), Some("11" | "26")) => {
            ErrorCode::Corrupted
        }
        _ => ErrorCode::Io,
    };
    Error::new(code, format!("local database: {e}"))
}

fn migrate(e: sqlx::migrate::MigrateError) -> Error {
    use sqlx::migrate::MigrateError as M;
    match e {
        M::VersionMissing(_) | M::VersionTooNew(..) => Error::new(
            ErrorCode::NewerFormat,
            "local database was created by a newer version of the app",
        ),
        M::Execute(e) => db(e),
        e => Error::new(ErrorCode::Io, format!("local database migration: {e}")),
    }
}
