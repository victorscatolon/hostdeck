use super::App;
use crate::resolve;
use crate::state::{AppState, lock};
use hostdeck_core::desktop::DesktopInput;
use hostdeck_core::model::RemoteDesktop;
use hostdeck_core::{Error, ErrorCode, Result, new_id};
use hostdeck_desktop::{DesktopOutput, DesktopReceiver};
use std::sync::Arc;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager};

#[tauri::command]
pub async fn desktop_open(
    handle: AppHandle,
    app: App<'_>,
    op_id: String,
    connection_id: String,
    width: u16,
    height: u16,
    channel: Channel<InvokeResponseBody>,
) -> Result<String> {
    app.require_unlocked()?;
    let op = app.begin(&op_id);
    let connection: RemoteDesktop = app.store.get(&connection_id).await?;
    let (stream, target) =
        resolve::desktop_target(&app, &connection, (width, height), &op.cancel).await?;
    let delegate = app.connector.delegate.clone();
    let (session, output) = hostdeck_desktop::open(stream, target, delegate, &op.cancel).await?;
    let id = new_id();
    lock(&app.desktops).insert(id.clone(), Arc::new(session));
    tauri::async_runtime::spawn(pump(handle, id.clone(), output, channel));
    Ok(id)
}

async fn pump(
    app: AppHandle,
    id: String,
    mut output: DesktopReceiver,
    channel: Channel<InvokeResponseBody>,
) {
    while let Some(item) = output.recv().await {
        let body = match item {
            DesktopOutput::Bytes(bytes) => InvokeResponseBody::Raw(bytes),
            DesktopOutput::Event(event) => match serde_json::to_string(&event) {
                Ok(text) => InvokeResponseBody::Json(text),
                Err(_) => continue,
            },
        };
        if channel.send(body).is_err() {
            break;
        }
    }
    lock(&app.state::<AppState>().desktops).remove(&id);
}

#[tauri::command]
pub async fn desktop_input(app: App<'_>, id: String, events: Vec<DesktopInput>) -> Result<()> {
    app.desktop(&id)?.input(events).await
}

#[tauri::command]
pub async fn desktop_resize(app: App<'_>, id: String, width: u16, height: u16) -> Result<()> {
    app.desktop(&id)?.resize(width, height).await
}

#[tauri::command]
pub fn desktop_ack(app: App<'_>, id: String) -> Result<()> {
    app.desktop(&id)?.ack();
    Ok(())
}

#[tauri::command]
pub async fn desktop_clipboard(app: App<'_>, id: String, text: String) -> Result<()> {
    app.desktop(&id)?.set_clipboard(text).await
}

#[tauri::command]
pub fn desktop_close(app: App<'_>, id: String) {
    lock(&app.desktops).remove(&id);
}

#[tauri::command]
pub async fn desktop_read_rdp(path: String) -> Result<RemoteDesktop> {
    let _ = path;
    Err(Error::new(ErrorCode::Unsupported, "not implemented"))
}
