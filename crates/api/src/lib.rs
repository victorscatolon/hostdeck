//! Service of the API client: collections, variables, sending, history, runner and files. Joins the
//! store, the HTTP engine, the scripts and the formats.
mod build;
mod data;
mod disk;
mod folder;
mod index;
mod report;
mod responses;
mod secrets;
mod service;
mod vars;

pub use service::{Api, ApiHosts, ApiOptions, ApiPreview, Events};

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
