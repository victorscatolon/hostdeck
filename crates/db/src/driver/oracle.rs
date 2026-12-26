//! Oracle's own client is synchronous: each connection has a thread that runs what it receives.
use super::{
    Conn, Driver, ExplainPlan, Interrupt, Item, ItemStream, Listing, Opened, Slot, TableInfo, exec,
    feed, rows, scalar,
};
use crate::analyze::Parsed;
use crate::dialect::{float_text, hex, quote_text};
use crate::error::{DbResult, Fail};
use crate::lexer::Flavor;
use async_trait::async_trait;
use oracledb::{
    Config, Connection, ErrorKind, JsonValue, Metadata, OracleIntervalDS, OracleIntervalYM,
    OracleTimestamp, Vector, VectorData,
};
use portopus_core::db::{CellKind, DbTarget, ResultColumn, Row};
use portopus_core::model::{DbDriver, TlsMode};
use portopus_core::{Error, ErrorCode, Secret};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

pub(crate) struct Oracle(pub DbTarget);

/// Dates and numbers with a fixed format, both ways: literals go as text.
pub(crate) const SESSION: &str = "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD HH24:MI:SS' \
    NLS_TIMESTAMP_FORMAT = 'YYYY-MM-DD HH24:MI:SS.FF' \
    NLS_TIMESTAMP_TZ_FORMAT = 'YYYY-MM-DD HH24:MI:SS.FF TZH:TZM' NLS_NUMERIC_CHARACTERS = '.,'";

/// Wait, after asking for the interruption, before giving the connection up.
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

fn failure(e: &oracledb::Error) -> Fail {
    let plain = |code, message: String| Fail::from(Error::new(code, message));
    let text = e.to_string();
    match e.kind() {
        ErrorKind::DbError(_) => {
            let number = e.db_error_code().unwrap_or(0);
            let code = match number {
                1017 | 1005 | 28000 | 28001 | 1045 => ErrorCode::AuthFailed,
                1031 | 1950 | 41900 => ErrorCode::PermissionDenied,
                1013 => ErrorCode::Cancelled,
                1456 | 16000 => ErrorCode::ReadOnly,
                _ => ErrorCode::Database,
            };
            let lost = matches!(
                number,
                28 | 1012 | 1033 | 1034 | 1089 | 1090 | 1092 | 3113 | 3114 | 3135 | 2396
            );
            let mut f = if lost {
                Fail::lost(&text)
            } else {
                plain(code, text)
            };
            f.error = f.error.with_detail(format!("ORA-{number:05}"));
            f.interrupted = number == 1013;
            f
        }
        ErrorKind::DeadConnection
        | ErrorKind::NotConnected
        | ErrorKind::OutOfData
        | ErrorKind::StreamOperation
        | ErrorKind::UnableToRecover
        | ErrorKind::ListenerRefusedConnection(..)
        | ErrorKind::UnexpectedRefuse(_) => Fail::lost(text),
        ErrorKind::TlsOperation | ErrorKind::PemFileOperation => plain(ErrorCode::Network, text),
        ErrorKind::ServerVersionNotSupported => plain(ErrorCode::Unsupported, text),
        _ => plain(ErrorCode::Database, text),
    }
}

fn column(m: &Metadata) -> ResultColumn {
    let db_type = m.data_type();
    let base = db_type.split(['(', ' ']).next().unwrap_or("");
    let kind = match base {
        "NUMBER" | "FLOAT" | "BINARY_INTEGER" => CellKind::Decimal,
        "BINARY_FLOAT" | "BINARY_DOUBLE" => CellKind::Float,
        "BOOLEAN" => CellKind::Boolean,
        "DATE" | "TIMESTAMP" => CellKind::DateTime,
        "JSON" => CellKind::Json,
        "RAW" | "BLOB" => CellKind::Binary,
        "LONG" if db_type == "LONG RAW" => CellKind::Binary,
        "CHAR" | "VARCHAR2" | "NCHAR" | "NVARCHAR2" | "VARCHAR" | "CLOB" | "NCLOB" | "LONG" => {
            CellKind::Text
        }
        _ => CellKind::Other,
    };
    // A whole number that JavaScript also holds.
    let small = db_type
        .strip_prefix("NUMBER(")
        .and_then(|r| r.strip_suffix(')'))
        .and_then(|p| p.parse::<u8>().ok())
        .is_some_and(|p| p <= 15);
    ResultColumn {
        name: m.name().to_owned(),
        db_type,
        kind: if small { CellKind::Integer } else { kind },
    }
}

fn moment(t: &OracleTimestamp, date_only: bool) -> String {
    let mut out = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year(),
        t.month(),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    );
    if !date_only {
        if t.nanoseconds() > 0 {
            let fraction = format!(".{:09}", t.nanoseconds());
            out.push_str(fraction.trim_end_matches('0'));
        }
        // The client only gives the instant, not the time zone it was written in.
        if t.is_utc() {
            out.push_str(" +00:00");
        }
    }
    out
}

fn double(d: f64) -> String {
    float_text(d.to_string(), format!("{d:e}"), d.abs())
}

fn vector(v: &Vector) -> String {
    let join = |parts: Vec<String>| format!("[{}]", parts.join(","));
    let values = |data: &VectorData| match data {
        VectorData::Float32(l) => join(l.iter().map(f32::to_string).collect()),
        VectorData::Float64(l) => join(l.iter().map(f64::to_string).collect()),
        VectorData::Int8(l) => join(l.iter().map(i8::to_string).collect()),
        VectorData::Binary(l) => join(l.iter().map(u8::to_string).collect()),
    };
    match v {
        Vector::Dense(data) => values(data),
        // Dimensions, positions and values, as Oracle writes it.
        Vector::Sparse(s) => {
            let at = join(s.indices().iter().map(usize::to_string).collect());
            format!("[{},{at},{}]", s.num_dimensions(), values(s.values()))
        }
    }
}

fn json(value: &JsonValue) -> String {
    let text = |s: String| serde_json::Value::from(s).to_string();
    match value {
        JsonValue::Null => "null".to_owned(),
        JsonValue::Boolean(b) => b.to_string(),
        // Number without rounding.
        JsonValue::Number(n) => n.to_string(),
        JsonValue::BinaryDouble(d) if d.is_finite() => double(*d),
        JsonValue::BinaryFloat(f) if f.is_finite() => f.to_string(),
        JsonValue::BinaryDouble(d) => text(d.to_string()),
        JsonValue::BinaryFloat(f) => text(f.to_string()),
        JsonValue::String(s) => text(s.clone()),
        JsonValue::Timestamp(t) => text(t.to_string()),
        JsonValue::IntervalDS(i) => text(i.to_string()),
        JsonValue::IntervalYM(i) => text(i.to_string()),
        JsonValue::JsonId(b) | JsonValue::Raw(b) => text(hex(b)),
        JsonValue::Vector(v) => vector(v),
        JsonValue::JsonArray(l) => {
            let parts: Vec<String> = l.iter().map(json).collect();
            format!("[{}]", parts.join(","))
        }
        JsonValue::JsonObject(o) => {
            // The client does not keep the order of the keys.
            let mut keys: Vec<_> = o.iter().collect();
            keys.sort_by(|a, b| a.0.cmp(b.0));
            let parts: Vec<String> = keys
                .into_iter()
                .map(|(k, v)| format!("{}:{}", text(k.clone()), json(v)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

/// The value as text, by the type of the column: the client only converts to types known upfront.
fn cell(
    row: &oracledb::Row,
    i: usize,
    column: &ResultColumn,
) -> Result<Option<String>, oracledb::Error> {
    let db_type = column.db_type.as_str();
    let base = db_type.split(['(', ' ']).next().unwrap_or("");
    Ok(match base {
        "BINARY_DOUBLE" => row.get::<Option<f64>>(i)?.map(double),
        "BINARY_FLOAT" => row
            .get::<Option<f32>>(i)?
            .map(|f| float_text(f.to_string(), format!("{f:e}"), f64::from(f.abs()))),
        "BOOLEAN" => row.get::<Option<bool>>(i)?.map(|b| b.to_string()),
        "DATE" | "TIMESTAMP" => row
            .get::<Option<OracleTimestamp>>(i)?
            .map(|t| moment(&t, base == "DATE")),
        "INTERVAL" if db_type.contains("YEAR") => row
            .get::<Option<OracleIntervalYM>>(i)?
            .map(|v| v.to_string()),
        "INTERVAL" => row
            .get::<Option<OracleIntervalDS>>(i)?
            .map(|v| v.to_string()),
        "JSON" => row.get::<Option<JsonValue>>(i)?.map(|v| json(&v)),
        "VECTOR" => row.get::<Option<Vector>>(i)?.map(|v| vector(&v)),
        _ if column.kind == CellKind::Binary => row.get::<Option<&[u8]>>(i)?.map(hex),
        // Objects, cursors and files outside the database have no text of their own.
        _ => match row.get::<Option<String>>(i) {
            Ok(v) => v,
            Err(_) => Some(format!("({})", db_type.to_lowercase())),
        },
    })
}

enum Task {
    Run {
        sql: String,
        pure: bool,
        out: mpsc::Sender<Item>,
        token: CancellationToken,
        end: oneshot::Sender<DbResult<()>>,
    },
    Describe {
        sql: String,
        end: oneshot::Sender<DbResult<Vec<ResultColumn>>>,
    },
    Ping(oneshot::Sender<DbResult<()>>),
}

/// The part that lives in the thread.
struct Worker {
    conn: Connection,
    /// The user opened a transaction; without one, each statement is committed.
    manual: bool,
}

impl Worker {
    fn run(
        &mut self,
        sql: &str,
        pure: bool,
        out: &mpsc::Sender<Item>,
        token: &CancellationToken,
    ) -> Result<(), oracledb::Error> {
        let parsed = Parsed::new(sql, Flavor::new(DbDriver::Oracle));
        if parsed.first_is(&["SELECT", "WITH"]) {
            let statement = self
                .conn
                .statement(sql)?
                .fetch_array_size(500)
                .prefetch_rows(100)
                .exclude_from_cache()
                .build()?;
            let mut cursor = statement.query(&[])?;
            let columns: Vec<ResultColumn> = cursor.columns().iter().map(column).collect();
            let mut header = Some(columns.clone());
            for row in &mut cursor {
                let row = row?;
                let mut cells: Row = Vec::with_capacity(columns.len());
                for (i, c) in columns.iter().enumerate() {
                    cells.push(cell(&row, i, c)?);
                }
                let item = match header.take() {
                    Some(c) => Item::First(c, cells),
                    None => Item::Row(cells),
                };
                if token.is_cancelled() || out.blocking_send(item).is_err() {
                    return Ok(());
                }
            }
            // A SELECT ... FOR UPDATE or a remote one opens a transaction.
            if !pure && !self.manual {
                self.conn.commit()?;
            }
            let _ = out.blocking_send(Item::Done(0));
            return Ok(());
        }
        // The locks of a refused statement would otherwise stay until the next one.
        let statement = self.conn.statement(sql);
        let done = statement
            .and_then(|s| s.exclude_from_cache().build())
            .and_then(|mut s| s.execute(&[]));
        if let Some(open) = parsed.transaction_effect() {
            self.manual = open && done.is_ok();
        }
        let affected = match done {
            Ok(d) => d.rows_affected(),
            Err(e) => {
                if !self.manual {
                    let _ = self.conn.rollback();
                }
                return Err(e);
            }
        };
        if !self.manual {
            self.conn.commit()?;
        }
        let _ = out.blocking_send(Item::Done(affected));
        Ok(())
    }

    fn serve(mut self, mut tasks: mpsc::Receiver<Task>) {
        while let Some(task) = tasks.blocking_recv() {
            match task {
                Task::Run {
                    sql,
                    pure,
                    out,
                    token,
                    end,
                } => {
                    let r = self.run(&sql, pure, &out, &token);
                    let r = if token.is_cancelled() && r.is_ok() {
                        Err(Fail::interrupted())
                    } else {
                        r.map_err(|e| failure(&e))
                    };
                    drop(out);
                    let _ = end.send(r);
                }
                Task::Describe { sql, end } => {
                    let columns = self
                        .conn
                        .statement(&sql)
                        .and_then(|s| s.exclude_from_cache().build())
                        .and_then(|s| s.query(&[]))
                        .map(|c| c.columns().iter().map(column).collect())
                        .map_err(|e| failure(&e));
                    let _ = end.send(columns);
                }
                Task::Ping(end) => {
                    let _ = end.send(self.conn.ping().map_err(|e| failure(&e)));
                }
            }
        }
        // Uncommitted changes are undone when the session ends.
        let _ = self.conn.close();
    }
}

struct OracleConn {
    tasks: mpsc::Sender<Task>,
    slot: Slot,
    target: DbTarget,
    session: String,
}

fn gone<T>(_: T) -> Fail {
    Fail::lost("the client stopped")
}

impl OracleConn {
    async fn ask<T>(&self, task: impl FnOnce(oneshot::Sender<DbResult<T>>) -> Task) -> DbResult<T> {
        let (tx, rx) = oneshot::channel();
        self.tasks.send(task(tx)).await.map_err(gone)?;
        rx.await.map_err(gone)?
    }
}

#[async_trait]
impl Conn for OracleConn {
    fn stream<'a>(&'a mut self, sql: &str, pure: bool) -> ItemStream<'a> {
        let token = self.slot.arm();
        let sql = sql.to_owned();
        feed(move |out| async move {
            let (end, mut done) = oneshot::channel();
            let task = Task::Run {
                sql,
                pure,
                out,
                token: token.clone(),
                end,
            };
            self.tasks.send(task).await.map_err(gone)?;
            tokio::select! {
                biased;
                r = &mut done => return r.map_err(gone)?,
                () = token.cancelled() => {}
            }
            // Between two rows the thread sees the token by itself; the server only stops a
            // statement in progress when another session with the privilege asks.
            let ask = cancel(self.target.clone(), self.session.clone());
            let stopped = async {
                let quick = tokio::time::timeout(Duration::from_millis(300), &mut done).await;
                if let Ok(r) = quick {
                    return Some(r);
                }
                if !ask.await {
                    return None;
                }
                tokio::time::timeout(CANCEL_TIMEOUT, &mut done).await.ok()
            };
            match stopped.await {
                Some(r) => r.map_err(gone)?,
                None => {
                    let mut f = Fail::lost("cancelled");
                    f.interrupted = true;
                    Err(f)
                }
            }
        })
    }

    async fn describe(&mut self, sql: &str) -> DbResult<Vec<ResultColumn>> {
        let sql = sql.to_owned();
        self.ask(|end| Task::Describe { sql, end }).await
    }

    async fn ping(&mut self) -> DbResult<()> {
        self.ask(Task::Ping).await
    }

    async fn close(self: Box<Self>) {
        // The thread ends the session when there is nobody left to send tasks.
    }
}

/// `ALTER SYSTEM CANCEL SQL`, from Oracle 18 on, needs the ALTER SYSTEM privilege.
async fn cancel(target: DbTarget, session: String) -> bool {
    tokio::task::spawn_blocking(move || {
        let Ok(mut conn) = open(&target) else {
            return false;
        };
        let done = conn
            .execute(&format!("ALTER SYSTEM CANCEL SQL '{session}'"), &[])
            .is_ok();
        let _ = conn.close();
        done
    })
    .await
    .unwrap_or(false)
}

fn open(t: &DbTarget) -> DbResult<Connection> {
    super::tls::no_ca_mode(t)?;
    if t.tls == TlsMode::Required {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "Oracle connections with TLS always verify the certificate; use \"verify full\"",
        )
        .into());
    }
    let secure = t.tls == TlsMode::VerifyFull;
    let name = super::tls_name(t)?;
    if secure && name != t.address {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "Oracle cannot verify the certificate through an SSH tunnel; the tunnel already encrypts",
        )
        .into());
    }
    let service = t.database.as_deref().map(str::trim).unwrap_or("");
    let fits = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_:$#".contains(&b))
    };
    if !fits(service) {
        return Err(Error::invalid("the Oracle service name is required, such as FREEPDB1").into());
    }
    if !fits(&t.address) {
        return Err(Error::invalid("invalid server address").into());
    }
    let host = if t.address.contains(':') {
        format!("[{}]", t.address)
    } else {
        t.address.clone()
    };
    let scheme = if secure { "tcps://" } else { "" };
    let mut config = Config::default()
        .set_connect_string(&format!("{scheme}{host}:{}/{service}", t.port))
        .map_err(|e| failure(&e))?
        .set_credentials(&t.username, t.password.as_ref().map_or("", Secret::expose))
        .set_transport_connect_timeout(Some(Duration::from_secs(15)));
    if let Some(ca) = t.ca_cert_path.as_ref().filter(|_| secure) {
        // The client looks for a file with this name in a folder.
        let dir = tempfile::tempdir().map_err(Error::from)?;
        std::fs::copy(ca, dir.path().join("ewallet.pem")).map_err(Error::from)?;
        config = config.set_wallet_location(dir.path().to_string_lossy());
        return oracledb::connect(config).map_err(|e| failure(&e));
    }
    oracledb::connect(config).map_err(|e| failure(&e))
}

fn plain(value: &str) -> String {
    quote_text(value, Flavor::new(DbDriver::Oracle))
}

#[async_trait]
impl Driver for Oracle {
    fn kind(&self) -> DbDriver {
        DbDriver::Oracle
    }

    async fn connect(&self) -> DbResult<Opened> {
        let target = self.0.clone();
        let (ready, opened) = oneshot::channel();
        let (tasks, inbox) = mpsc::channel(1);
        std::thread::Builder::new()
            .name("portopus-oracle".to_owned())
            .spawn(move || {
                let conn = open(&target).and_then(|conn| {
                    let session = conn.session_id().and_then(|sid| {
                        let serial = conn.serial_num()?;
                        Ok(format!("{sid}, {serial}"))
                    });
                    session.map(|s| (conn, s)).map_err(|e| failure(&e))
                });
                match conn {
                    Ok((conn, session)) => {
                        if ready.send(Ok(session)).is_ok() {
                            let worker = Worker {
                                conn,
                                manual: false,
                            };
                            worker.serve(inbox);
                        }
                    }
                    Err(f) => {
                        let _ = ready.send(Err(f));
                    }
                }
            })
            .map_err(Error::from)?;
        let session = opened.await.map_err(gone)??;
        let slot = Slot::default();
        let mut conn = OracleConn {
            tasks,
            slot: slot.clone(),
            target: self.0.clone(),
            session,
        };
        exec(&mut conn, SESSION).await?;
        Ok(Opened {
            conn: Box::new(conn),
            interrupt: Interrupt::Token(slot),
        })
    }

    async fn flavor(&self, _conn: &mut dyn Conn) -> DbResult<Flavor> {
        Ok(Flavor::new(DbDriver::Oracle))
    }

    async fn version(&self, conn: &mut dyn Conn) -> DbResult<String> {
        // "Oracle Database 23ai Free Release 23.0.0.0.0 - Develop, ...".
        let v = scalar(conn, "SELECT banner FROM v$version WHERE ROWNUM = 1").await?;
        Ok(v.split(" - ").next().unwrap_or(&v).to_owned())
    }

    fn read_only_guard(&self, _in_transaction: bool) -> &'static [&'static str] {
        &["ROLLBACK", "SET TRANSACTION READ ONLY"]
    }

    fn listing_sql(&self, what: Listing, schema: &str, table: &str) -> Option<String> {
        let (s, t) = (plain(schema), plain(table));
        Some(match what {
            // The user's own schema comes first; the ones of the product, last.
            Listing::Schemas => "SELECT username, NULL FROM (SELECT u.username, u.oracle_maintained m FROM all_users u \
                 WHERE u.username = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') OR u.username IN ('SYS', 'SYSTEM') \
                 OR EXISTS (SELECT 1 FROM all_objects o WHERE o.owner = u.username)) \
                 ORDER BY CASE WHEN username = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') THEN 0 ELSE 1 END, m, username"
                .to_owned(),
            Listing::Tables => format!(
                "SELECT t.table_name, c.comments FROM all_tables t LEFT JOIN all_tab_comments c \
                 ON c.owner = t.owner AND c.table_name = t.table_name WHERE t.owner = {s} \
                 AND t.nested = 'NO' AND t.table_name NOT LIKE 'BIN$%' ORDER BY t.table_name"
            ),
            Listing::Views => format!(
                "SELECT view_name, NULL FROM all_views WHERE owner = {s} ORDER BY view_name"
            ),
            Listing::Routines => format!(
                "SELECT object_name, LOWER(object_type) FROM all_objects WHERE owner = {s} \
                 AND object_type IN ('PROCEDURE', 'FUNCTION', 'PACKAGE') ORDER BY object_name"
            ),
            Listing::Columns => format!(
                "SELECT column_name, data_type || CASE \
                 WHEN data_type IN ('VARCHAR2', 'CHAR', 'NVARCHAR2', 'NCHAR') THEN '(' || char_length || ')' \
                 WHEN data_type = 'RAW' THEN '(' || data_length || ')' \
                 WHEN data_type = 'NUMBER' AND data_precision IS NOT NULL THEN '(' || data_precision || \
                 CASE WHEN data_scale > 0 THEN ',' || data_scale END || ')' END \
                 || CASE WHEN nullable = 'N' THEN ' NOT NULL' END FROM all_tab_cols \
                 WHERE owner = {s} AND table_name = {t} AND hidden_column = 'NO' ORDER BY column_id"
            ),
            Listing::Indexes => format!(
                "SELECT i.index_name, CASE WHEN i.uniqueness = 'UNIQUE' THEN 'UNIQUE ' END || '(' || \
                 (SELECT LISTAGG(c.column_name, ', ') WITHIN GROUP (ORDER BY c.column_position) \
                 FROM all_ind_columns c WHERE c.index_owner = i.owner AND c.index_name = i.index_name) || ')' \
                 FROM all_indexes i WHERE i.table_owner = {s} AND i.table_name = {t} ORDER BY i.index_name"
            ),
            Listing::Keys => format!(
                "SELECT k.constraint_name, DECODE(k.constraint_type, 'P', 'PRIMARY KEY', 'U', 'UNIQUE', \
                 'FOREIGN KEY') || ' (' || (SELECT LISTAGG(c.column_name, ', ') WITHIN GROUP (ORDER BY c.position) \
                 FROM all_cons_columns c WHERE c.owner = k.owner AND c.constraint_name = k.constraint_name) || ')' \
                 || CASE WHEN r.table_name IS NOT NULL THEN ' -> ' || r.table_name END \
                 FROM all_constraints k LEFT JOIN all_constraints r \
                 ON r.owner = k.r_owner AND r.constraint_name = k.r_constraint_name \
                 WHERE k.owner = {s} AND k.table_name = {t} AND k.constraint_type IN ('P', 'U', 'R') \
                 ORDER BY DECODE(k.constraint_type, 'P', 0, 'U', 1, 2), k.constraint_name"
            ),
        })
    }

    fn completion_sql(&self) -> &'static str {
        "SELECT owner, table_name, column_name FROM all_tab_cols \
         WHERE owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') AND hidden_column = 'NO' \
         AND table_name NOT LIKE 'BIN$%' ORDER BY owner, table_name, column_id"
    }

    async fn ddl(&self, conn: &mut dyn Conn, schema: Option<&str>, name: &str) -> DbResult<String> {
        let owner = match schema {
            Some(s) => plain(s),
            None => "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')".to_owned(),
        };
        let name = plain(name);
        let found = rows(
            conn,
            &format!(
                "SELECT object_type FROM all_objects WHERE owner = {owner} AND object_name = {name} \
                 AND object_type IN ('TABLE', 'VIEW', 'MATERIALIZED VIEW') ORDER BY object_type"
            ),
        )
        .await?;
        let kind = found.first().map_or("TABLE", |r| super::cell(r, 0));
        let kind = plain(&kind.replace(' ', "_"));
        // Without storage details, the statement runs in another database.
        exec(
            conn,
            "BEGIN DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'SEGMENT_ATTRIBUTES', FALSE); \
             DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'SQLTERMINATOR', TRUE); END;",
        )
        .await?;
        let sql = scalar(
            conn,
            &format!("SELECT DBMS_METADATA.GET_DDL({kind}, {name}, {owner}) FROM dual"),
        )
        .await?;
        Ok(sql.trim().to_owned())
    }

    async fn table_info(
        &self,
        conn: &mut dyn Conn,
        table: &[String],
    ) -> DbResult<Option<TableInfo>> {
        let (owner, name) = match table {
            [t] => (
                "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')".to_owned(),
                plain(t),
            ),
            [s, t] => (plain(s), plain(t)),
            _ => return Ok(None),
        };
        let sql = format!(
            "SELECT 'T', owner, table_name, '1', '0', '0' FROM all_tables \
             WHERE owner = {owner} AND table_name = {name} \
             UNION ALL SELECT 'C', column_name, data_type, '', '', TO_CHAR(column_id) FROM all_tab_cols \
             WHERE owner = {owner} AND table_name = {name} AND hidden_column = 'NO' \
             UNION ALL SELECT 'K', k.constraint_name, c.column_name, DECODE(t.nullable, 'N', '1', '0'), \
             DECODE(k.constraint_type, 'P', '1', '0'), TO_CHAR(c.position) FROM all_constraints k \
             JOIN all_cons_columns c ON c.owner = k.owner AND c.constraint_name = k.constraint_name \
             JOIN all_tab_cols t ON t.owner = k.owner AND t.table_name = k.table_name AND t.column_name = c.column_name \
             WHERE k.owner = {owner} AND k.table_name = {name} AND k.constraint_type IN ('P', 'U') \
             AND k.status = 'ENABLED'"
        );
        Ok(super::table_from_rows(
            &rows(conn, &sql).await?,
            DbDriver::Oracle,
        ))
    }

    fn explain(
        &self,
        sql: &str,
        analyze: bool,
        _pure: bool,
        _version: &str,
    ) -> Result<ExplainPlan, Error> {
        if analyze {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "only the estimated plan is available for Oracle",
            ));
        }
        Ok(ExplainPlan {
            // PLAN_TABLE is temporary: the plan only exists for this session.
            before: vec![format!("EXPLAIN PLAN FOR {sql}")],
            sql: "SELECT plan_table_output FROM TABLE(DBMS_XPLAN.DISPLAY())".to_owned(),
            ..ExplainPlan::default()
        })
    }
}
