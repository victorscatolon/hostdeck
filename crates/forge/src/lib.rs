//! Reads and acts on the git services (GitLab, GitHub, Gitea) through their APIs. It does not run `git`.
pub mod attention;
pub mod service;
pub mod services;
mod text;
mod value;

pub use service::{AccountConfig, Forge, ForgeWork, capabilities, connect, health};
