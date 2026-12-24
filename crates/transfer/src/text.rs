//! Leitura e gravação de texto para o editor do app.
use crate::copy::{CopyJob, Counters, Partials, Progress, budget, read_all, sha256};
use crate::endpoint::{Endpoint, Reader};
use hostdeck_core::files::{FileVersion, TextFile};
use hostdeck_core::{Error, ErrorCode, Result};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use tokio_util::sync::CancellationToken;

/// Maior arquivo que o editor de texto abre ou grava.
pub const MAX_TEXT_BYTES: u64 = 10 * 1024 * 1024;

pub(crate) async fn read(endpoint: &Endpoint, path: &str) -> Result<TextFile> {
    let (meta, data) = read_all(endpoint, path, MAX_TEXT_BYTES).await?;
    let version = FileVersion {
        size: data.len() as u64,
        modified: meta.modified,
        sha256: sha256(&data),
    };
    let refuse = |why: &str, detail: &str| {
        Error::new(ErrorCode::Unsupported, format!("{why}: {path}")).with_detail(detail)
    };
    if data.contains(&0) {
        return Err(refuse("binary file", "binaryFile"));
    }
    let content = String::from_utf8(data)
        .map_err(|_| refuse("file is not UTF-8 text", "unsupportedEncoding"))?;
    Ok(TextFile { content, version })
}

pub(crate) async fn write(
    endpoint: &Endpoint,
    path: &str,
    content: String,
    expected: Option<&FileVersion>,
) -> Result<FileVersion> {
    let data = content.into_bytes();
    if data.len() as u64 > MAX_TEXT_BYTES {
        return Err(Error::new(
            ErrorCode::Unsupported,
            format!("text too large ({} bytes): {path}", data.len()),
        )
        .with_detail("fileTooLarge"));
    }
    let hash = sha256(&data);
    let size = data.len() as u64;
    let (partials, counters, file) = (
        Partials::default(),
        Counters::default(),
        AtomicU64::default(),
    );
    let job = CopyJob {
        reader: Reader::Memory(Arc::new(data)),
        // Cada gravação usa um temporário próprio.
        source_key: &hostdeck_core::new_id(),
        target: endpoint,
        path,
        replace: true,
        resume: false,
        keep_time: false,
        mode: None,
        hash: false,
        expected,
        durable: true,
        budget: &budget(),
        partials: &partials,
        progress: Progress {
            file: &file,
            task: &counters,
        },
        cancel: &CancellationToken::new(),
    };
    let result = job.run().await;
    if let Err(e) = result {
        discard(endpoint, &partials).await;
        return Err(e);
    }
    let now = endpoint.stat(path).await?;
    Ok(FileVersion {
        size,
        modified: now.modified,
        sha256: hash,
    })
}

/// Apaga os parciais de uma cópia que não será retomada.
pub(crate) async fn discard(endpoint: &Endpoint, partials: &Partials) {
    let left: Vec<_> = crate::sftp::lock(partials).drain().collect();
    for (_, partial) in left {
        if !partial.keep
            && let Err(e) = endpoint.remove_file(&partial.path).await
            && e.code != ErrorCode::NotFound
        {
            tracing::warn!(code = ?e.code, "could not remove a partial file");
        }
    }
}
