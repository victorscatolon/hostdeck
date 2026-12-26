use super::{
    ColumnInfo, Conn, Driver, ExplainPlan, Interrupt, Item, ItemStream, Listing, Opened, TableInfo,
    cell, exec, rows, scalar,
};
use crate::dialect::{class_of, float_text, hex, quote_ident, quote_text};
use crate::error::DbResult;
use crate::lexer::Flavor;
use async_trait::async_trait;
use futures::StreamExt;
use portopus_core::db::{CellKind, DbTarget, ResultColumn, Row};
use portopus_core::model::DbDriver;
use portopus_core::{Error, ErrorCode};
use sqlx::sqlite::{
    SqliteColumn, SqliteConnectOptions, SqliteConnection, SqliteRow, SqliteValueRef,
};
use sqlx::{
    AssertSqlSafe, Column, ConnectOptions, Connection, Decode, Either, Executor, Row as _,
    SqlSafeStr, Statement, TypeInfo, ValueRef,
};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub(crate) struct Sqlite(pub DbTarget);

fn column(c: &SqliteColumn, first: Option<&SqliteRow>) -> ResultColumn {
    let mut name = c.type_info().name().to_owned();
    // An expression has no declared type: that of the first row is used.
    if name == "NULL"
        && let Some(raw) = first.and_then(|r| r.try_get_raw(c.ordinal()).ok())
    {
        name = raw.type_info().name().to_owned();
    }
    let kind = match name.as_str() {
        "INTEGER" => CellKind::Integer,
        "REAL" => CellKind::Float,
        "NUMERIC" => CellKind::Decimal,
        "BOOLEAN" => CellKind::Boolean,
        "DATE" | "TIME" | "DATETIME" => CellKind::DateTime,
        "BLOB" => CellKind::Binary,
        "TEXT" => CellKind::Text,
        _ => CellKind::Other,
    };
    ResultColumn {
        name: c.name().to_owned(),
        db_type: name,
        kind,
    }
}

fn real(v: f64) -> String {
    if v.is_infinite() {
        return if v > 0.0 { "Inf".into() } else { "-Inf".into() };
    }
    let mut t = float_text(v.to_string(), format!("{v:e}"), v.abs());
    // Like SQLite itself, to tell it from an INTEGER.
    if !t.contains(['.', 'e']) {
        t.push_str(".0");
    }
    t
}

/// The type belongs to each value, not to the column.
fn read(raw: SqliteValueRef<'_>) -> Option<String> {
    // On a NULL, `type_info` returns the declared type and reading it would give 0 or empty.
    if raw.is_null() {
        return None;
    }
    let ty = raw.type_info().name().to_owned();
    match ty.as_str() {
        "INTEGER" => <i64 as Decode<sqlx::Sqlite>>::decode(raw)
            .ok()
            .map(|n| n.to_string()),
        "REAL" => <f64 as Decode<sqlx::Sqlite>>::decode(raw).ok().map(real),
        "BLOB" => <&[u8] as Decode<sqlx::Sqlite>>::decode(raw).ok().map(hex),
        _ => <&[u8] as Decode<sqlx::Sqlite>>::decode(raw)
            .ok()
            .map(super::text),
    }
}

fn read_row(row: &SqliteRow) -> DbResult<Row> {
    (0..row.len())
        .map(|i| Ok(read(row.try_get_raw(i)?)))
        .collect()
}

struct SqliteConn {
    conn: SqliteConnection,
    interrupted: Arc<AtomicBool>,
}

#[async_trait]
impl Conn for SqliteConn {
    fn stream<'a>(&'a mut self, sql: &str, _pure: bool) -> ItemStream<'a> {
        self.interrupted.store(false, Ordering::SeqCst);
        let mut fresh = true;
        (&mut self.conn)
            .fetch_many(sqlx::raw_sql(AssertSqlSafe(sql.to_owned())))
            .map(move |item| match item? {
                Either::Left(done) => {
                    fresh = true;
                    Ok(Item::Done(done.rows_affected()))
                }
                Either::Right(row) if fresh => {
                    fresh = false;
                    let columns = row
                        .columns()
                        .iter()
                        .map(|c| column(c, Some(&row)))
                        .collect();
                    Ok(Item::First(columns, read_row(&row)?))
                }
                Either::Right(row) => Ok(Item::Row(read_row(&row)?)),
            })
            .boxed()
    }

    async fn describe(&mut self, sql: &str) -> DbResult<Vec<ResultColumn>> {
        let s = (&mut self.conn)
            .prepare(AssertSqlSafe(sql.to_owned()).into_sql_str())
            .await?;
        Ok(s.columns().iter().map(|c| column(c, None)).collect())
    }

    async fn ping(&mut self) -> DbResult<()> {
        Ok(self.conn.ping().await?)
    }

    async fn close(self: Box<Self>) {
        let _ = self.conn.close().await;
    }
}

fn plain(value: &str) -> String {
    quote_text(value, Flavor::new(DbDriver::Sqlite))
}

/// Opens an existing file; also used by the dump.
pub(crate) async fn open(path: &Path, read_only: bool) -> DbResult<Opened> {
    if !path.is_file() {
        return Err(Error::new(
            ErrorCode::NotFound,
            format!("SQLite file not found: {}", path.display()),
        )
        .into());
    }
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .read_only(read_only)
        .busy_timeout(Duration::from_secs(5))
        .statement_cache_capacity(0)
        .row_buffer_size(256)
        .disable_statement_logging();
    let mut conn = options.connect().await?;
    let interrupted = Arc::new(AtomicBool::new(false));
    let flag = interrupted.clone();
    conn.lock_handle()
        .await?
        .set_progress_handler(1000, move || !flag.load(Ordering::Relaxed));
    let mut conn = SqliteConn {
        conn,
        interrupted: interrupted.clone(),
    };
    // A file that is not a database only fails on the first read.
    scalar(&mut conn, "SELECT count(*) FROM sqlite_schema").await?;
    if read_only {
        exec(&mut conn, "PRAGMA query_only = ON").await?;
    }
    Ok(Opened {
        conn: Box::new(conn),
        interrupt: Interrupt::Flag(interrupted),
    })
}

#[async_trait]
impl Driver for Sqlite {
    fn kind(&self) -> DbDriver {
        DbDriver::Sqlite
    }

    async fn connect(&self) -> DbResult<Opened> {
        let path = self.0.file_path.as_deref().filter(|p| !p.is_empty());
        let path = path.ok_or_else(|| Error::invalid("SQLite connection without a file path"))?;
        open(Path::new(path), self.0.read_only).await
    }

    async fn flavor(&self, _conn: &mut dyn Conn) -> DbResult<Flavor> {
        Ok(Flavor::new(DbDriver::Sqlite))
    }

    async fn version(&self, conn: &mut dyn Conn) -> DbResult<String> {
        Ok(format!(
            "SQLite {}",
            scalar(conn, "SELECT sqlite_version()").await?
        ))
    }

    fn read_only_guard(&self, _in_transaction: bool) -> &'static [&'static str] {
        // The file was already opened read-only, which no PRAGMA undoes.
        &["PRAGMA query_only = ON"]
    }

    fn listing_sql(&self, what: Listing, schema: &str, table: &str) -> Option<String> {
        let (s, t) = (plain(schema), plain(table));
        let master = quote_ident(schema, DbDriver::Sqlite);
        Some(match what {
            Listing::Schemas => "SELECT name, file FROM pragma_database_list ORDER BY seq".into(),
            Listing::Tables => format!(
                "SELECT name, NULL FROM {master}.sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' \
                 ESCAPE '\\' ORDER BY name"
            ),
            Listing::Views => format!(
                "SELECT name, NULL FROM {master}.sqlite_schema WHERE type = 'view' ORDER BY name"
            ),
            Listing::Routines => return None,
            Listing::Columns => format!(
                "SELECT name, trim(type || iif(\"notnull\", ' NOT NULL', '') || iif(pk, ' PRIMARY KEY', '')) \
                 FROM pragma_table_xinfo({t}, {s}) WHERE hidden <> 1 ORDER BY cid"
            ),
            Listing::Indexes => format!(
                "SELECT l.name, iif(l.\"unique\", 'UNIQUE ', '') || '(' || (SELECT group_concat(coalesce(i.name, '?'), ', ') \
                 FROM pragma_index_info(l.name, {s}) i) || ')' FROM pragma_index_list({t}, {s}) l ORDER BY l.name"
            ),
            Listing::Keys => format!(
                "SELECT 'PRIMARY KEY', '(' || group_concat(name, ', ') || ')' FROM \
                 (SELECT name FROM pragma_table_info({t}, {s}) WHERE pk > 0 ORDER BY pk) HAVING count(*) > 0 \
                 UNION ALL SELECT 'FOREIGN KEY ' || id, '(' || group_concat(\"from\", ', ') || ') -> ' || \"table\" || \
                 ' (' || group_concat(coalesce(\"to\", '?'), ', ') || ')' FROM pragma_foreign_key_list({t}, {s}) GROUP BY id"
            ),
        })
    }

    fn completion_sql(&self) -> &'static str {
        "SELECT NULL, m.name, c.name FROM sqlite_schema m JOIN pragma_table_xinfo(m.name) c ON c.hidden <> 1 \
         WHERE m.type IN ('table', 'view') AND m.name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY m.name, c.cid"
    }

    async fn ddl(&self, conn: &mut dyn Conn, schema: Option<&str>, name: &str) -> DbResult<String> {
        let schema = quote_ident(schema.unwrap_or("main"), DbDriver::Sqlite);
        let found = rows(
            conn,
            &format!(
                "SELECT sql FROM {schema}.sqlite_schema WHERE tbl_name = {} COLLATE NOCASE AND sql IS NOT NULL \
                 ORDER BY type NOT IN ('table', 'view'), type, name",
                plain(name)
            ),
        )
        .await?;
        if found.is_empty() {
            return Err(Error::not_found(name).into());
        }
        Ok(found
            .iter()
            .map(|r| format!("{};", cell(r, 0)))
            .collect::<Vec<_>>()
            .join("\n\n"))
    }

    async fn table_info(
        &self,
        conn: &mut dyn Conn,
        table: &[String],
    ) -> DbResult<Option<TableInfo>> {
        let (schema, name) = match table {
            [t] => (None, t),
            [s, t] => (Some(s), t),
            _ => return Ok(None),
        };
        let filter = schema.map_or(String::new(), |s| {
            format!(" AND schema = {} COLLATE NOCASE", plain(s))
        });
        // Without a schema, SQLite resolves in the order temp, main and the attached ones.
        let found = rows(
            conn,
            &format!(
                "SELECT schema, name FROM pragma_table_list WHERE name = {} COLLATE NOCASE AND type = 'table'{filter} \
                 ORDER BY schema <> 'temp', schema <> 'main', schema LIMIT 1",
                plain(name)
            ),
        )
        .await?;
        let Some(found) = found.first() else {
            return Ok(None);
        };
        let (s, t) = (plain(cell(found, 0)), plain(cell(found, 1)));
        let columns = rows(
            conn,
            &format!("SELECT name, type, \"notnull\", pk FROM pragma_table_xinfo({t}, {s}) WHERE hidden <> 1 ORDER BY cid"),
        )
        .await?;
        let mut key: Vec<(u32, String)> = columns
            .iter()
            .filter_map(|c| {
                cell(c, 3)
                    .parse()
                    .ok()
                    .filter(|n| *n > 0)
                    .map(|n| (n, cell(c, 0).to_owned()))
            })
            .collect();
        key.sort_unstable();
        let mut key: Vec<String> = key.into_iter().map(|(_, n)| n).collect();
        if key.is_empty() {
            let unique = rows(
                conn,
                &format!(
                    "SELECT l.name, i.name FROM pragma_index_list({t}, {s}) l JOIN pragma_index_info(l.name, {s}) i \
                     WHERE l.\"unique\" AND NOT l.partial ORDER BY l.name, i.seqno"
                ),
            )
            .await?;
            let mut names: Vec<&str> = unique.iter().map(|r| cell(r, 0)).collect();
            names.dedup();
            let required = |c: &str| columns.iter().any(|x| cell(x, 0) == c && cell(x, 2) == "1");
            key = names
                .into_iter()
                .map(|n| {
                    unique
                        .iter()
                        .filter(|r| cell(r, 0) == n)
                        .map(|r| cell(r, 1).to_owned())
                        .collect::<Vec<_>>()
                })
                .find(|parts| parts.iter().all(|p| required(p)))
                .unwrap_or_default();
        }
        Ok(Some(TableInfo {
            schema: Some(cell(found, 0).to_owned()),
            name: cell(found, 1).to_owned(),
            columns: columns
                .iter()
                .map(|c| ColumnInfo {
                    name: cell(c, 0).to_owned(),
                    class: class_of(cell(c, 1), DbDriver::Sqlite),
                })
                .collect(),
            key,
            transactional: true,
        }))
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
                "SQLite does not support EXPLAIN ANALYZE",
            ));
        }
        Ok(ExplainPlan {
            sql: format!("EXPLAIN QUERY PLAN {sql}"),
            executes: false,
            ..ExplainPlan::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reals_round_trip() {
        for v in [
            0.1,
            1.0,
            -2.5,
            1e300,
            5e-324,
            1.0 / 3.0,
            1e15,
            123_456_789.125,
            0.0,
        ] {
            assert_eq!(real(v).parse::<f64>().unwrap(), v);
        }
        assert_eq!(real(1.0), "1.0");
        assert_eq!(real(1e300), "1e300");
        assert_eq!(real(f64::NEG_INFINITY), "-Inf");
    }
}
