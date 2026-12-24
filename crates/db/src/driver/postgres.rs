use super::{
    Conn, Driver, ExplainPlan, Interrupt, Item, ItemStream, Listing, Opened, TableInfo, cell, exec,
    rows, scalar,
};
use crate::dialect::{hex, qualified, quote_ident, quote_text};
use crate::error::DbResult;
use crate::lexer::Flavor;
use async_trait::async_trait;
use futures::StreamExt;
use hostdeck_core::db::{CellKind, DbTarget, ResultColumn, Row};
use hostdeck_core::model::{DbDriver, TlsMode};
use hostdeck_core::{Error, ErrorCode, Secret};
use sqlx::postgres::{PgColumn, PgConnectOptions, PgConnection, PgRow, PgSslMode};
use sqlx::{
    AssertSqlSafe, Column, ConnectOptions, Connection, Either, Executor, Row as _, SqlSafeStr,
    Statement, TypeInfo, ValueRef,
};
use std::fmt::Write as _;
use std::net::IpAddr;

pub(crate) struct Postgres(pub DbTarget);

/// Type the driver only knows by OID, until `resolve_types`.
const UNRESOLVED: &str = "oid:";

fn kind_of(name: &str) -> CellKind {
    match name.to_ascii_lowercase().as_str() {
        "int2" | "int4" | "int8" | "oid" => CellKind::Integer,
        "numeric" => CellKind::Decimal,
        "float4" | "float8" => CellKind::Float,
        "bool" => CellKind::Boolean,
        "date" | "time" | "timetz" | "timestamp" | "timestamptz" => CellKind::DateTime,
        "json" | "jsonb" => CellKind::Json,
        "bytea" => CellKind::Binary,
        "text" | "varchar" | "bpchar" | "char" | "\"char\"" | "name" | "citext" => CellKind::Text,
        _ => CellKind::Other,
    }
}

fn column(c: &PgColumn) -> ResultColumn {
    let name = c.type_info().name();
    let (db_type, kind) = match (name, c.type_info().oid()) {
        ("?", Some(oid)) => (format!("{UNRESOLVED}{}", oid.0), CellKind::Other),
        _ => (name.to_owned(), kind_of(name)),
    };
    ResultColumn {
        name: c.name().to_owned(),
        db_type,
        kind,
    }
}

/// `bytea` as text: `\x..` or, with `bytea_output = escape`, the old format.
fn bytea(raw: &[u8]) -> String {
    if let Some(digits) = raw.strip_prefix(b"\\x") {
        return format!("0x{}", super::text(digits).to_ascii_uppercase());
    }
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while let Some(b) = raw.get(i) {
        let octal = raw.get(i + 1..i + 4).filter(|_| *b == b'\\').and_then(|d| {
            d.iter().try_fold(0u32, |n, c| {
                matches!(c, b'0'..=b'7').then(|| n * 8 + u32::from(c - b'0'))
            })
        });
        match octal.and_then(|n| u8::try_from(n).ok()) {
            Some(n) => {
                out.push(n);
                i += 4;
            }
            None => {
                out.push(*b);
                i += if *b == b'\\' { 2 } else { 1 };
            }
        }
    }
    hex(&out)
}

fn read_row(row: &PgRow, binary: &[bool]) -> DbResult<Row> {
    binary
        .iter()
        .enumerate()
        .map(|(i, binary)| {
            let raw = row.try_get_raw(i)?;
            if raw.is_null() {
                return Ok(None);
            }
            let bytes = raw.as_bytes().unwrap_or_default();
            Ok(Some(if *binary {
                bytea(bytes)
            } else {
                super::text(bytes)
            }))
        })
        .collect()
}

struct PgConn(PgConnection);

#[async_trait]
impl Conn for PgConn {
    // The simple protocol returns every value as the server's text.
    fn stream<'a>(&'a mut self, sql: &str, _pure: bool) -> ItemStream<'a> {
        let mut header: Option<Vec<bool>> = None;
        (&mut self.0)
            .fetch_many(sqlx::raw_sql(AssertSqlSafe(sql.to_owned())))
            .map(move |item| match item? {
                Either::Left(done) => {
                    header = None;
                    Ok(Item::Done(done.rows_affected()))
                }
                Either::Right(row) => match &header {
                    Some(binary) => Ok(Item::Row(read_row(&row, binary)?)),
                    None => {
                        let columns: Vec<_> = row.columns().iter().map(column).collect();
                        let binary: Vec<_> =
                            columns.iter().map(|c| c.kind == CellKind::Binary).collect();
                        let first = read_row(&row, &binary)?;
                        header = Some(binary);
                        Ok(Item::First(columns, first))
                    }
                },
            })
            .boxed()
    }

    async fn describe(&mut self, sql: &str) -> DbResult<Vec<ResultColumn>> {
        let s = (&mut self.0)
            .prepare(AssertSqlSafe(sql.to_owned()).into_sql_str())
            .await?;
        Ok(s.columns().iter().map(column).collect())
    }

    async fn ping(&mut self) -> DbResult<()> {
        Ok(self.0.ping().await?)
    }

    async fn close(self: Box<Self>) {
        let _ = self.0.close().await;
    }
}

fn plain(value: &str) -> String {
    quote_text(value, Flavor::new(DbDriver::Postgres))
}

async fn resolve_address(target: &DbTarget) -> DbResult<IpAddr> {
    if let Ok(ip) = target.address.parse() {
        return Ok(ip);
    }
    let found = tokio::net::lookup_host((target.address.as_str(), target.port))
        .await
        .map_err(Error::from)?
        .next();
    found.map(|a| a.ip()).ok_or_else(|| {
        Error::new(
            ErrorCode::Network,
            format!("could not resolve \"{}\"", target.address),
        )
        .into()
    })
}

#[async_trait]
impl Driver for Postgres {
    fn kind(&self) -> DbDriver {
        DbDriver::Postgres
    }

    async fn connect(&self) -> DbResult<Opened> {
        let t = &self.0;
        let name = super::tls_name(t)?;
        // The options start from the environment's PG* variables; everything that matters is
        // overwritten.
        let mut o = PgConnectOptions::new_without_pgpass()
            .host(name)
            .port(t.port)
            .username(&t.username)
            .password(t.password.as_ref().map_or("", Secret::expose))
            .database(
                t.database
                    .as_deref()
                    .filter(|d| !d.is_empty())
                    .unwrap_or(&t.username),
            )
            .ssl_mode(match t.tls {
                TlsMode::Disabled => PgSslMode::Disable,
                TlsMode::Preferred => PgSslMode::Prefer,
                TlsMode::Required => PgSslMode::Require,
                TlsMode::VerifyCa => PgSslMode::VerifyCa,
                TlsMode::VerifyFull => PgSslMode::VerifyFull,
            })
            .application_name("Hostdeck")
            // 3 is the maximum accepted by all versions; from 12 on it only has to be positive.
            .extra_float_digits(3)
            .statement_cache_capacity(0)
            .disable_statement_logging();
        if name != t.address {
            o = o.hostaddr(resolve_address(t).await?);
        }
        if let Some(ca) = &t.ca_cert_path {
            o = o.ssl_root_cert(ca);
        }
        let mut conn = PgConn(o.connect().await?);
        if t.read_only {
            exec(&mut conn, "SET default_transaction_read_only = on").await?;
        }
        let pid = scalar(&mut conn, "SELECT pg_backend_pid()").await?;
        Ok(Opened {
            conn: Box::new(conn),
            interrupt: Interrupt::Sql(format!("SELECT pg_cancel_backend({pid})")),
        })
    }

    async fn flavor(&self, conn: &mut dyn Conn) -> DbResult<Flavor> {
        let conforming = scalar(conn, "SHOW standard_conforming_strings").await?;
        Ok(Flavor {
            backslash: conforming == "off",
            ..Flavor::new(DbDriver::Postgres)
        })
    }

    async fn version(&self, conn: &mut dyn Conn) -> DbResult<String> {
        Ok(format!(
            "PostgreSQL {}",
            scalar(conn, "SHOW server_version").await?
        ))
    }

    fn read_only_guard(&self, in_transaction: bool) -> &'static [&'static str] {
        if in_transaction {
            &[
                "SET TRANSACTION READ ONLY",
                "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY",
            ]
        } else {
            &["SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY"]
        }
    }

    fn listing_sql(&self, what: Listing, schema: &str, table: &str) -> Option<String> {
        let s = plain(schema);
        let class = plain(&qualified(Some(schema), table, DbDriver::Postgres));
        let relations = |kinds: &str| {
            format!(
                "SELECT c.relname, obj_description(c.oid, 'pg_class') FROM pg_catalog.pg_class c \
                 JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = {s} AND c.relkind IN ({kinds}) ORDER BY c.relname"
            )
        };
        Some(match what {
            Listing::Schemas => "SELECT nspname, NULL FROM pg_catalog.pg_namespace \
                 WHERE nspname !~ '^pg_(toast|temp_)' \
                 ORDER BY nspname IN ('pg_catalog', 'information_schema'), nspname <> 'public', nspname"
                .into(),
            Listing::Tables => relations("'r', 'p', 'f'"),
            Listing::Views => relations("'v', 'm'"),
            // prokind only exists from version 11 on.
            Listing::Routines => format!(
                "SELECT p.proname || '(' || pg_get_function_identity_arguments(p.oid) || ')', \
                 COALESCE(pg_get_function_result(p.oid), 'procedure') FROM pg_catalog.pg_proc p \
                 JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace \
                 WHERE n.nspname = {s} ORDER BY 1"
            ),
            Listing::Columns => format!(
                "SELECT a.attname, format_type(a.atttypid, a.atttypmod) || CASE WHEN a.attnotnull THEN ' NOT NULL' \
                 ELSE '' END FROM pg_catalog.pg_attribute a WHERE a.attrelid = to_regclass({class}) \
                 AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum"
            ),
            Listing::Indexes => format!(
                "SELECT c.relname, regexp_replace(pg_get_indexdef(i.indexrelid), '^CREATE (UNIQUE )?INDEX .* USING ', \
                 '\\1') FROM pg_catalog.pg_index i JOIN pg_catalog.pg_class c ON c.oid = i.indexrelid \
                 WHERE i.indrelid = to_regclass({class}) ORDER BY NOT i.indisprimary, c.relname"
            ),
            Listing::Keys => format!(
                "SELECT conname, pg_get_constraintdef(oid) FROM pg_catalog.pg_constraint \
                 WHERE conrelid = to_regclass({class}) AND contype IN ('p', 'u', 'f', 'c', 'x') \
                 ORDER BY contype <> 'p', contype, conname"
            ),
        })
    }

    fn completion_sql(&self) -> &'static str {
        "SELECT n.nspname, c.relname, a.attname FROM pg_catalog.pg_class c \
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
         WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND n.nspname !~ '^pg_' AND n.nspname <> 'information_schema' \
         ORDER BY n.nspname, c.relname, a.attnum"
    }

    async fn ddl(&self, conn: &mut dyn Conn, schema: Option<&str>, name: &str) -> DbResult<String> {
        let regclass = plain(&qualified(schema, name, DbDriver::Postgres));
        let head = rows(
            conn,
            &format!(
                "SELECT c.oid, n.nspname, c.relkind, c.relpersistence, obj_description(c.oid, 'pg_class'), \
                 CASE WHEN c.relkind IN ('v', 'm') THEN pg_get_viewdef(c.oid, true) END, \
                 CASE WHEN c.relkind = 'p' THEN pg_get_partkeydef(c.oid) END, \
                 CASE WHEN c.relispartition THEN pg_get_expr(c.relpartbound, c.oid) END, \
                 (SELECT string_agg(inhparent::regclass::text, ', ' ORDER BY inhseqno) \
                 FROM pg_catalog.pg_inherits WHERE inhrelid = c.oid), \
                 (SELECT s.srvname FROM pg_catalog.pg_foreign_table f JOIN pg_catalog.pg_foreign_server s \
                 ON s.oid = f.ftserver WHERE f.ftrelid = c.oid) \
                 FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                 WHERE c.oid = to_regclass({regclass})"
            ),
        )
        .await?;
        let Some(head) = head.first() else {
            return Err(Error::not_found(name).into());
        };
        let oid = cell(head, 0).to_owned();
        let table = qualified(Some(cell(head, 1)), name, DbDriver::Postgres);
        let kind = cell(head, 2);
        let mut out = String::new();
        if matches!(kind, "v" | "m") {
            let word = if kind == "m" {
                "MATERIALIZED VIEW"
            } else {
                "VIEW"
            };
            let _ = writeln!(
                out,
                "CREATE {word} {table} AS\n{}",
                cell(head, 5).trim_end()
            );
        } else {
            let columns = rows(
                conn,
                &format!(
                    "SELECT a.attname, format_type(a.atttypid, a.atttypmod), a.attnotnull, \
                     pg_get_expr(d.adbin, d.adrelid), a.attidentity, a.attgenerated, \
                     CASE WHEN a.attcollation <> t.typcollation THEN a.attcollation::regcollation::text END, \
                     CASE WHEN a.attnotnull AND EXISTS (SELECT 1 FROM pg_catalog.pg_depend o \
                     JOIN pg_catalog.pg_class q ON q.oid = o.objid AND q.relkind = 'S' \
                     JOIN pg_catalog.pg_depend u ON u.classid = 'pg_catalog.pg_attrdef'::regclass AND u.objid = d.oid \
                     AND u.refobjid = q.oid WHERE o.classid = 'pg_catalog.pg_class'::regclass AND o.refobjid = a.attrelid \
                     AND o.refobjsubid = a.attnum AND o.deptype = 'a') \
                     THEN CASE a.atttypid WHEN 21 THEN 'smallserial' WHEN 23 THEN 'serial' WHEN 20 THEN 'bigserial' END END \
                     FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_type t ON t.oid = a.atttypid \
                     LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
                     WHERE a.attrelid = {oid} AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum"
                ),
            )
            .await?;
            // The catalog's NOT NULLs (18+) already come with the column.
            let constraints = rows(
                conn,
                &format!(
                    "SELECT conname, pg_get_constraintdef(oid) FROM pg_catalog.pg_constraint WHERE conrelid = {oid} \
                     AND contype IN ('p', 'u', 'f', 'c', 'x') AND conislocal ORDER BY contype <> 'p', conname"
                ),
            )
            .await?;
            let mut lines: Vec<String> = columns
                .iter()
                .map(|c| {
                    // The column's own sequence does not exist outside it: only `serial` recreates
                    // it.
                    if !cell(c, 7).is_empty() {
                        return format!(
                            "    {} {}",
                            quote_ident(cell(c, 0), DbDriver::Postgres),
                            cell(c, 7)
                        );
                    }
                    let mut l = format!(
                        "    {} {}",
                        quote_ident(cell(c, 0), DbDriver::Postgres),
                        cell(c, 1)
                    );
                    if !cell(c, 6).is_empty() {
                        let _ = write!(l, " COLLATE {}", cell(c, 6));
                    }
                    match (cell(c, 4), cell(c, 5), cell(c, 3)) {
                        ("a", _, _) => l.push_str(" GENERATED ALWAYS AS IDENTITY"),
                        ("d", _, _) => l.push_str(" GENERATED BY DEFAULT AS IDENTITY"),
                        (_, "s", e) => {
                            let _ = write!(l, " GENERATED ALWAYS AS ({e}) STORED");
                        }
                        (_, "v", e) => {
                            let _ = write!(l, " GENERATED ALWAYS AS ({e}) VIRTUAL");
                        }
                        (_, _, "") => {}
                        (_, _, e) => {
                            let _ = write!(l, " DEFAULT {e}");
                        }
                    }
                    if cell(c, 2) == "t" {
                        l.push_str(" NOT NULL");
                    }
                    l
                })
                .collect();
            lines.extend(constraints.iter().map(|c| {
                format!(
                    "    CONSTRAINT {} {}",
                    quote_ident(cell(c, 0), DbDriver::Postgres),
                    cell(c, 1)
                )
            }));
            let word = match (kind, cell(head, 3)) {
                ("f", _) => "FOREIGN TABLE",
                (_, "u") => "UNLOGGED TABLE",
                (_, "t") => "TEMPORARY TABLE",
                _ => "TABLE",
            };
            let _ = write!(out, "CREATE {word} {table} (\n{}\n)", lines.join(",\n"));
            match (cell(head, 7), cell(head, 8)) {
                (_, "") => {}
                // A partition repeats the parent's columns; the relation is noted in a statement of
                // its own.
                (bound, parent) if !bound.is_empty() => {
                    let _ = write!(
                        out,
                        ";\nALTER TABLE {parent} ATTACH PARTITION {table} {bound}"
                    );
                }
                (_, parents) => {
                    let _ = write!(out, "\nINHERITS ({parents})");
                }
            }
            if !cell(head, 6).is_empty() {
                let _ = write!(out, "\nPARTITION BY {}", cell(head, 6));
            }
            if !cell(head, 9).is_empty() {
                let _ = write!(
                    out,
                    "\nSERVER {}",
                    quote_ident(cell(head, 9), DbDriver::Postgres)
                );
            }
            out.push_str(";\n");
        }
        let extras = rows(
            conn,
            &format!(
                "SELECT pg_get_indexdef(i.indexrelid) FROM pg_catalog.pg_index i WHERE i.indrelid = {oid} AND NOT EXISTS \
                 (SELECT 1 FROM pg_catalog.pg_constraint k WHERE k.conindid = i.indexrelid AND k.conrelid = {oid}) \
                 UNION ALL SELECT pg_get_triggerdef(oid) FROM pg_catalog.pg_trigger WHERE tgrelid = {oid} AND NOT tgisinternal"
            ),
        )
        .await?;
        for e in &extras {
            let _ = writeln!(out, "\n{};", cell(e, 0));
        }
        let comments = rows(
            conn,
            &format!(
                "SELECT a.attname, col_description(a.attrelid, a.attnum) FROM pg_catalog.pg_attribute a \
                 WHERE a.attrelid = {oid} AND a.attnum > 0 AND col_description(a.attrelid, a.attnum) IS NOT NULL \
                 ORDER BY a.attnum"
            ),
        )
        .await?;
        if !cell(head, 4).is_empty() {
            let word = match kind {
                "v" => "VIEW",
                "m" => "MATERIALIZED VIEW",
                "f" => "FOREIGN TABLE",
                _ => "TABLE",
            };
            let _ = writeln!(
                out,
                "\nCOMMENT ON {word} {table} IS {};",
                plain(cell(head, 4))
            );
        }
        for c in &comments {
            let column = quote_ident(cell(c, 0), DbDriver::Postgres);
            let _ = writeln!(
                out,
                "\nCOMMENT ON COLUMN {table}.{column} IS {};",
                plain(cell(c, 1))
            );
        }
        Ok(out.trim_end().to_owned())
    }

    async fn table_info(
        &self,
        conn: &mut dyn Conn,
        table: &[String],
    ) -> DbResult<Option<TableInfo>> {
        let name = match table {
            [t] => quote_ident(t, DbDriver::Postgres),
            [s, t] => qualified(Some(s), t, DbDriver::Postgres),
            _ => return Ok(None),
        };
        // Domains use the base type, which is what defines the value's format.
        let sql = format!(
            "WITH r AS (SELECT to_regclass({})::oid AS oid) \
             SELECT 'T', n.nspname::text, c.relname::text, '1', '', '0' FROM r \
             JOIN pg_catalog.pg_class c ON c.oid = r.oid JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
             WHERE c.relkind IN ('r', 'p') \
             UNION ALL SELECT 'C', a.attname::text, format_type(COALESCE(NULLIF(t.typbasetype, 0), t.oid), NULL), '', '', \
             a.attnum::text FROM r JOIN pg_catalog.pg_attribute a ON a.attrelid = r.oid \
             JOIN pg_catalog.pg_type t ON t.oid = a.atttypid WHERE a.attnum > 0 AND NOT a.attisdropped \
             UNION ALL SELECT 'K', i.indexrelid::text, a.attname::text, CASE WHEN a.attnotnull THEN '1' ELSE '0' END, \
             CASE WHEN i.indisprimary THEN '1' ELSE '0' END, k.ord::text FROM r \
             JOIN pg_catalog.pg_index i ON i.indrelid = r.oid \
             CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord) \
             JOIN pg_catalog.pg_attribute a ON a.attrelid = r.oid AND a.attnum = k.attnum \
             WHERE i.indisunique AND i.indisvalid AND i.indimmediate AND i.indpred IS NULL AND i.indexprs IS NULL \
             AND k.ord <= COALESCE((to_jsonb(i) ->> 'indnkeyatts')::int, i.indnatts)",
            plain(&name)
        );
        Ok(super::table_from_rows(
            &rows(conn, &sql).await?,
            DbDriver::Postgres,
        ))
    }

    fn explain(
        &self,
        sql: &str,
        analyze: bool,
        _pure: bool,
        _version: &str,
    ) -> Result<ExplainPlan, Error> {
        let options = if analyze {
            "(ANALYZE, BUFFERS, VERBOSE)"
        } else {
            "(VERBOSE)"
        };
        Ok(ExplainPlan {
            sql: format!("EXPLAIN {options} {sql}"),
            executes: analyze,
            ..ExplainPlan::default()
        })
    }

    async fn resolve_types(
        &self,
        conn: &mut dyn Conn,
        columns: &mut [ResultColumn],
    ) -> DbResult<()> {
        let oids: Vec<&str> = columns
            .iter()
            .filter_map(|c| c.db_type.strip_prefix(UNRESOLVED))
            .collect();
        if oids.is_empty() {
            return Ok(());
        }
        let found = rows(
            conn,
            &format!(
                "SELECT oid, format_type(oid, NULL) FROM pg_catalog.pg_type WHERE oid IN ({})",
                oids.join(", ")
            ),
        )
        .await?;
        for c in columns {
            if let Some(oid) = c.db_type.strip_prefix(UNRESOLVED)
                && let Some(r) = found.iter().find(|r| cell(r, 0) == oid)
            {
                c.db_type = cell(r, 1).to_owned();
                c.kind = kind_of(&c.db_type);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytea_formats() {
        assert_eq!(bytea(b"\\x00ff"), "0x00FF");
        assert_eq!(bytea(b"\\x"), "0x");
        assert_eq!(bytea(b"a\\\\b\\000\\377"), "0x615C6200FF");
        assert_eq!(bytea(b""), "0x");
    }
}
