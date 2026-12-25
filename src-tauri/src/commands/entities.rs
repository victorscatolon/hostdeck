use super::{App, blocking};
use hostdeck_core::model::{EntityKind, Host, Keymap, Preferences};
use hostdeck_core::{Error, Result, Secret};
use serde_json::Value;
use std::time::Duration;

/// Secrets, server keys and the sync configuration have their own commands; through here they would
/// leak to the UI.
fn editable(kind: &str) -> Result<EntityKind> {
    use EntityKind as K;
    match EntityKind::parse(kind) {
        Some(k)
            if !k.is_note()
                && !k.is_api()
                && !matches!(k, K::Secret | K::KnownHost | K::SyncConfig | K::Setting) =>
        {
            Ok(k)
        }
        _ => Err(Error::invalid(format!("kind not allowed: {kind}"))),
    }
}

/// Key of the open tabs in the local state of the database.
const SESSION: &str = "session";

#[tauri::command]
pub async fn entity_list(app: App<'_>, kind: String) -> Result<Vec<Value>> {
    app.store.list_json(editable(&kind)?).await
}

#[tauri::command]
pub async fn entity_save(app: App<'_>, kind: String, value: Value) -> Result<Value> {
    let kind = editable(&kind)?;
    let before = match (kind, value.get("id").and_then(Value::as_str)) {
        (EntityKind::Host, Some(id)) if !id.is_empty() => app.store.get::<Host>(id).await.ok(),
        _ => None,
    };
    let saved = app.store.save_json(kind, value).await?;
    if let Some(before) = before {
        let after: Host = serde_json::from_value(saved.clone())?;
        // The open connection belongs to the old address; reusing it would show the wrong server.
        if destination(&before) != destination(&after) {
            disconnect(&app, &after.id).await;
        }
    }
    Ok(saved)
}

fn destination(h: &Host) -> impl PartialEq {
    (
        h.protocol,
        h.address.clone(),
        h.port,
        h.username.clone(),
        h.identity_id.clone(),
        h.jump_host_ids.clone(),
    )
}

pub async fn disconnect(app: &App<'_>, host_id: &str) {
    app.files.close_host(host_id);
    app.connector.ssh.disconnect(host_id).await;
}

#[tauri::command]
pub async fn entity_delete(app: App<'_>, kind: String, id: String) -> Result<()> {
    let kind = editable(&kind)?;
    app.store.delete_json(kind, &id).await?;
    if kind == EntityKind::Host {
        disconnect(&app, &id).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn secret_set(app: App<'_>, id: Option<String>, value: Secret) -> Result<String> {
    app.store.secret_set(id.as_deref(), &value).await
}

#[tauri::command]
pub async fn secret_reveal(app: App<'_>, id: String) -> Result<String> {
    Ok(app.store.secret_get(&id).await?.expose().to_owned())
}

#[tauri::command]
pub async fn secret_copy(app: App<'_>, id: String) -> Result<()> {
    copy_secret(&app, app.store.secret_get(&id).await?).await
}

pub async fn copy_secret(app: &App<'_>, value: Secret) -> Result<()> {
    let seconds = app.store.preferences().await?.clear_clipboard_seconds;
    let clipboard = app.clipboard.clone();
    let after = (seconds > 0).then(|| Duration::from_secs(seconds.into()));
    blocking(move || clipboard.copy(value, after)).await
}

#[tauri::command]
pub async fn secret_delete(app: App<'_>, id: String) -> Result<()> {
    app.store.secret_delete(&id).await
}

#[tauri::command]
pub async fn preferences_get(app: App<'_>) -> Result<Preferences> {
    app.store.preferences().await
}

#[tauri::command]
pub async fn preferences_set(app: App<'_>, value: Preferences) -> Result<()> {
    app.store.set_preferences(&value).await
}

#[tauri::command]
pub async fn keymap_get(app: App<'_>) -> Result<Keymap> {
    app.store.keymap().await
}

#[tauri::command]
pub async fn keymap_set(app: App<'_>, value: Keymap) -> Result<()> {
    app.store.set_keymap(&value).await
}

/// Tabs open when the app last ran, in the format of the UI. Stays on this device.
#[tauri::command]
pub async fn session_get(app: App<'_>) -> Result<Option<serde_json::Value>> {
    app.store.state_get(SESSION).await
}

#[tauri::command]
pub async fn session_set(app: App<'_>, value: serde_json::Value) -> Result<()> {
    app.store.state_set(SESSION, &value).await
}
