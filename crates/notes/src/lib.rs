//! Notes: parser, links, search and Bases over the encrypted records of [`Store`].
//!
//! [`Notes`] keeps an index in memory while the vault is unlocked (ADR 0070). It is cheap to clone.
//!
//! [`Store`]: hostdeck_store::Store
pub mod bases;
mod canvas;
pub mod frontmatter;
mod graph;
mod index;
mod links;
pub mod parse;
mod rename;
mod search;
mod service;
mod text;

pub use links::{VaultPaths, check_name, clean_name};
pub use service::Notes;
pub use text::mime;
