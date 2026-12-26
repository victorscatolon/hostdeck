//! Models, errors and contracts shared by the core. No UI or platform dependency.
pub mod api;
pub mod boards;
pub mod containers;
pub mod db;
pub mod desktop;
pub mod error;
pub mod files;
pub mod forge;
pub mod hlc;
pub mod import;
pub mod mcp;
pub mod model;
pub mod notes;
pub mod observe;
pub mod secret;
pub mod ssh;
pub mod sync;
pub mod template;

pub use error::{Error, ErrorCode, Result};
pub use hlc::{Clock, Hlc};
pub use secret::Secret;

/// Time-sortable identifier (UUID v7) as text.
pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}
