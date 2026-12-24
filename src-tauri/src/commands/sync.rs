use super::App;
use hostdeck_core::sync::{OAuthService, SyncConflict, SyncDevice, SyncProviderConfig, SyncStatus};
use hostdeck_core::{Error, Result, Secret};
use std::path::Path;
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;
use tokio_util::sync::CancellationToken;

fn never() -> CancellationToken {
    CancellationToken::new()
}

#[tauri::command]
pub async fn sync_status(app: App<'_>) -> Result<SyncStatus> {
    app.sync.refresh_status().await?;
    let status = app.sync.status().borrow().clone();
    Ok(status)
}

#[tauri::command]
pub async fn sync_configure(app: App<'_>, config: SyncProviderConfig, migrate: bool) -> Result<()> {
    app.sync.configure(config, migrate, &never()).await
}

#[tauri::command]
pub async fn sync_join(app: App<'_>, config: SyncProviderConfig, password: Secret) -> Result<()> {
    app.sync.join(config, password, &never()).await
}

#[tauri::command]
pub async fn sync_oauth(handle: AppHandle, app: App<'_>, service: OAuthService) -> Result<()> {
    let open = move |url: &str| {
        handle
            .opener()
            .open_url(url, None::<&str>)
            .map_err(|e| Error::internal(format!("could not open the browser: {e}")))
    };
    app.providers.authorize(service, open, &never()).await
}

#[tauri::command]
pub fn sync_oauth_configured(app: App<'_>) -> Vec<OAuthService> {
    app.providers.oauth_configured()
}

#[tauri::command]
pub async fn sync_disable(app: App<'_>) -> Result<()> {
    app.sync.disable().await
}

#[tauri::command]
pub async fn sync_now(app: App<'_>) -> Result<()> {
    app.sync.sync_once(&never()).await.map(drop)
}

#[tauri::command]
pub async fn sync_set_include_secrets(app: App<'_>, enabled: bool) -> Result<()> {
    app.sync.set_include_secrets(enabled).await
}

#[tauri::command]
pub async fn sync_devices(app: App<'_>) -> Result<Vec<SyncDevice>> {
    app.sync.devices(&never()).await
}

#[tauri::command]
pub async fn sync_remove_device(app: App<'_>, id: String) -> Result<()> {
    app.sync.remove_device(&id, &never()).await
}

#[tauri::command]
pub async fn sync_rotate_key(app: App<'_>, password: Secret) -> Result<()> {
    app.sync.rotate_key(password, &never()).await
}

#[tauri::command]
pub async fn sync_conflicts(app: App<'_>) -> Result<Vec<SyncConflict>> {
    app.store.conflicts().await
}

#[tauri::command]
pub async fn sync_restore_conflict(app: App<'_>, id: String) -> Result<()> {
    app.store.restore_conflict(&id).await
}

#[tauri::command]
pub async fn sync_dismiss_conflict(app: App<'_>, id: String) -> Result<()> {
    app.store.dismiss_conflict(&id).await
}

#[tauri::command]
pub async fn backup_export(app: App<'_>, path: String, password: Secret) -> Result<()> {
    hostdeck_sync::export_backup(&app.store, Path::new(&path), password).await
}

#[tauri::command]
pub async fn backup_import(app: App<'_>, path: String, password: Secret) -> Result<()> {
    hostdeck_sync::import_backup(&app.store, Path::new(&path), password)
        .await
        .map(drop)
}
