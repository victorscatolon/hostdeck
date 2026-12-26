//! Local and remote files: browsing, editing, transfer queue and folder synchronization.
mod compare;
mod copy;
mod endpoint;
#[cfg(feature = "external-edit")]
mod external;
mod files;
mod ftp;
mod inbox;
mod names;
#[cfg(not(feature = "external-edit"))]
mod no_external;
mod plan;
mod queue;
mod sftp;
mod text;

pub use compare::{FolderApplied, apply as folder_apply, compare as folder_compare};
#[cfg(feature = "external-edit")]
pub use external::{ExternalEditEvent, ExternalEditStatus, ExternalEditor};
pub use files::Files;
pub use ftp::{FtpTarget, FtpTls};
pub use inbox::MAX_INBOX_BYTES;
pub use names::local_name;
#[cfg(not(feature = "external-edit"))]
pub use no_external::{ExternalEditEvent, ExternalEditor};
pub use queue::{TransferManager, TransferOptions, TransferUpdates};
pub use sftp::RemoteProvider;
pub use text::MAX_TEXT_BYTES;

/// Tauri commands run on several threads: the async API must be `Send`. Compile-only.
#[cfg(test)]
#[allow(dead_code)]
fn api_is_send(
    files: &'static Files,
    manager: &'static TransferManager,
    r: &'static portopus_core::files::FileRef,
    cancel: &'static tokio_util::sync::CancellationToken,
) {
    fn send<T: Send + 'static>(_: T) {}
    send(files.list(r));
    send(files.stat(r));
    send(files.create_dir(r));
    send(files.create_file(r));
    send(files.rename(r, ""));
    send(files.delete(&[], cancel));
    send(files.chmod(r, 0, true, cancel));
    send(files.search(r, "", cancel, |_| {}));
    send(files.read_text(r));
    send(files.write_text(r, String::new(), None));
    let direction = portopus_core::files::SyncDirection::Both;
    send(folder_compare(files, r, r, direction, cancel));
    send(folder_apply(manager, files, r, r, &[], cancel));
    send(files.send_to_inbox("", &[], cancel));
    send(manager.shutdown());
    send(async { manager.subscribe().next().await });
}

#[cfg(all(test, feature = "external-edit"))]
#[allow(dead_code)]
fn external_api_is_send(
    editor: &'static ExternalEditor,
    r: &'static portopus_core::files::FileRef,
    cancel: &'static tokio_util::sync::CancellationToken,
) {
    fn send<T: Send + 'static>(_: T) {}
    send(editor.open(r, cancel));
    send(editor.upload(r, true));
    send(editor.close(r));
    send(editor.shutdown());
}
