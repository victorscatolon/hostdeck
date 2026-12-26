use super::App;
use super::entities::copy_secret;
use crate::state::now_ms;
use portopus_core::model::{Credential, PasswordOptions, SnippetCall, TotpCode};
use portopus_core::template::{self, Filled, Shell};
use portopus_core::{Error, Result, Secret};
use portopus_vault::{Totp, generate_password};
use std::collections::BTreeMap;

async fn code(app: &App<'_>, secret_id: &str) -> Result<TotpCode> {
    Totp::parse(&app.store.secret_get(secret_id).await?)?.at(now_ms() / 1000)
}

#[tauri::command]
pub async fn credential_totp(app: App<'_>, secret_id: String) -> Result<TotpCode> {
    code(&app, &secret_id).await
}

#[tauri::command]
pub async fn credential_totp_copy(app: App<'_>, secret_id: String) -> Result<()> {
    let now = code(&app, &secret_id).await?;
    copy_secret(&app, Secret::new(now.code)).await
}

#[tauri::command]
pub fn credential_totp_check(value: Secret) -> Result<()> {
    Totp::parse(&value).map(|_| ())
}

#[tauri::command]
pub fn password_generate(options: PasswordOptions) -> Result<String> {
    Ok(generate_password(&options)?.expose().to_owned())
}

/// Reads the credentials the snippet refers to and puts everything in place.
pub async fn fill(app: &App<'_>, call: &SnippetCall, shell: Shell) -> Result<Filled> {
    let mut secrets = BTreeMap::new();
    for (name, source) in &call.credentials {
        let missing = || Error::not_found("credential").with_detail(name.clone());
        let credential: Credential = app
            .store
            .get(&source.credential_id)
            .await
            .map_err(|_| missing())?;
        let id = credential
            .value_id(source.field_id.as_deref())
            .ok_or_else(missing)?;
        let value = app.store.secret_get(id).await.map_err(|_| missing())?;
        secrets.insert(name.clone(), value);
    }
    Ok(template::fill(&call.body, &call.values, &secrets, shell))
}
