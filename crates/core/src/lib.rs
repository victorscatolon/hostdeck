//! Modelos, erros e contratos compartilhados pelo núcleo. Sem dependência de UI ou de plataforma.
pub mod db;
pub mod error;
pub mod files;
pub mod hlc;
pub mod import;
pub mod model;
pub mod secret;
pub mod ssh;
pub mod sync;

pub use error::{Error, ErrorCode, Result};
pub use hlc::{Clock, Hlc};
pub use secret::Secret;

/// Identificador ordenável por tempo (UUID v7) em texto.
pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}
