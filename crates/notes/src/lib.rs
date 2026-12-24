//! Notes: parser, links, search and Bases over the encrypted records of [`Store`].
//!
//! [`Notes`] keeps an index in memory while the vault is unlocked (ADR 0070). It is cheap to clone.
pub mod bases;
pub mod frontmatter;
pub mod parse;
mod service;

pub use service::Notes;
