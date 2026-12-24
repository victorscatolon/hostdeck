use super::App;
use hostdeck_core::model::VaultStatus;
use hostdeck_core::{Result, Secret};

#[tauri::command]
pub async fn vault_status(app: App<'_>) -> Result<VaultStatus> {
    app.store.vault_status().await
}

/// O kit é o único segredo devolvido sem pedido de revelação: ele não fica guardado.
#[tauri::command]
pub async fn vault_create(app: App<'_>, password: Secret) -> Result<String> {
    Ok(app.store.create_vault(password).await?.expose().to_owned())
}

#[tauri::command]
pub async fn vault_unlock(app: App<'_>, password: Secret) -> Result<()> {
    app.store.unlock(password).await
}

#[tauri::command]
pub async fn vault_unlock_keychain(app: App<'_>) -> Result<()> {
    app.store.unlock_with_keychain().await
}

#[tauri::command]
pub async fn vault_recover(app: App<'_>, kit: Secret, new_password: Secret) -> Result<String> {
    Ok(app
        .store
        .recover(kit, new_password)
        .await?
        .expose()
        .to_owned())
}

#[tauri::command]
pub fn vault_lock(app: App<'_>) {
    app.store.lock();
}

#[tauri::command]
pub async fn vault_change_password(app: App<'_>, current: Secret, next: Secret) -> Result<()> {
    app.store.change_password(current, next).await
}

#[tauri::command]
pub async fn vault_set_keychain(app: App<'_>, enabled: bool) -> Result<()> {
    app.store.set_keychain(enabled).await
}

#[tauri::command]
pub fn vault_touch(app: App<'_>) {
    app.touch();
}
