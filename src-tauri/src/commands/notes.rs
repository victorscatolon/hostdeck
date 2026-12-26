use super::{App, progress};
use portopus_core::db::JobProgress;
use portopus_core::notes::*;
use portopus_core::{Error, Result};
use portopus_import::obsidian;
use std::path::Path;
use tauri::ipc::{Channel, InvokeBody, Request, Response};

#[tauri::command]
pub async fn notebook_list(app: App<'_>) -> Result<Vec<Notebook>> {
    app.notes.notebooks().await
}

#[tauri::command]
pub async fn notebook_save(app: App<'_>, value: Notebook) -> Result<Notebook> {
    app.notes.notebook_save(value).await
}

#[tauri::command]
pub async fn notebook_delete(app: App<'_>, id: String) -> Result<()> {
    app.notes.notebook_delete(&id).await
}

#[tauri::command]
pub async fn notes_tree(app: App<'_>, notebook_id: String) -> Result<NotesTree> {
    app.notes.tree(&notebook_id).await
}

#[tauri::command]
pub async fn note_get(app: App<'_>, id: String) -> Result<NoteDoc> {
    app.notes.get(&id).await
}

#[tauri::command]
pub async fn note_create(
    app: App<'_>,
    notebook_id: String,
    folder_id: Option<String>,
    name: String,
    format: NoteFormat,
    body: String,
) -> Result<NoteDoc> {
    app.notes
        .create(&notebook_id, folder_id.as_deref(), &name, format, &body)
        .await
}

#[tauri::command]
pub async fn note_save(
    app: App<'_>,
    id: String,
    body: String,
    revision: String,
) -> Result<NoteSaved> {
    app.notes.save(&id, &body, &revision).await
}

#[tauri::command]
pub async fn note_folder_ensure(
    app: App<'_>,
    notebook_id: String,
    path: String,
) -> Result<Option<NoteFolder>> {
    app.notes.folder_ensure(&notebook_id, &path).await
}

#[tauri::command]
pub async fn notes_rename(
    app: App<'_>,
    item: NoteItemRef,
    name: String,
    update_links: bool,
) -> Result<u32> {
    app.notes.rename(&item, &name, update_links).await
}

#[tauri::command]
pub async fn notes_move(
    app: App<'_>,
    items: Vec<NoteItemRef>,
    folder_id: Option<String>,
) -> Result<u32> {
    app.notes.move_items(&items, folder_id.as_deref()).await
}

#[tauri::command]
pub async fn notes_trash(app: App<'_>, items: Vec<NoteItemRef>) -> Result<()> {
    app.notes.trash(&items).await
}

#[tauri::command]
pub async fn notes_restore(
    app: App<'_>,
    items: Vec<NoteItemRef>,
    folder_id: Option<String>,
) -> Result<()> {
    app.notes.restore(&items, folder_id.as_deref()).await
}

#[tauri::command]
pub async fn notes_purge(app: App<'_>, items: Vec<NoteItemRef>) -> Result<()> {
    app.notes.purge(&items).await
}

#[tauri::command]
pub async fn note_links(app: App<'_>, id: String) -> Result<NoteLinks> {
    app.notes.links(&id).await
}

#[tauri::command]
pub async fn note_unlinked(app: App<'_>, id: String) -> Result<Vec<NoteMatches>> {
    app.notes.unlinked(&id).await
}

#[tauri::command]
pub async fn note_anchors(app: App<'_>, id: String) -> Result<NoteAnchors> {
    app.notes.anchors(&id).await
}

#[tauri::command]
pub async fn notes_resolve(
    app: App<'_>,
    notebook_id: String,
    from: Option<String>,
    targets: Vec<String>,
) -> Result<Vec<Option<NoteTarget>>> {
    app.notes
        .resolve(&notebook_id, from.as_deref(), &targets)
        .await
}

#[tauri::command]
pub async fn notes_link_text(
    app: App<'_>,
    from: Option<String>,
    item: NoteItemRef,
) -> Result<String> {
    app.notes.link_text(from.as_deref(), &item).await
}

#[tauri::command]
pub async fn notes_tags(app: App<'_>, notebook_id: String) -> Result<Vec<NoteTag>> {
    app.notes.tags(&notebook_id).await
}

#[tauri::command]
pub async fn notes_properties(app: App<'_>, notebook_id: String) -> Result<Vec<NoteProperty>> {
    app.notes.properties(&notebook_id).await
}

#[tauri::command]
pub async fn notes_property_values(
    app: App<'_>,
    notebook_id: String,
    name: String,
) -> Result<Vec<String>> {
    app.notes.property_values(&notebook_id, &name).await
}

#[tauri::command]
pub async fn notes_search(
    app: App<'_>,
    notebook_id: Option<String>,
    query: String,
    limit: u32,
) -> Result<Vec<NoteMatches>> {
    app.notes
        .search(notebook_id.as_deref(), &query, limit)
        .await
}

#[tauri::command]
pub async fn notes_graph(
    app: App<'_>,
    notebook_id: String,
    options: NoteGraphOptions,
) -> Result<NoteGraph> {
    app.notes.graph(&notebook_id, &options).await
}

#[tauri::command]
pub async fn notes_for_entity(app: App<'_>, kind: String, id: String) -> Result<Vec<NoteMeta>> {
    app.notes.for_entity(&kind, &id).await
}

#[tauri::command]
pub async fn notes_base_query(
    app: App<'_>,
    notebook_id: String,
    source: String,
    view: Option<String>,
    context: Option<String>,
    offset_minutes: i32,
) -> Result<BaseResult> {
    app.notes
        .base_query(
            &notebook_id,
            &source,
            view.as_deref(),
            context.as_deref(),
            offset_minutes,
        )
        .await
}

/// The content comes as the raw body; the arguments, URL-encoded in headers.
#[tauri::command]
pub async fn note_file_add(app: App<'_>, request: Request<'_>) -> Result<NoteFile> {
    let header = |name: &str| -> Result<Option<String>> {
        let Some(value) = request.headers().get(name) else {
            return Ok(None);
        };
        let text = value
            .to_str()
            .map_err(|_| Error::invalid(format!("invalid header {name}")))?;
        percent_decode(text).map(Some)
    };
    let required = |name: &str| header(name)?.ok_or_else(|| Error::invalid(name));
    let notebook = required("x-notebook")?;
    let folder = header("x-folder")?;
    let name = required("x-name")?;
    let data = match request.body() {
        InvokeBody::Raw(data) => data.clone(),
        // Fallback of the IPC when the custom protocol is not available.
        InvokeBody::Json(value) => serde_json::from_value(value.clone())?,
    };
    app.notes
        .file_add(&notebook, folder.as_deref(), &name, &data)
        .await
}

fn percent_decode(text: &str) -> Result<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let mut digit = || bytes.next().and_then(|d| char::from(d).to_digit(16));
        match (digit(), digit()) {
            (Some(high), Some(low)) => out.push((high * 16 + low) as u8),
            _ => return Err(Error::invalid("invalid encoding")),
        }
    }
    String::from_utf8(out).map_err(|_| Error::invalid("invalid encoding"))
}

/// Attaches a file from the disk, chosen by the user.
#[tauri::command]
pub async fn note_file_add_path(
    app: App<'_>,
    notebook_id: String,
    folder_id: Option<String>,
    path: String,
) -> Result<NoteFile> {
    app.require_unlocked()?;
    let path = Path::new(&path);
    let name = path
        .file_name()
        .ok_or_else(|| Error::invalid("not a file"))?
        .to_string_lossy();
    let size = tokio::fs::metadata(path).await?.len();
    if size > portopus_store::NOTE_FILE_LIMIT {
        return Err(Error::invalid("the attachment is too large"));
    }
    let data = tokio::fs::read(path).await?;
    app.notes
        .file_add(&notebook_id, folder_id.as_deref(), &name, &data)
        .await
}

#[tauri::command]
pub async fn note_file_read(app: App<'_>, id: String) -> Result<Response> {
    Ok(Response::new(app.notes.file_read(&id).await?))
}

/// Writes a decrypted copy where the user chose.
#[tauri::command]
pub async fn note_file_export(app: App<'_>, id: String, path: String) -> Result<()> {
    let data = app.notes.file_read(&id).await?;
    Ok(tokio::fs::write(path, data).await?)
}

#[tauri::command]
pub async fn note_versions(app: App<'_>, id: String) -> Result<Vec<NoteVersion>> {
    app.notes.versions(&id).await
}

#[tauri::command]
pub async fn note_version(app: App<'_>, version_id: String) -> Result<String> {
    app.notes.version(&version_id).await
}

/// Keeps the current text in the history, before replacing it.
#[tauri::command]
pub async fn note_version_keep(app: App<'_>, id: String) -> Result<()> {
    app.notes.keep_version(&id).await
}

#[tauri::command]
pub async fn obsidian_vaults() -> Result<Vec<ObsidianVault>> {
    obsidian::vaults().await
}

#[tauri::command]
pub async fn obsidian_preview(
    app: App<'_>,
    path: String,
    notebook_id: Option<String>,
    op_id: String,
) -> Result<ObsidianPreview> {
    let op = app.begin(&op_id);
    obsidian::preview(
        &app.store,
        Path::new(&path),
        notebook_id.as_deref(),
        &op.cancel,
    )
    .await
}

#[tauri::command]
pub async fn obsidian_import(
    app: App<'_>,
    options: ObsidianImport,
    op_id: String,
    channel: Channel<JobProgress>,
) -> Result<ObsidianReport> {
    let op = app.begin(&op_id);
    obsidian::import(&app.store, &options, progress(channel), &op.cancel).await
}

#[tauri::command]
pub async fn notes_export(
    app: App<'_>,
    notebook_id: String,
    path: String,
    op_id: String,
    channel: Channel<JobProgress>,
) -> Result<ObsidianReport> {
    let op = app.begin(&op_id);
    obsidian::export(
        &app.store,
        &notebook_id,
        Path::new(&path),
        progress(channel),
        &op.cancel,
    )
    .await
}
