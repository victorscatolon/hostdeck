//! Without the `external-edit` feature the functions exist, but report it as unavailable.
use crate::files::Files;
use portopus_core::files::FileRef;
use portopus_core::{Error, ErrorCode, Result};
use serde::Serialize;
use std::path::PathBuf;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Never sent.
#[derive(Debug, Clone, Serialize)]
pub enum ExternalEditEvent {}

#[derive(Clone)]
pub struct ExternalEditor;

fn unsupported() -> Error {
    Error::new(
        ErrorCode::Unsupported,
        "editing in another program is not available in this build",
    )
}

#[allow(clippy::unused_async)]
impl ExternalEditor {
    pub fn new(
        _: Files,
        _: Option<PathBuf>,
    ) -> Result<(Self, mpsc::UnboundedReceiver<ExternalEditEvent>)> {
        Ok((Self, mpsc::unbounded_channel().1))
    }

    pub async fn open(&self, _: &FileRef, _: &CancellationToken) -> Result<PathBuf> {
        Err(unsupported())
    }

    pub async fn upload(&self, _: &FileRef, _: bool) -> Result<()> {
        Err(unsupported())
    }

    pub async fn shutdown(&self) -> Vec<PathBuf> {
        Vec::new()
    }
}
