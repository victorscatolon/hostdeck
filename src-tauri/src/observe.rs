//! Sources ready to query: saved ones, hosts and databases. Everything stays in memory and is
//! forgotten when the vault locks.
use crate::resolve::{db_target, secret};
use crate::state::{Connector, lock};
use async_trait::async_trait;
use hostdeck_core::db::QueryEvent;
use hostdeck_core::model::{DbConnection, DbDriver, EntityKind, Host};
use hostdeck_core::observe::*;
use hostdeck_core::ssh::{BoxStream, ConnectionState, RemoteProcess, SshChannels};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_db::{DbSession, ExecuteRequest};
use hostdeck_observe::engine::MIN_INTERVAL;
use hostdeck_observe::host::HostSource;
use hostdeck_observe::{Engine, SourceConfig, TelemetrySource, connect, database};
use hostdeck_ssh::{LocalTunnel, SshConnection};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OnceCell, mpsc};
use tokio_util::sync::CancellationToken;

/// The names of what exists in a source change little.
const NAMES_FRESH: Duration = Duration::from_secs(300);
const SEARCH_TIMEOUT: Duration = Duration::from_secs(10);
const QUERY_TIMEOUT: Duration = Duration::from_secs(45);
const DATABASE_IDLE: Duration = Duration::from_secs(300);
const MAX_FOUND: usize = 60;

/// Connection of the moment of a host. Never opens one: after a manual disconnection it fails until
/// the user connects again.
pub struct OpenHost {
    pub connector: Arc<Connector>,
    pub host_id: String,
}

impl OpenHost {
    fn connection(&self) -> Result<SshConnection> {
        self.connector
            .ssh
            .connection(&self.host_id)
            .filter(|c| matches!(c.info().state, ConnectionState::Connected))
            .ok_or_else(|| Error::new(ErrorCode::Network, "the host is not connected"))
    }
}

#[async_trait]
impl SshChannels for OpenHost {
    async fn open_subsystem(&self, name: &str) -> Result<BoxStream> {
        self.connection()?.open_subsystem(name).await
    }
    async fn open_tcp(&self, address: &str, port: u16) -> Result<BoxStream> {
        self.connection()?.open_tcp(address, port).await
    }
    async fn exec(&self, command: &str) -> Result<RemoteProcess> {
        self.connection()?.exec(command).await
    }
}

struct Database {
    session: Arc<dyn DbSession>,
    driver: DbDriver,
    /// One query at a time per connection.
    turn: tokio::sync::Mutex<()>,
    used: Mutex<Instant>,
    _tunnel: Option<LocalTunnel>,
}

pub struct Observe {
    connector: Arc<Connector>,
    sources: Mutex<HashMap<String, Arc<dyn TelemetrySource>>>,
    hosts: Mutex<HashMap<String, Arc<HostSource>>>,
    /// Each cell opens on its own, so that a slow database does not hold the others back.
    databases: Mutex<HashMap<String, Arc<OnceCell<Arc<Database>>>>>,
    queries: Engine<QueryResult>,
    overviews: Engine<ServiceOverview>,
    names: Engine<Vec<Resource>>,
    summaries: Engine<HostSummary>,
}

fn key(source: &SourceRef) -> &str {
    match source {
        SourceRef::Source { source_id } => source_id,
        SourceRef::Host { host_id } => host_id,
        SourceRef::Database { connection_id } => connection_id,
    }
}

impl Observe {
    pub fn new(connector: Arc<Connector>) -> Self {
        Self {
            connector,
            sources: Mutex::default(),
            hosts: Mutex::default(),
            databases: Mutex::default(),
            queries: Engine::default(),
            overviews: Engine::default(),
            names: Engine::default(),
            summaries: Engine::default(),
        }
    }

    /// Records changed here or by the sync: whatever was resolved from them is out of date.
    pub async fn changed(&self, kind: EntityKind) {
        use EntityKind as K;
        if matches!(
            kind,
            K::ObserveSource | K::Secret | K::Host | K::DbConnection
        ) {
            self.forget_sources();
        }
        if matches!(kind, K::DbConnection | K::Secret) {
            self.close_databases().await;
        }
    }

    fn forget_sources(&self) {
        lock(&self.sources).clear();
        self.queries.clear();
        self.overviews.clear();
        self.names.clear();
    }

    pub fn forget_all(&self) {
        self.forget_sources();
        lock(&self.hosts).clear();
        self.summaries.clear();
    }

    pub async fn close_databases(&self) {
        let open: Vec<_> = lock(&self.databases).drain().map(|(_, c)| c).collect();
        close_all(&open).await;
    }

    pub async fn close_idle_databases(&self) {
        let mut idle = Vec::new();
        lock(&self.databases).retain(|_, cell| {
            let keep = cell
                .get()
                .is_none_or(|d| lock(&d.used).elapsed() <= DATABASE_IDLE);
            if !keep {
                idle.push(cell.clone());
            }
            keep
        });
        close_all(&idle).await;
    }

    fn channels(&self, host_id: &str) -> Arc<dyn SshChannels> {
        Arc::new(OpenHost {
            connector: self.connector.clone(),
            host_id: host_id.to_owned(),
        })
    }

    fn connected(&self, host_id: &str) -> bool {
        self.connector
            .ssh
            .connection(host_id)
            .is_some_and(|c| matches!(c.info().state, ConnectionState::Connected))
    }

    /// Connector of a source being edited, or saved. `typed` replaces the saved secret.
    pub async fn build(
        &self,
        source: ObserveSource,
        typed: Option<Secret>,
    ) -> Result<Arc<dyn TelemetrySource>> {
        let secret = match typed {
            Some(typed) => Some(typed),
            None => secret(&self.connector.store, source.secret_id.as_deref()).await?,
        };
        connect(SourceConfig {
            channels: source.host_id.as_deref().map(|id| self.channels(id)),
            source,
            secret,
        })
    }

    pub async fn open_host(&self, host_id: &str, cancel: &CancellationToken) -> Result<()> {
        self.connector.open(host_id, cancel).await.map(|_| ())
    }

    /// With `open`, connects to the SSH host if needed, which may ask the user something.
    pub async fn source(
        &self,
        source: &SourceRef,
        open: bool,
        cancel: &CancellationToken,
    ) -> Result<Arc<dyn TelemetrySource>> {
        match source {
            SourceRef::Source { source_id } => {
                let saved: ObserveSource = self.connector.store.get(source_id).await?;
                if let Some(host) = saved.host_id.as_deref().filter(|_| open) {
                    self.open_host(host, cancel).await?;
                }
                if let Some(ready) = lock(&self.sources).get(source_id) {
                    return Ok(ready.clone());
                }
                let ready = self.build(saved, None).await?;
                lock(&self.sources).insert(source_id.clone(), ready.clone());
                Ok(ready)
            }
            SourceRef::Host { host_id } => {
                if open {
                    self.open_host(host_id, cancel).await?;
                }
                Ok(self.host(host_id))
            }
            SourceRef::Database { .. } => Err(Error::new(
                ErrorCode::Unsupported,
                "a database only answers queries",
            )),
        }
    }

    fn host(&self, host_id: &str) -> Arc<HostSource> {
        lock(&self.hosts)
            .entry(host_id.to_owned())
            .or_insert_with(|| Arc::new(HostSource::new(self.channels(host_id))))
            .clone()
    }

    pub async fn query(
        &self,
        mut request: QueryRequest,
        open: bool,
        cancel: &CancellationToken,
    ) -> Result<Arc<QueryResult>> {
        // Widgets that refresh together ask for the same period, up to a few milliseconds.
        let step = request.range.step_secs(request.max_points).max(5) * 1000;
        let span = request.range.to_ms.saturating_sub(request.range.from_ms);
        request.range.to_ms = request.range.to_ms.div_ceil(step) * step;
        request.range.from_ms = request.range.to_ms.saturating_sub(span);
        let id = key(&request.source).to_owned();
        let text = serde_json::to_string(&request)?;
        if let SourceRef::Database { connection_id } = &request.source {
            let connection_id = connection_id.clone();
            let limit = request.limit;
            return self
                .queries
                .get(&id, &text, MIN_INTERVAL, || async {
                    self.query_database(&connection_id, &request.query, limit, open, cancel)
                        .await
                })
                .await;
        }
        let source = self.source(&request.source, open, cancel).await?;
        self.queries
            .get(&id, &text, MIN_INTERVAL, || async {
                source
                    .query(
                        &request.query,
                        request.range,
                        request.max_points,
                        request.limit,
                    )
                    .await
            })
            .await
    }

    async fn database(
        &self,
        connection_id: &str,
        open: bool,
        cancel: &CancellationToken,
    ) -> Result<Arc<Database>> {
        let cell = lock(&self.databases)
            .entry(connection_id.to_owned())
            .or_default()
            .clone();
        let ready = cell
            .get_or_try_init(|| self.open_database(connection_id, open, cancel))
            .await?;
        *lock(&ready.used) = Instant::now();
        Ok(ready.clone())
    }

    async fn open_database(
        &self,
        connection_id: &str,
        open: bool,
        cancel: &CancellationToken,
    ) -> Result<Arc<Database>> {
        let mut connection: DbConnection = self.connector.store.get(connection_id).await?;
        connection.read_only = true;
        if let Some(host) = crate::resolve::db_host(&connection)
            && !open
            && !self.connected(host)
        {
            return Err(Error::new(ErrorCode::Network, "the host is not connected"));
        }
        let (target, tunnel) = db_target(&self.connector, &connection, None, cancel).await?;
        Ok(Arc::new(Database {
            session: hostdeck_db::open(target).await?,
            driver: connection.driver,
            turn: tokio::sync::Mutex::default(),
            used: Mutex::new(Instant::now()),
            _tunnel: tunnel,
        }))
    }

    async fn query_database(
        &self,
        connection_id: &str,
        query: &ObserveQuery,
        limit: u32,
        open: bool,
        cancel: &CancellationToken,
    ) -> Result<QueryResult> {
        let database = self.database(connection_id, open, cancel).await?;
        let sql = if query.expression.trim().is_empty() {
            database::health_queries(database.driver)
                .iter()
                .find(|q| q.id == query.preset)
                .map(|q| q.sql.to_owned())
                .ok_or_else(|| Error::invalid("the widget has no query"))?
        } else {
            query.expression.clone()
        };
        let _turn = database.turn.lock().await;
        let result = tokio::time::timeout(
            QUERY_TIMEOUT,
            read_table(database.session.as_ref(), sql, limit),
        )
        .await
        .unwrap_or_else(|_| {
            Err(Error::new(
                ErrorCode::Timeout,
                "the database took too long to answer",
            ))
        });
        if result
            .as_ref()
            // What the server answers about the query says nothing against the connection.
            .is_err_and(|e| {
                !matches!(
                    e.code,
                    ErrorCode::Database | ErrorCode::ReadOnly | ErrorCode::PermissionDenied
                )
            })
        {
            // The connection may be gone: the next query opens another.
            lock(&self.databases).remove(connection_id);
            database.session.close().await;
        }
        result
    }

    /// Presets of a database do not need a connection.
    pub async fn database_catalog(
        &self,
        connection_id: &str,
        request: &CatalogRequest,
    ) -> Result<Vec<CatalogItem>> {
        if request.kind != CatalogKind::Presets {
            return Ok(Vec::new());
        }
        let connection: DbConnection = self.connector.store.get(connection_id).await?;
        Ok(database::presets(connection.driver))
    }

    pub async fn overview(
        &self,
        source: &SourceRef,
        service: &str,
        range: TimeRange,
        max_points: u32,
        cancel: &CancellationToken,
    ) -> Result<Arc<ServiceOverview>> {
        let ready = self.source(source, true, cancel).await?;
        let minute = range.to_ms / 60_000;
        let text = format!(
            "{service}\n{minute}\n{}\n{max_points}",
            range.seconds() / 60
        );
        self.overviews
            .get(key(source), &text, MIN_INTERVAL, || async {
                ready.overview(service, range, max_points).await
            })
            .await
    }

    /// `None` when the host is not connected: the deck never opens a connection.
    pub async fn summary(&self, host_id: &str) -> Result<Option<HostSummary>> {
        if !self.connected(host_id) {
            return Ok(None);
        }
        let host = self.host(host_id);
        let summary = self
            .summaries
            .get(host_id, "", MIN_INTERVAL, || async { host.summary().await })
            .await?;
        Ok(Some((*summary).clone()))
    }

    /// Names in every source that answers without opening an SSH connection.
    pub async fn search(&self, text: &str) -> Result<SearchResult> {
        let saved = self.connector.store.list::<ObserveSource>().await?;
        let hosts = self.connector.store.list::<Host>().await?;
        let sources = saved
            .into_iter()
            .filter(|s| !matches!(s.kind, SourceKind::HttpCheck | SourceKind::HttpJson))
            .filter(|s| s.host_id.as_deref().is_none_or(|h| self.connected(h)))
            .map(|s| {
                let source = SourceRef::Source { source_id: s.id };
                (source, s.name, Some(s.kind))
            });
        let hosts = hosts
            .into_iter()
            .filter(|h| self.connected(&h.id))
            .map(|h| (SourceRef::Host { host_id: h.id }, h.name, None));
        let asked = sources.chain(hosts).map(|(source, name, kind)| async move {
            let found = tokio::time::timeout(SEARCH_TIMEOUT, self.names_of(&source, text))
                .await
                .unwrap_or_else(|_| {
                    Err(Error::new(
                        ErrorCode::Timeout,
                        "the source took too long to answer",
                    ))
                });
            (source, name, kind, found)
        });
        let mut result = SearchResult::default();
        for (source, source_name, source_kind, found) in futures::future::join_all(asked).await {
            match found {
                Ok(all) => result.found.extend(
                    all.iter()
                        .filter(|r| matches(&r.name, text))
                        .take(MAX_FOUND)
                        .map(|r| FoundResource {
                            source: source.clone(),
                            source_name: source_name.clone(),
                            source_kind,
                            resource: r.clone(),
                        }),
                ),
                Err(error) => result.failures.push(SearchFailure { source_name, error }),
            }
        }
        Ok(result)
    }

    async fn names_of(&self, source: &SourceRef, text: &str) -> Result<Arc<Vec<Resource>>> {
        let ready = self
            .source(source, false, &CancellationToken::new())
            .await?;
        let text = if ready.searches_by_text() {
            text.trim()
        } else {
            ""
        };
        self.names
            .get(key(source), text, NAMES_FRESH, || async {
                ready.resources(text).await
            })
            .await
    }
}

async fn close_all(cells: &[Arc<OnceCell<Arc<Database>>>]) {
    let open = cells.iter().filter_map(|c| c.get());
    futures::future::join_all(open.map(|d| d.session.close())).await;
}

/// Every word of the search is somewhere in the name.
fn matches(name: &str, text: &str) -> bool {
    let name = name.to_lowercase();
    text.to_lowercase()
        .split_whitespace()
        .all(|word| name.contains(word))
}

/// First result of the statement, up to `limit` rows.
async fn read_table(session: &dyn DbSession, sql: String, limit: u32) -> Result<QueryResult> {
    let (tx, mut events) = mpsc::channel(8);
    let request = ExecuteRequest {
        sql,
        page_size: limit.clamp(1, 1000),
        confirmations: Vec::new(),
        production: false,
    };
    let _running = session.execute(request, tx).await?;
    let (mut names, mut rows, mut truncated) = (Vec::new(), Vec::new(), false);
    while let Some(event) = events.recv().await {
        match event {
            QueryEvent::Columns {
                index: 0, columns, ..
            } => {
                names = columns.into_iter().map(|c| c.name).collect();
            }
            QueryEvent::Rows {
                index: 0,
                rows: more,
            } => rows.extend(more),
            QueryEvent::PageEnd { .. } => {
                truncated = true;
                break;
            }
            QueryEvent::Failed { error, .. } => return Err(error),
            QueryEvent::Finished => break,
            _ => {}
        }
    }
    Ok(QueryResult::Table {
        columns: names,
        rows,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn every_word_has_to_be_in_the_name() {
        assert!(matches("Middleware-Core", "core middle"));
        assert!(matches("anything", " "));
        assert!(!matches("middleware-core", "middleware auth"));
    }
}
