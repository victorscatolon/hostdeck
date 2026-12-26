use super::{App, progress};
use crate::resolve::{db_host, db_target, direct_db_target, is_production};
use crate::state::{AppState, OpenDb, RunningQuery, lock, now_ms};
use portopus_core::db::*;
use portopus_core::model::{DbConnection, DbDriver};
use portopus_core::{Error, ErrorCode, Result, Secret, new_id};
use portopus_db::{ExecuteRequest, RemoteTools};
use std::path::Path;
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[tauri::command]
pub async fn db_test(
    app: App<'_>,
    connection: DbConnection,
    password: Option<Secret>,
) -> Result<String> {
    app.require_unlocked()?;
    let (target, _tunnel) = db_target(
        &app.connector,
        &connection,
        password,
        &CancellationToken::new(),
    )
    .await?;
    portopus_db::test_connection(target).await
}

#[tauri::command]
pub async fn db_open(app: App<'_>, connection_id: String) -> Result<String> {
    let connection: DbConnection = app.store.get(&connection_id).await?;
    let production = is_production(&app.store, &connection).await?;
    let (target, tunnel) =
        db_target(&app.connector, &connection, None, &CancellationToken::new()).await?;
    let session = match portopus_db::open(target).await {
        Ok(session) => session,
        Err(e) => {
            // The database failure is usually a consequence of the tunnel's, which explains it
            // better.
            let cause = tunnel.as_ref().and_then(|t| t.last_error());
            return Err(match cause {
                Some(cause) => e.with_detail(cause),
                None => e,
            });
        }
    };
    let id = new_id();
    let open = OpenDb {
        session,
        connection_id,
        production,
        file_path: connection.file_path,
        _tunnel: tunnel,
    };
    lock(&app.databases).insert(id.clone(), Arc::new(open));
    Ok(id)
}

#[tauri::command]
pub async fn db_close(app: App<'_>, session_id: String) -> Result<()> {
    let open = lock(&app.databases).remove(&session_id);
    lock(&app.queries).retain(|_, q| q.session_id != session_id);
    if let Some(open) = open {
        open.session.close().await;
    }
    Ok(())
}

#[tauri::command]
pub async fn db_children(
    app: App<'_>,
    session_id: String,
    path: Vec<String>,
) -> Result<Vec<DbNode>> {
    app.database(&session_id)?.session.children(&path).await
}

#[tauri::command]
pub async fn db_completion(app: App<'_>, session_id: String) -> Result<Vec<CompletionTable>> {
    app.database(&session_id)?.session.completion().await
}

#[tauri::command]
pub async fn db_ddl(app: App<'_>, session_id: String, table: TableRef) -> Result<String> {
    app.database(&session_id)?.session.ddl(&table).await
}

#[tauri::command]
pub async fn db_statement_at(
    driver: DbDriver,
    sql: String,
    offset: usize,
) -> Result<Option<(usize, usize)>> {
    Ok(portopus_db::statement_at(driver, &sql, offset))
}

#[tauri::command]
pub async fn db_inspect(app: App<'_>, session_id: String, sql: String) -> Result<Vec<Danger>> {
    let db = app.database(&session_id)?;
    Ok(db.session.inspect(&sql, db.production))
}

#[tauri::command]
pub async fn db_execute(
    handle: AppHandle,
    app: App<'_>,
    session_id: String,
    sql: String,
    page_size: u32,
    confirmations: Vec<String>,
    channel: Channel<QueryEvent>,
) -> Result<String> {
    let db = app.database(&session_id)?;
    let (tx, rx) = mpsc::channel(8);
    let request = ExecuteRequest {
        sql: sql.clone(),
        page_size,
        confirmations,
        production: db.production,
    };
    let query = db.session.execute(request, tx).await?;
    let id = query.id().to_owned();
    lock(&app.queries).insert(
        id.clone(),
        RunningQuery {
            session_id,
            handle: query,
        },
    );
    let item = QueryHistoryItem {
        id: String::new(),
        connection_id: db.connection_id.clone(),
        sql,
        executed_at: now_ms(),
        elapsed_ms: 0,
        rows: 0,
        error: None,
    };
    tauri::async_runtime::spawn(pump(handle, id.clone(), rx, channel, item));
    Ok(id)
}

async fn pump(
    app: AppHandle,
    id: String,
    mut events: mpsc::Receiver<QueryEvent>,
    channel: Channel<QueryEvent>,
    mut item: QueryHistoryItem,
) {
    while let Some(event) = events.recv().await {
        match &event {
            QueryEvent::StatementDone {
                rows_affected,
                rows_returned,
                elapsed_ms,
                ..
            } => {
                item.elapsed_ms += elapsed_ms;
                item.rows += rows_affected + rows_returned;
            }
            QueryEvent::Failed { error, .. } => item.error = Some(error.message.clone()),
            _ => {}
        }
        // Dropping the receiver cancels the execution on the server.
        if channel.send(event).is_err() {
            break;
        }
    }
    let state = app.state::<AppState>();
    lock(&state.queries).remove(&id);
    if let Err(e) = state.store.history_add(&item).await
        && e.code != ErrorCode::VaultLocked
    {
        tracing::warn!("query history: {e}");
    }
}

fn query(app: &App<'_>, id: &str) -> Option<Arc<portopus_db::QueryHandle>> {
    lock(&app.queries).get(id).map(|q| q.handle.clone())
}

#[tauri::command]
pub fn db_fetch_more(app: App<'_>, query_id: String) -> Result<()> {
    query(&app, &query_id)
        .ok_or_else(|| {
            Error::new(
                ErrorCode::Conflict,
                "the result was closed; run the query again",
            )
        })?
        .fetch_more()
}

#[tauri::command]
pub async fn db_cancel(app: App<'_>, query_id: String) -> Result<()> {
    if let Some(q) = query(&app, &query_id) {
        q.cancel().await;
    }
    Ok(())
}

#[tauri::command]
pub async fn db_explain(
    app: App<'_>,
    session_id: String,
    sql: String,
    analyze: bool,
) -> Result<String> {
    app.database(&session_id)?
        .session
        .explain(&sql, analyze, CancellationToken::new())
        .await
}

#[tauri::command]
pub async fn db_preview_edits(
    app: App<'_>,
    session_id: String,
    table: TableRef,
    edits: Vec<RowEdit>,
) -> Result<Vec<String>> {
    app.database(&session_id)?
        .session
        .preview_edits(&table, &edits)
        .await
}

#[tauri::command]
pub async fn db_apply_edits(
    app: App<'_>,
    session_id: String,
    table: TableRef,
    edits: Vec<RowEdit>,
) -> Result<u64> {
    app.database(&session_id)?
        .session
        .apply_edits(&table, &edits)
        .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn db_export(
    app: App<'_>,
    session_id: String,
    sql: String,
    format: ExportFormat,
    path: String,
    op_id: String,
    channel: Channel<JobProgress>,
) -> Result<()> {
    let op = app.begin(&op_id);
    let session = app.database(&session_id)?.session.clone();
    session
        .export(
            &sql,
            format,
            Path::new(&path),
            progress(channel),
            op.cancel.clone(),
        )
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn db_csv_preview(path: String, delimiter: Option<String>) -> Result<CsvPreview> {
    portopus_db::csv_preview(Path::new(&path), delimiter.as_deref()).await
}

#[tauri::command]
pub async fn db_csv_import(
    app: App<'_>,
    session_id: String,
    options: CsvImport,
    op_id: String,
    channel: Channel<JobProgress>,
) -> Result<u64> {
    let op = app.begin(&op_id);
    let session = app.database(&session_id)?.session.clone();
    session
        .import_csv(&options, progress(channel), op.cancel.clone())
        .await
}

#[tauri::command]
pub async fn db_history(
    app: App<'_>,
    connection_id: Option<String>,
    search: String,
    limit: u32,
) -> Result<Vec<QueryHistoryItem>> {
    app.store
        .history(connection_id.as_deref(), &search, limit)
        .await
}

#[tauri::command]
pub async fn db_history_clear(app: App<'_>, connection_id: Option<String>) -> Result<()> {
    app.store.history_clear(connection_id.as_deref()).await
}

/// With a host, the tools run on the server and see the database at its address from there.
async fn tools(
    app: &App<'_>,
    db: &DbConnection,
    cancel: &CancellationToken,
) -> Result<(DbTarget, Option<RemoteTools>)> {
    let target = direct_db_target(&app.store, db).await?;
    let remote = match db_host(db) {
        Some(host_id) => Some(RemoteTools {
            ssh: Arc::new(app.connector.open(host_id, cancel).await?),
            address: target.address.clone(),
            port: target.port,
        }),
        None => None,
    };
    Ok((target, remote))
}

#[tauri::command]
pub async fn db_dump(
    app: App<'_>,
    connection_id: String,
    path: String,
    op_id: String,
    channel: Channel<JobProgress>,
) -> Result<()> {
    let op = app.begin(&op_id);
    let db: DbConnection = app.store.get(&connection_id).await?;
    let (target, remote) = tools(&app, &db, &op.cancel).await?;
    let path = Path::new(&path);
    portopus_db::dump(
        &target,
        remote.as_ref(),
        path,
        progress(channel),
        op.cancel.clone(),
    )
    .await
}

#[tauri::command]
pub async fn db_restore(
    app: App<'_>,
    connection_id: String,
    path: String,
    confirmation: Option<String>,
    op_id: String,
    channel: Channel<JobProgress>,
) -> Result<()> {
    let op = app.begin(&op_id);
    let db: DbConnection = app.store.get(&connection_id).await?;
    if is_production(&app.store, &db).await? && confirmation.as_deref() != Some(db.name.as_str()) {
        return Err(Error::new(
            ErrorCode::ConfirmationRequired,
            "type the connection name to restore over a production database",
        ));
    }
    let in_use = db.driver == DbDriver::Sqlite
        && lock(&app.databases)
            .values()
            .any(|o| o.file_path == db.file_path);
    if in_use {
        return Err(Error::new(
            ErrorCode::Conflict,
            "the database file is open in a tab; close it before restoring",
        ));
    }
    let (target, remote) = tools(&app, &db, &op.cancel).await?;
    let path = Path::new(&path);
    portopus_db::restore(
        &target,
        remote.as_ref(),
        path,
        progress(channel),
        op.cancel.clone(),
    )
    .await
}
