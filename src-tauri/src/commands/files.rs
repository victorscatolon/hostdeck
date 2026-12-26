use super::App;
#[cfg(desktop)]
use super::blocking;
#[cfg(desktop)]
use crate::external::open_in_editor;
use crate::state::lock;
use portopus_core::Result;
use portopus_core::files::*;
#[cfg(desktop)]
use std::path::PathBuf;
use tauri::ipc::Channel;
use tokio_util::sync::CancellationToken;

#[tauri::command]
pub async fn file_list(app: App<'_>, dir: FileRef) -> Result<DirListing> {
    app.files.list(&dir).await
}

#[tauri::command]
pub async fn file_create_dir(app: App<'_>, target: FileRef) -> Result<()> {
    app.files.create_dir(&target).await
}

#[tauri::command]
pub async fn file_create(app: App<'_>, target: FileRef) -> Result<()> {
    app.files.create_file(&target).await
}

#[tauri::command]
pub async fn file_rename(app: App<'_>, from: FileRef, to_path: String) -> Result<()> {
    app.files.rename(&from, &to_path).await
}

#[tauri::command]
pub async fn file_delete(app: App<'_>, targets: Vec<FileRef>) -> Result<()> {
    app.files.delete(&targets, &CancellationToken::new()).await
}

#[tauri::command]
pub async fn file_chmod(app: App<'_>, target: FileRef, mode: u32, recursive: bool) -> Result<()> {
    app.files
        .chmod(&target, mode, recursive, &CancellationToken::new())
        .await
}

#[tauri::command]
pub async fn file_search(
    app: App<'_>,
    dir: FileRef,
    text: String,
    op_id: String,
    channel: Channel<Vec<FileEntry>>,
) -> Result<()> {
    let op = app.begin(&op_id);
    let found = |entries| {
        let _ = channel.send(entries);
    };
    app.files.search(&dir, &text, &op.cancel, found).await
}

#[tauri::command]
pub async fn file_read_text(app: App<'_>, target: FileRef) -> Result<TextFile> {
    app.files.read_text(&target).await
}

#[tauri::command]
pub async fn file_write_text(
    app: App<'_>,
    target: FileRef,
    content: String,
    expected: Option<FileVersion>,
) -> Result<FileVersion> {
    app.files
        .write_text(&target, content, expected.as_ref())
        .await
}

#[cfg(mobile)]
#[tauri::command]
pub async fn file_edit_external(app: App<'_>, target: FileRef) -> Result<()> {
    app.external
        .open(&target, &CancellationToken::new())
        .await
        .map(drop)
}

#[cfg(desktop)]
#[tauri::command]
pub async fn file_edit_external(app: App<'_>, target: FileRef) -> Result<()> {
    let editor = app.store.preferences().await?.external_editor;
    let path: PathBuf = match target.side {
        FileSide::Local => target.path.into(),
        FileSide::Remote { .. } => {
            app.external
                .open(&target, &CancellationToken::new())
                .await?
        }
    };
    blocking(move || open_in_editor(&path, editor.as_deref())).await
}

#[tauri::command]
pub async fn file_external_overwrite(app: App<'_>, target: FileRef) -> Result<()> {
    app.external.upload(&target, true).await
}

#[tauri::command]
pub async fn folder_compare(
    app: App<'_>,
    source: FileRef,
    target: FileRef,
    direction: SyncDirection,
    op_id: String,
) -> Result<Vec<FolderChange>> {
    let op = app.begin(&op_id);
    portopus_transfer::folder_compare(&app.files, &source, &target, direction, &op.cancel).await
}

#[tauri::command]
pub async fn folder_apply(
    app: App<'_>,
    source: FileRef,
    target: FileRef,
    changes: Vec<FolderChange>,
) -> Result<FolderOutcome> {
    let cancel = CancellationToken::new();
    let done = portopus_transfer::folder_apply(
        &app.transfers,
        &app.files,
        &source,
        &target,
        &changes,
        &cancel,
    )
    .await?;
    Ok(FolderOutcome {
        transfers: done.transfers,
        deleted: done.deleted,
        kept: done
            .kept
            .into_iter()
            .map(|(path, error)| KeptFile { path, error })
            .collect(),
    })
}

/// One subscription at a time: the new one ends the previous one (UI reload).
#[tauri::command]
pub async fn transfer_subscribe(app: App<'_>, channel: Channel<Vec<TransferInfo>>) -> Result<()> {
    let mut updates = app.transfers.subscribe();
    let stop = CancellationToken::new();
    *lock(&app.transfer_view) = Some(stop.clone().drop_guard());
    tauri::async_runtime::spawn(async move {
        loop {
            let items = tokio::select! {
                () = stop.cancelled() => return,
                items = updates.next() => items,
            };
            let Some(items) = items else { return };
            if channel.send(items).is_err() {
                return;
            }
        }
    });
    Ok(())
}

// The queue's functions start Tokio tasks: they must run in the runtime, which is why they are
// `async`.
#[tauri::command]
pub async fn transfer_enqueue(app: App<'_>, requests: Vec<TransferRequest>) -> Result<Vec<String>> {
    Ok(app.transfers.enqueue(requests))
}

#[tauri::command]
pub async fn transfer_pause(app: App<'_>, id: String) -> Result<()> {
    app.transfers.pause(&id)
}

#[tauri::command]
pub async fn transfer_resume(app: App<'_>, id: String) -> Result<()> {
    app.transfers.resume(&id)
}

#[tauri::command]
pub async fn transfer_retry(app: App<'_>, id: String) -> Result<()> {
    app.transfers.retry(&id)
}

#[tauri::command]
pub async fn transfer_cancel(app: App<'_>, id: String) -> Result<()> {
    app.transfers.cancel(&id)
}

#[tauri::command]
pub async fn transfer_resolve(
    app: App<'_>,
    id: String,
    policy: OverwritePolicy,
    apply_to_all: bool,
) -> Result<()> {
    app.transfers.resolve(&id, policy, apply_to_all)
}

#[tauri::command]
pub async fn transfer_clear_finished(app: App<'_>) -> Result<()> {
    app.transfers.clear_finished();
    Ok(())
}
