use super::App;
use hostdeck_core::Result;
use hostdeck_core::import::{ImportPreview, ImportSource, ImportSummary};

#[tauri::command]
pub async fn import_preview(
    app: App<'_>,
    source: ImportSource,
    path: Option<String>,
) -> Result<ImportPreview> {
    hostdeck_import::preview(&app.store, source, path.map(Into::into)).await
}

#[tauri::command]
pub async fn import_run(
    app: App<'_>,
    source: ImportSource,
    path: Option<String>,
    ids: Vec<String>,
) -> Result<ImportSummary> {
    hostdeck_import::run(&app.store, source, path.map(Into::into), &ids).await
}
