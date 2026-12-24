//! End-to-end encrypted synchronization over an ordinary storage. Format in
//! `docs/sync-protocol.md`.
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

/// Values of `Error::detail` that call for a specific user action.
pub mod detail {
    /// The sync key was rotated on another device: join again with the password.
    pub const KEY_ROTATED: &str = "syncKeyRotated";
    /// This device was removed by another one: join again to resume syncing.
    pub const DEVICE_REMOVED: &str = "syncDeviceRemoved";
    /// The data was migrated to another provider.
    pub const MOVED: &str = "syncMoved";
    /// There is already Hostdeck data at the destination: use "join" instead of "set up".
    pub const REPOSITORY_EXISTS: &str = "syncRepositoryExists";
    /// The destination has no Hostdeck data.
    pub const REPOSITORY_MISSING: &str = "syncRepositoryMissing";
    /// The cloud service refused the saved token: authorize again.
    pub const OAUTH_EXPIRED: &str = "oauthExpired";
}
