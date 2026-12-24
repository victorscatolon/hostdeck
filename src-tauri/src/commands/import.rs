use super::App;
use hostdeck_core::import::{ImportPreview, ImportSource, ImportSummary};
use hostdeck_core::{Result, Secret};

#[tauri::command]
pub async fn import_preview(
    app: App<'_>,
    source: ImportSource,
    path: Option<String>,
    password: Option<Secret>,
    group_id: Option<String>,
) -> Result<ImportPreview> {
    let path = path.map(Into::into);
    hostdeck_import::preview(&app.store, source, path, password, group_id.as_deref()).await
}

#[tauri::command]
pub async fn import_run(
    app: App<'_>,
    source: ImportSource,
    path: Option<String>,
    ids: Vec<String>,
    password: Option<Secret>,
    group_id: Option<String>,
) -> Result<ImportSummary> {
    let path = path.map(Into::into);
    hostdeck_import::run(
        &app.store,
        source,
        path,
        password,
        &ids,
        group_id.as_deref(),
    )
    .await
}
