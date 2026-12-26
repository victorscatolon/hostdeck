//! Reads and acts on the git services (GitLab, GitHub, Gitea) through their APIs. It does not run `git`.
pub mod attention;
pub mod renew;
pub mod service;
pub mod services;
mod text;
mod value;

pub use renew::{TokenHome, renew};
pub use service::{AccountConfig, Forge, ForgeWork, NewToken, capabilities, connect, health};
