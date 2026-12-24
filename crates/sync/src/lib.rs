//! Sincronização cifrada ponta a ponta sobre um storage comum. Formato em `docs/sync-protocol.md`.
mod backup;
mod engine;
mod format;
pub mod oauth;
pub mod provider;
mod scheduler;

pub use backup::{export_backup, import_backup};
pub use engine::{ProviderFactory, SyncEngine, SyncOptions, SyncReport};
pub use provider::{Providers, SshConnector, SyncProvider};
pub use scheduler::SyncScheduler;

/// Valores de `Error::detail` que pedem uma ação específica do usuário.
pub mod detail {
    /// A chave de sync foi trocada em outro dispositivo: entrar de novo com a senha.
    pub const KEY_ROTATED: &str = "syncKeyRotated";
    /// Este dispositivo foi removido por outro: entrar de novo para voltar a sincronizar.
    pub const DEVICE_REMOVED: &str = "syncDeviceRemoved";
    /// Os dados foram migrados para outro provedor.
    pub const MOVED: &str = "syncMoved";
    /// Já existem dados do Hostdeck no destino: usar "entrar" em vez de "configurar".
    pub const REPOSITORY_EXISTS: &str = "syncRepositoryExists";
    /// O destino não tem dados do Hostdeck.
    pub const REPOSITORY_MISSING: &str = "syncRepositoryMissing";
    /// O serviço de nuvem recusou o token salvo: autorizar de novo.
    pub const OAUTH_EXPIRED: &str = "oauthExpired";
}
