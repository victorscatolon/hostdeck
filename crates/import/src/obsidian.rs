//! Obsidian vaults: a folder of `.md`, `.canvas` and `.base` files with attachments.
use hostdeck_core::db::JobProgress;
use hostdeck_core::notes::{ObsidianImport, ObsidianPreview, ObsidianReport, ObsidianVault};
use hostdeck_core::{Error, Result};
use hostdeck_store::Store;
use std::path::Path;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Vaults registered in the Obsidian of this computer. Empty when there is none.
pub async fn vaults() -> Result<Vec<ObsidianVault>> {
    Ok(Vec::new())
}

/// Reads the folder without changing it. With a notebook, compares with what is in it.
pub async fn preview(
    _store: &Store,
    _path: &Path,
    _notebook_id: Option<&str>,
    _cancel: &CancellationToken,
) -> Result<ObsidianPreview> {
    Err(Error::internal("not implemented yet"))
}

pub async fn import(
    _store: &Store,
    _options: &ObsidianImport,
    _progress: mpsc::Sender<JobProgress>,
    _cancel: &CancellationToken,
) -> Result<ObsidianReport> {
    Err(Error::internal("not implemented yet"))
}

/// Writes the notebook to a new or empty folder, which Obsidian can open.
pub async fn export(
    _store: &Store,
    _notebook_id: &str,
    _path: &Path,
    _progress: mpsc::Sender<JobProgress>,
    _cancel: &CancellationToken,
) -> Result<ObsidianReport> {
    Err(Error::internal("not implemented yet"))
}
