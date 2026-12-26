use super::App;
use portopus_core::model::DbConnection;
use portopus_core::observe::*;
use portopus_core::{Error, Result, Secret};
use portopus_observe::source::{capabilities, database_capabilities, host_capabilities};
use portopus_observe::transfer;
use std::collections::HashMap;
use std::future::Future;
use tokio_util::sync::CancellationToken;

/// Runs until it ends or `op_cancel` is called.
pub(super) async fn cancellable<T>(
    app: &App<'_>,
    op_id: &str,
    work: impl AsyncFnOnce(CancellationToken) -> Result<T>,
) -> Result<T> {
    app.require_unlocked()?;
    let op = app.begin(op_id);
    let cancel = op.cancel.clone();
    until(&op.cancel, work(cancel)).await
}

async fn until<T>(cancel: &CancellationToken, work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Error::cancelled()),
        result = work => result,
    }
}

#[tauri::command]
pub fn observe_capabilities() -> AllCapabilities {
    AllCapabilities {
        sources: SourceKind::ALL.map(|k| (k, capabilities(k))).into(),
        host: host_capabilities(),
        database: database_capabilities(),
    }
}

/// `source` may not have been saved yet; `secret` replaces the saved one.
#[tauri::command]
pub async fn observe_test(
    app: App<'_>,
    source: ObserveSource,
    secret: Option<Secret>,
    op_id: String,
) -> Result<SourceInfo> {
    cancellable(&app, &op_id, async |cancel| {
        if let Some(host) = &source.host_id {
            app.observe.open_host(host, &cancel).await?;
        }
        app.observe.build(source, secret).await?.test().await
    })
    .await
}

/// `connect: false`, of the automatic refresh, never opens an SSH connection.
#[tauri::command]
pub async fn observe_query(
    app: App<'_>,
    request: QueryRequest,
    connect: bool,
    op_id: String,
) -> Result<QueryResult> {
    cancellable(&app, &op_id, async |cancel| {
        let result = app.observe.query(request, connect, &cancel).await?;
        Ok((*result).clone())
    })
    .await
}

#[tauri::command]
pub async fn observe_catalog(
    app: App<'_>,
    source: SourceRef,
    request: CatalogRequest,
    op_id: String,
) -> Result<Vec<CatalogItem>> {
    cancellable(&app, &op_id, async |cancel| {
        if let SourceRef::Database { connection_id } = &source {
            return app.observe.database_catalog(connection_id, &request).await;
        }
        let ready = app.observe.source(&source, true, &cancel).await?;
        ready.catalog(&request).await
    })
    .await
}

/// Options for the form of a source that has not been saved yet.
#[tauri::command]
pub async fn observe_catalog_draft(
    app: App<'_>,
    source: ObserveSource,
    secret: Option<Secret>,
    request: CatalogRequest,
    op_id: String,
) -> Result<Vec<CatalogItem>> {
    cancellable(&app, &op_id, async |cancel| {
        if let Some(host) = &source.host_id {
            app.observe.open_host(host, &cancel).await?;
        }
        let ready = app.observe.build(source, secret).await?;
        ready.catalog(&request).await
    })
    .await
}

#[tauri::command]
pub async fn observe_error(
    app: App<'_>,
    source: SourceRef,
    id: String,
    range: TimeRange,
    op_id: String,
) -> Result<ErrorDetail> {
    cancellable(&app, &op_id, async |cancel| {
        let ready = app.observe.source(&source, true, &cancel).await?;
        ready.error(&id, range).await
    })
    .await
}

#[tauri::command]
pub async fn observe_trace(
    app: App<'_>,
    source: SourceRef,
    trace_id: String,
    range: TimeRange,
    op_id: String,
) -> Result<Trace> {
    cancellable(&app, &op_id, async |cancel| {
        let ready = app.observe.source(&source, true, &cancel).await?;
        ready.trace(&trace_id, range).await
    })
    .await
}

#[tauri::command]
pub async fn observe_overview(
    app: App<'_>,
    source: SourceRef,
    service: String,
    range: TimeRange,
    max_points: u32,
    op_id: String,
) -> Result<ServiceOverview> {
    cancellable(&app, &op_id, async |cancel| {
        let overview = app
            .observe
            .overview(&source, &service, range, max_points, &cancel)
            .await?;
        Ok((*overview).clone())
    })
    .await
}

#[tauri::command]
pub async fn observe_search(app: App<'_>, text: String, op_id: String) -> Result<SearchResult> {
    cancellable(&app, &op_id, async |_| app.observe.search(&text).await).await
}

/// `null` when the host is not connected.
#[tauri::command]
pub async fn observe_host_summary(app: App<'_>, host_id: String) -> Result<Option<HostSummary>> {
    app.require_unlocked()?;
    app.observe.summary(&host_id).await
}

/// Without tokens, addresses or hosts. The queries go as they were written.
#[tauri::command]
pub async fn dashboard_export(app: App<'_>, id: String, path: String) -> Result<()> {
    let dashboard: Dashboard = app.store.get(&id).await?;
    let mut widgets = app.store.list::<Widget>().await?;
    widgets.retain(|w| w.dashboard_id == id);
    let mut names = HashMap::new();
    for source in app.store.list::<ObserveSource>().await? {
        names.insert(source.id, source.name);
    }
    for database in app.store.list::<DbConnection>().await? {
        names.insert(database.id, database.name);
    }
    let text = transfer::export(&dashboard, &widgets, |id| names.get(id).cloned())?;
    tokio::fs::write(path, text).await?;
    Ok(())
}

/// Returns the dashboard created. Its widgets have no source until the user picks one.
#[tauri::command]
pub async fn dashboard_import(app: App<'_>, path: String) -> Result<Dashboard> {
    app.require_unlocked()?;
    if tokio::fs::metadata(&path).await?.len() > transfer::MAX_FILE {
        return Err(Error::invalid("the file is too big for a dashboard"));
    }
    let text = tokio::fs::read_to_string(path).await?;
    let (dashboard, widgets) = transfer::import(&text)?;
    app.store.add_dashboard(&dashboard, &widgets).await
}
