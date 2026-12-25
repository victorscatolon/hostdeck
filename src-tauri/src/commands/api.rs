use super::App;
use hostdeck_api::Events;
use hostdeck_core::api::*;
use hostdeck_core::{Error, Result};
use serde_json::json;
use std::path::Path;
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Emitter};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub async fn api_collections(app: App<'_>) -> Result<Vec<ApiCollection>> {
    app.api.collections().await
}

#[tauri::command]
pub async fn api_collection_save(app: App<'_>, value: ApiCollection) -> Result<ApiCollection> {
    app.api.collection_save(value).await
}

#[tauri::command]
pub async fn api_collection_delete(app: App<'_>, id: String) -> Result<()> {
    app.api.collection_delete(&id).await
}

#[tauri::command]
pub async fn api_collection_duplicate(app: App<'_>, id: String) -> Result<ApiCollection> {
    app.api.collection_duplicate(&id).await
}

#[tauri::command]
pub async fn api_tree(app: App<'_>, collection_id: String) -> Result<ApiTree> {
    app.api.tree(&collection_id).await
}

#[tauri::command]
pub async fn api_folder_save(app: App<'_>, value: ApiFolder) -> Result<ApiFolder> {
    app.api.folder_save(value).await
}

#[tauri::command]
pub async fn api_request_get(
    app: App<'_>,
    collection_id: String,
    id: String,
) -> Result<ApiRequestDoc> {
    app.api.request(&collection_id, &id).await
}

#[tauri::command]
pub async fn api_request_save(
    app: App<'_>,
    value: ApiRequest,
    revision: Option<String>,
) -> Result<ApiRequestDoc> {
    app.api.request_save(value, revision.as_deref()).await
}

#[tauri::command]
pub async fn api_draft_set(
    app: App<'_>,
    collection_id: String,
    id: String,
    draft: Option<ApiRequest>,
) -> Result<()> {
    app.api.draft_set(&collection_id, &id, draft).await
}

#[tauri::command]
pub async fn api_items_move(
    app: App<'_>,
    collection_id: String,
    items: Vec<ApiItemRef>,
    folder_id: Option<String>,
    before: Option<ApiItemRef>,
) -> Result<()> {
    app.api
        .items_move(
            &collection_id,
            &items,
            folder_id.as_deref(),
            before.as_ref(),
        )
        .await
}

#[tauri::command]
pub async fn api_items_delete(
    app: App<'_>,
    collection_id: String,
    items: Vec<ApiItemRef>,
) -> Result<()> {
    app.api.items_delete(&collection_id, &items).await
}

#[tauri::command]
pub async fn api_item_duplicate(
    app: App<'_>,
    collection_id: String,
    item: ApiItemRef,
) -> Result<ApiItemRef> {
    app.api.item_duplicate(&collection_id, &item).await
}

#[tauri::command]
pub async fn api_search(app: App<'_>, query: String, limit: u32) -> Result<Vec<ApiSearchHit>> {
    app.api.search(&query, limit).await
}

#[tauri::command]
pub async fn api_examples(
    app: App<'_>,
    collection_id: String,
    request_id: String,
) -> Result<Vec<ApiExample>> {
    app.api.examples(&collection_id, &request_id).await
}

#[tauri::command]
pub async fn api_example_save(app: App<'_>, value: ApiExample) -> Result<ApiExample> {
    app.api.example_save(value).await
}

#[tauri::command]
pub async fn api_example_delete(app: App<'_>, collection_id: String, id: String) -> Result<()> {
    app.api.example_delete(&collection_id, &id).await
}

#[tauri::command]
pub async fn api_environments(
    app: App<'_>,
    collection_id: Option<String>,
) -> Result<Vec<ApiEnvironment>> {
    app.api.environments(collection_id.as_deref()).await
}

#[tauri::command]
pub async fn api_environment_save(app: App<'_>, value: ApiEnvironment) -> Result<ApiEnvironment> {
    app.api.environment_save(value).await
}

#[tauri::command]
pub async fn api_environment_delete(app: App<'_>, id: String) -> Result<()> {
    app.api.environment_delete(&id).await
}

#[tauri::command]
pub async fn api_local_get(app: App<'_>, collection_id: String) -> Result<ApiLocal> {
    app.api.local(&collection_id).await
}

#[tauri::command]
pub async fn api_environment_select(
    app: App<'_>,
    collection_id: String,
    environment_id: Option<String>,
) -> Result<()> {
    app.api
        .environment_select(&collection_id, environment_id.as_deref())
        .await
}

#[tauri::command]
pub async fn api_local_value_set(
    app: App<'_>,
    collection_id: String,
    scope: String,
    key: String,
    value: Option<ApiValue>,
    secret: bool,
) -> Result<()> {
    app.api
        .local_value_set(&collection_id, &scope, &key, value, secret)
        .await
}

#[tauri::command]
pub async fn api_variables(
    app: App<'_>,
    collection_id: String,
    folder_id: Option<String>,
    environment_id: Option<String>,
) -> Result<Vec<ApiVisibleVariable>> {
    app.api
        .variables(
            &collection_id,
            folder_id.as_deref(),
            environment_id.as_deref(),
        )
        .await
}

#[tauri::command]
pub async fn api_scripts(app: App<'_>, collection_id: String) -> Result<Vec<ApiScriptText>> {
    app.api.scripts(&collection_id).await
}

#[tauri::command]
pub async fn api_scripts_allow(app: App<'_>, collection_id: String, allow: bool) -> Result<()> {
    app.api.scripts_allow(&collection_id, allow).await
}

#[tauri::command]
pub async fn api_files_allow(
    app: App<'_>,
    collection_id: String,
    paths: Vec<String>,
) -> Result<()> {
    app.api.files_allow(&collection_id, paths).await
}

#[tauri::command]
pub async fn api_send(
    app: App<'_>,
    call: ApiCall,
    op_id: String,
    channel: Channel<ApiSendEvent>,
) -> Result<ApiResult> {
    let op = app.begin(&op_id);
    // Without the window there is nobody to tell.
    let events = Events::new(move |event| drop(channel.send(event)));
    app.api.send(call, &events, &op.cancel).await
}

#[tauri::command]
pub async fn api_response_text(
    app: App<'_>,
    response_id: String,
    pretty: bool,
    filter: String,
    limit: u32,
) -> Result<ApiBodyText> {
    app.api
        .response_text(&response_id, pretty, &filter, limit)
        .await
}

#[tauri::command]
pub async fn api_response_bytes(app: App<'_>, response_id: String) -> Result<Response> {
    Ok(Response::new(app.api.response_bytes(&response_id).await?))
}

#[tauri::command]
pub async fn api_response_save(app: App<'_>, response_id: String, path: String) -> Result<()> {
    app.api.response_save(&response_id, Path::new(&path)).await
}

#[tauri::command]
pub fn api_response_close(app: App<'_>, response_id: String) {
    app.api.response_close(&response_id);
}

#[tauri::command]
pub async fn api_preview_open(handle: AppHandle, app: App<'_>, response_id: String) -> Result<()> {
    let preview = app.api.response_preview(&response_id).await?;
    crate::api_preview::open(&handle, preview)
}

#[tauri::command]
pub async fn api_certificate_trust(
    app: App<'_>,
    collection_id: String,
    address: String,
    fingerprint: Option<String>,
) -> Result<()> {
    app.api
        .certificate_trust(&collection_id, &address, fingerprint.as_deref())
        .await
}

#[tauri::command]
pub async fn api_oauth2_token(
    handle: AppHandle,
    app: App<'_>,
    call: ApiCall,
    op_id: String,
) -> Result<ApiAuth> {
    let op = app.begin(&op_id);
    let open = |url: &str| {
        // The address comes from the collection, which may be from someone else.
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return Err(Error::invalid("the address of the login is not of a site"));
        }
        handle
            .opener()
            .open_url(url, None::<&str>)
            .map_err(|e| Error::internal(format!("could not open the browser: {e}")))
    };
    // The user types this code in the page that opens.
    let on_code = |code: &hostdeck_http::oauth2::DeviceCode| {
        let payload = json!({
            "opId": op_id,
            "userCode": code.user_code,
            "verificationUrl": code.verification_url,
            "expiresAt": code.expires_at,
        });
        if let Err(e) = handle.emit_to("main", "api:device-code", payload) {
            tracing::warn!("the login code was not delivered: {e}");
        }
    };
    app.api
        .oauth2_token(call, &open, &on_code, &op.cancel)
        .await
}

/// Cancelling the operation only gives up opening; after that, `api_stream_close`.
#[tauri::command]
pub async fn api_stream_open(
    app: App<'_>,
    call: ApiCall,
    op_id: String,
    channel: Channel<ApiStreamEvent>,
) -> Result<String> {
    let op = app.begin(&op_id);
    let events = move |event| drop(channel.send(event));
    app.api.stream_open(call, events, &op.cancel).await
}

#[tauri::command]
pub async fn api_stream_send(
    app: App<'_>,
    stream_id: String,
    data: String,
    binary: bool,
) -> Result<()> {
    app.api.stream_send(&stream_id, &data, binary).await
}

#[tauri::command]
pub async fn api_stream_close(app: App<'_>, stream_id: String, finish: bool) -> Result<()> {
    app.api.stream_close(&stream_id, finish).await
}

#[tauri::command]
pub async fn api_grpc_services(
    app: App<'_>,
    call: ApiCall,
    op_id: String,
) -> Result<Vec<ApiGrpcService>> {
    let op = app.begin(&op_id);
    app.api.grpc_services(call, &op.cancel).await
}

#[tauri::command]
pub async fn api_history(
    app: App<'_>,
    collection_id: Option<String>,
    search: String,
    limit: u32,
) -> Result<Vec<ApiHistoryItem>> {
    app.api
        .history(collection_id.as_deref(), &search, limit)
        .await
}

#[tauri::command]
pub async fn api_history_get(app: App<'_>, id: String) -> Result<ApiHistoryEntry> {
    app.api.history_get(&id).await
}

#[tauri::command]
pub async fn api_history_clear(app: App<'_>, collection_id: Option<String>) -> Result<()> {
    app.api.history_clear(collection_id.as_deref()).await
}

#[tauri::command]
pub async fn api_cookies(app: App<'_>, collection_id: String) -> Result<Vec<ApiCookie>> {
    app.api.cookies(&collection_id).await
}

#[tauri::command]
pub async fn api_cookie_set(app: App<'_>, collection_id: String, cookie: ApiCookie) -> Result<()> {
    app.api.cookie_set(&collection_id, cookie).await
}

#[tauri::command]
pub async fn api_cookie_delete(
    app: App<'_>,
    collection_id: String,
    cookie: Option<ApiCookie>,
) -> Result<()> {
    app.api.cookie_delete(&collection_id, cookie.as_ref()).await
}

#[tauri::command]
pub fn api_code_targets(app: App<'_>) -> Vec<ApiCodeTarget> {
    app.api.code_targets()
}

#[tauri::command]
pub async fn api_code(
    app: App<'_>,
    call: ApiCall,
    target: String,
    secrets: bool,
) -> Result<String> {
    app.api.code(&call, &target, secrets).await
}

#[tauri::command]
pub async fn api_parse_curl(app: App<'_>, text: String) -> Result<Option<ApiRequest>> {
    app.api.parse_curl(&text).await
}

#[tauri::command]
pub async fn api_import_preview(
    app: App<'_>,
    source: ApiImportSource,
    options: ApiImportOptions,
) -> Result<ApiImportPreview> {
    app.api.import_preview(&source, &options).await
}

#[tauri::command]
pub async fn api_import(
    app: App<'_>,
    source: ApiImportSource,
    options: ApiImportOptions,
    ids: Vec<String>,
) -> Result<ApiImportSummary> {
    app.api.import(&source, &options, &ids).await
}

#[tauri::command]
pub async fn api_export(
    app: App<'_>,
    collection_id: String,
    path: String,
    options: ApiExportOptions,
) -> Result<ApiExportSummary> {
    app.api
        .export(&collection_id, Path::new(&path), &options)
        .await
}

#[tauri::command]
pub async fn api_environment_export(
    app: App<'_>,
    id: String,
    path: String,
    secrets: bool,
) -> Result<ApiExportSummary> {
    app.api
        .environment_export(&id, Path::new(&path), secrets)
        .await
}

#[tauri::command]
pub async fn api_spec_compare(
    app: App<'_>,
    collection_id: String,
    source: Option<ApiImportSource>,
) -> Result<Vec<ApiSpecChange>> {
    app.api.spec_compare(&collection_id, source.as_ref()).await
}

#[tauri::command]
pub async fn api_spec_apply(
    app: App<'_>,
    collection_id: String,
    source: Option<ApiImportSource>,
    choices: Vec<ApiSpecChoice>,
) -> Result<ApiImportSummary> {
    app.api
        .spec_apply(&collection_id, source.as_ref(), choices)
        .await
}

#[tauri::command]
pub async fn api_link_create(
    app: App<'_>,
    collection_id: String,
    path: String,
) -> Result<ApiCollection> {
    app.api.link_create(&collection_id, Path::new(&path)).await
}

#[tauri::command]
pub async fn api_link_open(app: App<'_>, path: String) -> Result<ApiCollection> {
    app.api.link_open(Path::new(&path)).await
}

#[tauri::command]
pub async fn api_link_detach(app: App<'_>, collection_id: String) -> Result<ApiCollection> {
    app.api.link_detach(&collection_id).await
}

#[tauri::command]
pub async fn api_link_locate(
    app: App<'_>,
    collection_id: String,
    path: String,
) -> Result<ApiCollection> {
    app.api.link_locate(&collection_id, Path::new(&path)).await
}

#[tauri::command]
pub async fn api_run(
    app: App<'_>,
    options: ApiRunOptions,
    op_id: String,
    channel: Channel<ApiRunEvent>,
) -> Result<ApiRunSummary> {
    let op = app.begin(&op_id);
    let event = move |event| drop(channel.send(event));
    app.api.run(options, &event, &op.cancel).await
}

#[tauri::command]
pub async fn api_run_report(
    app: App<'_>,
    run_id: String,
    path: String,
    format: ApiReportFormat,
) -> Result<()> {
    app.api.run_report(&run_id, Path::new(&path), format).await
}
