//! Databases. Each agent has its own sessions, which stay open between calls.
use super::call::Call;
use super::{Inner, cut, text};
use crate::resolve::db_target;
use crate::state::{lock, now_ms};
use portopus_core::db::{Danger, QueryEvent, QueryHistoryItem, TableRef};
use portopus_core::mcp::*;
use portopus_core::model::DbConnection;
use portopus_core::{Error, ErrorCode, Result};
use portopus_db::{DbSession, ExecuteRequest};
use portopus_ssh::LocalTunnel;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OnceCell, mpsc};
use tokio_util::sync::CancellationToken;

const IDLE: Duration = Duration::from_secs(600);
const MAX_ROWS: u32 = 1000;
const MAX_CELL: usize = 4000;
/// Of all the results of a call.
const MAX_TEXT: usize = 200_000;

struct Open {
    session: Arc<dyn DbSession>,
    /// Record it was opened with. When it changes, another session is opened.
    record: DbConnection,
    turn: tokio::sync::Mutex<()>,
    used: Mutex<Instant>,
    _tunnel: Option<LocalTunnel>,
}

/// Agent, connection and whether it may write.
type Key = (String, String, bool);

#[derive(Default)]
pub struct Databases(Mutex<HashMap<Key, Arc<OnceCell<Arc<Open>>>>>);

impl Databases {
    async fn close(cells: Vec<Arc<OnceCell<Arc<Open>>>>) {
        let open = cells.iter().filter_map(|c| c.get());
        futures::future::join_all(open.map(|o| o.session.close())).await;
    }

    pub async fn close_all(&self) {
        let all = lock(&self.0).drain().map(|(_, c)| c).collect();
        Self::close(all).await;
    }

    pub async fn close_idle(&self) {
        let mut idle = Vec::new();
        lock(&self.0).retain(|_, cell| {
            let keep = cell
                .get()
                .is_none_or(|o| o.turn.try_lock().is_err() || lock(&o.used).elapsed() <= IDLE);
            if !keep {
                idle.push(cell.clone());
            }
            keep
        });
        Self::close(idle).await;
    }

    async fn forget(&self, key: &Key) {
        let gone = lock(&self.0).remove(key);
        Self::close(gone.into_iter().collect()).await;
    }
}

#[derive(Deserialize)]
pub struct Browse {
    database: String,
    #[serde(default)]
    path: Vec<String>,
}
#[derive(Deserialize)]
pub struct Describe {
    database: String,
    schema: Option<String>,
    table: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sql {
    database: String,
    sql: String,
    limit: Option<u32>,
    timeout_seconds: Option<u64>,
}

#[derive(Default)]
struct Statement {
    columns: Vec<String>,
    rows: Vec<Value>,
    rows_affected: u64,
    cut: bool,
}

impl Inner {
    async fn session(
        &self,
        call: &Call<'_>,
        db: &DbConnection,
        write: bool,
    ) -> Result<(Key, Arc<Open>)> {
        let key = (call.agent_key(), db.id.clone(), write);
        let known = lock(&self.databases.0).get(&key).cloned();
        if let Some(open) = known.as_ref().and_then(|c| c.get())
            && open.record != *db
        {
            self.databases.forget(&key).await;
        }
        let cell = lock(&self.databases.0)
            .entry(key.clone())
            .or_default()
            .clone();
        let open = cell
            .get_or_try_init(|| async {
                let mut record = db.clone();
                record.read_only |= !write;
                let cancel = CancellationToken::new();
                let (target, tunnel) =
                    db_target(&self.parts.connector, &record, None, &cancel).await?;
                let session = portopus_db::open(target).await.map_err(|e| {
                    match tunnel.as_ref().and_then(|t| t.last_error()) {
                        Some(cause) => e.with_detail(cause),
                        None => e,
                    }
                })?;
                Ok::<_, Error>(Arc::new(Open {
                    session,
                    record: db.clone(),
                    turn: tokio::sync::Mutex::default(),
                    used: Mutex::new(Instant::now()),
                    _tunnel: tunnel,
                }))
            })
            .await?
            .clone();
        *lock(&open.used) = Instant::now();
        Ok((key, open))
    }

    /// The next call opens another session when this one is gone.
    async fn kept<T>(&self, key: &Key, result: Result<T>) -> Result<T> {
        if result.as_ref().is_err_and(|e| {
            matches!(
                e.code,
                ErrorCode::Network | ErrorCode::Io | ErrorCode::Internal
            )
        }) {
            self.databases.forget(key).await;
        }
        result
    }

    pub async fn browse_database(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Browse,
    ) -> Result<String> {
        let (db, _) = self
            .connection(call, config, &a.database, McpAccess::Read)
            .await?;
        call.detail(&a.path.join(" / "));
        let (key, open) = self.session(call, &db, false).await?;
        let _turn = open.turn.lock().await;
        let nodes = self
            .kept(&key, open.session.children(&a.path).await)
            .await?;
        let nodes: Vec<_> = nodes
            .iter()
            .map(|n| {
                let mut node = json!({ "name": n.name, "kind": n.kind });
                if let Some(detail) = &n.detail {
                    node["detail"] = detail.as_str().into();
                }
                if n.has_children {
                    node["path"] = json!(n.path);
                }
                node
            })
            .collect();
        text(&nodes)
    }

    pub async fn describe_table(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Describe,
    ) -> Result<String> {
        let (db, _) = self
            .connection(call, config, &a.database, McpAccess::Read)
            .await?;
        let table = TableRef {
            schema: a.schema.filter(|s| !s.is_empty()),
            name: a.table,
        };
        let name = table.schema.iter().chain([&table.name]);
        call.detail(&name.cloned().collect::<Vec<_>>().join("."));
        let (key, open) = self.session(call, &db, false).await?;
        let _turn = open.turn.lock().await;
        self.kept(&key, open.session.ddl(&table).await).await
    }

    pub async fn run_sql(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Sql,
        need: McpAccess,
    ) -> Result<String> {
        let write = need == McpAccess::Write;
        let (db, production) = self.connection(call, config, &a.database, need).await?;
        call.detail(&a.sql);
        if write && db.read_only {
            return Err(call.denied(format!(
                "the connection {} is read-only in Portopus",
                db.name
            )));
        }
        let (key, open) = self.session(call, &db, write).await?;
        let mut confirmations = Vec::new();
        if write {
            let dangers: Vec<Danger> = open.session.inspect(&a.sql, production);
            call.approve(
                config,
                McpArea::Databases,
                &db.id,
                &a.sql,
                !dangers.is_empty(),
            )
            .await?;
            confirmations.extend(dangers.into_iter().map(|d| d.confirm));
        }
        let _turn = open.turn.lock().await;
        let started = Instant::now();
        let request = ExecuteRequest {
            sql: a.sql.clone(),
            page_size: a.limit.unwrap_or(100).clamp(1, MAX_ROWS),
            confirmations,
            production,
        };
        let limit = Duration::from_secs(a.timeout_seconds.unwrap_or(60).clamp(1, 600));
        let result = execute(open.session.as_ref(), request, write, limit).await;
        *lock(&open.used) = Instant::now();
        let rows = |s: &Vec<Statement>| {
            s.iter()
                .map(|s| s.rows.len() as u64 + s.rows_affected)
                .sum()
        };
        let item = QueryHistoryItem {
            id: String::new(),
            connection_id: db.id.clone(),
            sql: a.sql,
            executed_at: now_ms(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            rows: result.as_ref().map_or(0, rows),
            error: result.as_ref().err().map(|e| e.message.clone()),
        };
        if let Err(e) = self.parts.store.history_add(&item).await {
            tracing::warn!("query history: {e}");
        }
        let results: Vec<_> = self
            .kept(&key, result)
            .await?
            .into_iter()
            .map(|s| {
                let mut out = json!({ "rowsAffected": s.rows_affected });
                if !s.columns.is_empty() {
                    out = json!({ "columns": s.columns, "rows": s.rows });
                    if s.cut {
                        out["more"] =
                            "there are more rows: raise the limit or narrow the query".into();
                    }
                }
                out
            })
            .collect();
        text(&results)
    }
}

/// A full page ends a read, and what comes after it in the script does not run. When writing, the rest
/// of the rows is thrown away so that the script goes on.
async fn execute(
    session: &dyn DbSession,
    request: ExecuteRequest,
    write: bool,
    limit: Duration,
) -> Result<Vec<Statement>> {
    let page = request.page_size as usize;
    let (tx, mut events) = mpsc::channel(8);
    let running = session.execute(request, tx).await?;
    let mut out: Vec<Statement> = Vec::new();
    let mut size = 0;
    let collect = async {
        while let Some(event) = events.recv().await {
            match event {
                QueryEvent::Statement { .. } => out.push(Statement::default()),
                QueryEvent::Columns { columns, .. } => {
                    if let Some(last) = out.last_mut() {
                        last.columns = columns.into_iter().map(|c| c.name).collect();
                    }
                }
                QueryEvent::Rows { rows, .. } => {
                    let Some(last) = out.last_mut() else { continue };
                    for row in rows {
                        if last.rows.len() >= page || size > MAX_TEXT {
                            last.cut = true;
                            break;
                        }
                        let row: Vec<_> = row
                            .into_iter()
                            .map(|c| c.map(|c| cut(&c, MAX_CELL)))
                            .collect();
                        size += row.iter().flatten().map(String::len).sum::<usize>();
                        last.rows.push(json!(row));
                    }
                }
                QueryEvent::PageEnd { .. } => {
                    if let Some(last) = out.last_mut() {
                        last.cut = true;
                    }
                    if !write || running.fetch_more().is_err() {
                        break;
                    }
                }
                QueryEvent::StatementDone { rows_affected, .. } => {
                    if let Some(last) = out.last_mut() {
                        last.rows_affected = rows_affected;
                    }
                }
                QueryEvent::Failed { error, index } => {
                    return Err(match index {
                        0 => error,
                        n => Error {
                            message: format!(
                                "statement {} failed, after {n} that ran: {}",
                                n + 1,
                                error.message
                            ),
                            ..error
                        },
                    });
                }
                QueryEvent::Finished => break,
            }
        }
        Ok(())
    };
    match tokio::time::timeout(limit, collect).await {
        Ok(result) => result.map(|()| out),
        Err(_) => {
            running.cancel().await;
            Err(Error::new(
                ErrorCode::Timeout,
                format!(
                    "the database took more than {} seconds; the statement was cancelled",
                    limit.as_secs()
                ),
            ))
        }
    }
}
