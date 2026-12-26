//! Boards of other tools: reads, creates and moves cards. One contract, one connector per tool.
pub mod adf;
pub mod agent;
pub mod branch;
pub mod connectors;
pub mod news;
pub mod provider;
pub mod workflow;

/// Type of a file by its name. The tools show the images and keep the rest as it is.
pub fn mime(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        _ => "application/octet-stream",
    }
}

pub use provider::{
    AccountConfig, Activity, BoardProvider, Found, MAX_FILE, NewFile, capabilities, connect,
};
