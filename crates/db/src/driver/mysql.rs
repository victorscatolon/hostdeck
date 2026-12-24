use super::{
    Conn, Driver, ExplainPlan, Interrupt, Item, ItemStream, Listing, Opened, TableInfo, cell, exec,
    rows, scalar,
};
use crate::dialect::{float_text, hex, qualified, quote_text};
use crate::error::{DbResult, Fail};
use crate::lexer::Flavor;
use async_trait::async_trait;
use futures::{StreamExt, TryStreamExt};
use hostdeck_core::db::{CellKind, DbTarget, ResultColumn, Row};
use hostdeck_core::model::{DbDriver, TlsMode};
use hostdeck_core::{Error, ErrorCode, Secret};
use sqlx::mysql::{
    MySqlArguments, MySqlColumn, MySqlConnectOptions, MySqlConnection, MySqlRow, MySqlSslMode,
};
use sqlx::{
    AssertSqlSafe, Column, ConnectOptions, Connection, Decode, Either, Executor, Row as _,
    SqlSafeStr, Statement, Type, TypeInfo,
};

pub(crate) struct Mysql(pub DbTarget);

/// How to read a column's bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Read {
    Text,
    Hex,
    Bit,
    /// Only in the binary protocol.
    Int {
        signed: bool,
    },
    Float,
    Date,
    Time,
}

fn column(c: &MySqlColumn, binary: bool) -> (ResultColumn, Read) {
    let ty = c.type_info();
    let name = ty.name();
    // The name comes from the BINARY flag, which also marks text with a `_bin` collation.
    let is_text = <str as Type<sqlx::MySql>>::compatible(ty);
    let name = match (name, is_text) {
        ("BINARY", true) => "CHAR",
        ("VARBINARY", true) => "VARCHAR",
        ("TINYBLOB", true) => "TINYTEXT",
        ("BLOB", true) => "TEXT",
        ("MEDIUMBLOB", true) => "MEDIUMTEXT",
        ("LONGBLOB", true) => "LONGTEXT",
        ("CHAR", false) => "BINARY",
        ("VARCHAR", false) => "VARBINARY",
        ("BOOLEAN", _) => "TINYINT(1)",
        (n, _) => n,
    };
    let base = name.split([' ', '(']).next().unwrap_or("");
    let (kind, read) = match base {
        "TINYINT" | "SMALLINT" | "INT" | "MEDIUMINT" | "BIGINT" => (
            CellKind::Integer,
            Read::Int {
                signed: !name.ends_with("UNSIGNED"),
            },
        ),
        "YEAR" => (CellKind::Integer, Read::Int { signed: false }),
        "DECIMAL" => (CellKind::Decimal, Read::Text),
        "FLOAT" | "DOUBLE" => (CellKind::Float, Read::Float),
        "DATE" | "DATETIME" | "TIMESTAMP" => (CellKind::DateTime, Read::Date),
        "TIME" => (CellKind::DateTime, Read::Time),
        "JSON" => (CellKind::Json, Read::Text),
        "BIT" => (CellKind::Other, Read::Bit),
        "BINARY" | "VARBINARY" | "TINYBLOB" | "BLOB" | "MEDIUMBLOB" | "LONGBLOB" | "GEOMETRY"
        | "VECTOR" => (CellKind::Binary, Read::Hex),
        "CHAR" | "VARCHAR" | "TINYTEXT" | "TEXT" | "MEDIUMTEXT" | "LONGTEXT" | "ENUM" | "SET" => {
            (CellKind::Text, Read::Text)
        }
        _ => (CellKind::Other, Read::Text),
    };
    let read = if binary || matches!(read, Read::Hex | Read::Bit) {
        read
    } else {
        Read::Text
    };
    (
        ResultColumn {
            name: c.name().to_owned(),
            db_type: name.to_owned(),
            kind,
        },
        read,
    )
}

fn little_endian(b: &[u8]) -> u64 {
    b.iter()
        .rev()
        .take(8)
        .fold(0, |n, x| (n << 8) | u64::from(*x))
}

fn fraction(micros: u64) -> String {
    if micros == 0 {
        String::new()
    } else {
        format!(".{micros:06}").trim_end_matches('0').to_owned()
    }
}

fn read_cell(b: &[u8], read: Read) -> String {
    let at = |i: usize| u64::from(b.get(i).copied().unwrap_or(0));
    let micros = |i: usize| b.get(i..i + 4).map_or(0, little_endian);
    match read {
        Read::Text => super::text(b),
        Read::Hex => hex(b),
        Read::Bit => {
            let bits: String = b.iter().map(|x| format!("{x:08b}")).collect();
            let t = bits.trim_start_matches('0');
            if t.is_empty() {
                "0".into()
            } else {
                t.to_owned()
            }
        }
        Read::Int { signed: false } => little_endian(b).to_string(),
        Read::Int { signed: true } => {
            let shift = 64 - 8 * b.len().clamp(1, 8);
            ((little_endian(b) << shift).cast_signed() >> shift).to_string()
        }
        Read::Float => match (<[u8; 4]>::try_from(b), <[u8; 8]>::try_from(b)) {
            (Ok(f), _) => {
                let f = f32::from_le_bytes(f);
                float_text(f.to_string(), format!("{f:e}"), f64::from(f.abs()))
            }
            (_, Ok(d)) => {
                let d = f64::from_le_bytes(d);
                float_text(d.to_string(), format!("{d:e}"), d.abs())
            }
            _ => hex(b),
        },
        // [length, year(2), month, day, h, m, s, micros(4)]; length 0 is the zero date.
        Read::Date => {
            let year = at(1) | (at(2) << 8);
            let date = format!("{year:04}-{:02}-{:02}", at(3), at(4));
            format!(
                "{date} {:02}:{:02}:{:02}{}",
                at(5),
                at(6),
                at(7),
                fraction(micros(8))
            )
        }
        Read::Time => {
            let hours = b.get(2..6).map_or(0, little_endian) * 24 + at(6);
            let sign = if at(1) == 1 { "-" } else { "" };
            format!(
                "{sign}{hours:02}:{:02}:{:02}{}",
                at(7),
                at(8),
                fraction(micros(9))
            )
        }
    }
}

fn read_row(row: &MySqlRow, reads: &[Read], columns: &[ResultColumn]) -> DbResult<Row> {
    reads
        .iter()
        .enumerate()
        .map(|(i, read)| {
            let raw = row.try_get_raw(i)?;
            // Does not use `is_null`: to sqlx the zero date is null as well.
            let Ok(bytes) = <&[u8] as Decode<sqlx::MySql>>::decode(raw) else {
                return Ok(None);
            };
            let mut text = read_cell(bytes, *read);
            if *read == Read::Date && columns[i].db_type == "DATE" {
                text.truncate(10);
            }
            Ok(Some(text))
        })
        .collect()
}

struct MysqlConn(MySqlConnection);

#[async_trait]
impl Conn for MysqlConn {
    fn stream<'a>(&'a mut self, sql: &str, pure: bool) -> ItemStream<'a> {
        let sql = sql.to_owned();
        let open = async move {
            // The text protocol rounds FLOAT to 6 digits; only the binary one brings the value.
            let binary = pure
                && match (&mut self.0)
                    .prepare(AssertSqlSafe(sql.clone()).into_sql_str())
                    .await
                {
                    Ok(s) => s.columns().iter().any(|c| c.type_info().name() == "FLOAT"),
                    Err(e @ (sqlx::Error::Io(_) | sqlx::Error::Protocol(_))) => {
                        return Err(Fail::from(e));
                    }
                    // The execution right after returns the same error.
                    Err(_) => false,
                };
            let inner = if binary {
                let q = sqlx::query_with(AssertSqlSafe(sql), MySqlArguments::default())
                    .persistent(false);
                (&mut self.0).fetch_many(q)
            } else {
                (&mut self.0).fetch_many(sqlx::raw_sql(AssertSqlSafe(sql)))
            };
            let mut header: Option<(Vec<ResultColumn>, Vec<Read>)> = None;
            Ok(inner.map(move |item| match item? {
                Either::Left(done) => {
                    header = None;
                    Ok(Item::Done(done.rows_affected()))
                }
                Either::Right(row) => match &header {
                    Some((columns, reads)) => Ok(Item::Row(read_row(&row, reads, columns)?)),
                    None => {
                        let (columns, reads): (Vec<_>, Vec<_>) =
                            row.columns().iter().map(|c| column(c, binary)).unzip();
                        let first = read_row(&row, &reads, &columns)?;
                        header = Some((columns.clone(), reads));
                        Ok(Item::First(columns, first))
                    }
                },
            }))
        };
        futures::stream::once(open).try_flatten().boxed()
    }

    async fn describe(&mut self, sql: &str) -> DbResult<Vec<ResultColumn>> {
        let s = (&mut self.0)
            .prepare(AssertSqlSafe(sql.to_owned()).into_sql_str())
            .await?;
        Ok(s.columns().iter().map(|c| column(c, false).0).collect())
    }

    async fn ping(&mut self) -> DbResult<()> {
        Ok(self.0.ping().await?)
    }

    async fn close(self: Box<Self>) {
        let _ = self.0.close().await;
    }
}

const SYSTEM: &str = "'information_schema', 'mysql', 'performance_schema', 'sys'";

fn plain(value: &str) -> String {
    quote_text(value, Flavor::new(DbDriver::Mysql))
}

/// `8.0.18` as `(8, 0, 18)`.
fn version_number(v: &str) -> (u32, u32, u32) {
    let mut n = v.split(['.', '-']).map(|p| p.parse().unwrap_or(0));
    (
        n.next().unwrap_or(0),
        n.next().unwrap_or(0),
        n.next().unwrap_or(0),
    )
}

#[async_trait]
impl Driver for Mysql {
    fn kind(&self) -> DbDriver {
        DbDriver::Mysql
    }

    async fn connect(&self) -> DbResult<Opened> {
        let t = &self.0;
        let mut o = MySqlConnectOptions::new()
            .host(&t.address)
            .port(t.port)
            .username(&t.username)
            .tls_sni_servername(super::tls_name(t)?)
            .ssl_mode(match t.tls {
                TlsMode::Disabled => MySqlSslMode::Disabled,
                TlsMode::Preferred => MySqlSslMode::Preferred,
                TlsMode::Required => MySqlSslMode::Required,
                TlsMode::VerifyCa => MySqlSslMode::VerifyCa,
                TlsMode::VerifyFull => MySqlSslMode::VerifyIdentity,
            })
            .statement_cache_capacity(0)
            // The session keeps the server's sql_mode and time zone, as in any client.
            .pipes_as_concat(false)
            .no_engine_substitution(false)
            .timezone(None)
            .disable_statement_logging();
        if let Some(p) = &t.password {
            o = o.password(Secret::expose(p));
        }
        if let Some(d) = t.database.as_deref().filter(|d| !d.is_empty()) {
            o = o.database(d);
        }
        if let Some(ca) = &t.ca_cert_path {
            o = o.ssl_ca(ca);
        }
        let mut conn = MysqlConn(o.connect().await?);
        // An idle page must not be dropped by the server's write timeout (60 s).
        exec(&mut conn, "SET SESSION net_write_timeout = 86400").await?;
        if t.read_only {
            exec(&mut conn, "SET SESSION TRANSACTION READ ONLY").await?;
        }
        let id = scalar(&mut conn, "SELECT CONNECTION_ID()").await?;
        Ok(Opened {
            conn: Box::new(conn),
            interrupt: Interrupt::Sql(format!("KILL QUERY {id}")),
        })
    }

    async fn flavor(&self, conn: &mut dyn Conn) -> DbResult<Flavor> {
        let r = rows(
            conn,
            "SELECT @@SESSION.sql_mode, @@SESSION.character_set_client",
        )
        .await?;
        let row = r.first().cloned().unwrap_or_default();
        // Outside UTF-8 the server would read our bytes differently, quotes included.
        if !cell(&row, 1).starts_with("utf8") {
            exec(conn, "SET NAMES utf8mb4").await?;
        }
        let mode = cell(&row, 0);
        let has = |m: &str| mode.split(',').any(|x| x.eq_ignore_ascii_case(m));
        Ok(Flavor {
            driver: DbDriver::Mysql,
            backslash: !has("NO_BACKSLASH_ESCAPES"),
            ansi_quotes: has("ANSI_QUOTES"),
        })
    }

    async fn version(&self, conn: &mut dyn Conn) -> DbResult<String> {
        let v = scalar(conn, "SELECT VERSION()").await?;
        Ok(if v.contains("MariaDB") {
            v
        } else {
            format!("MySQL {v}")
        })
    }

    fn read_only_guard(&self, _in_transaction: bool) -> &'static [&'static str] {
        &["SET SESSION TRANSACTION READ ONLY"]
    }

    fn listing_sql(&self, what: Listing, schema: &str, table: &str) -> Option<String> {
        let (s, t) = (plain(schema), plain(table));
        Some(match what {
            Listing::Schemas => format!(
                "SELECT schema_name, NULL FROM information_schema.schemata \
                 ORDER BY schema_name IN ({SYSTEM}), schema_name"
            ),
            Listing::Tables => format!(
                "SELECT table_name, table_comment FROM information_schema.tables \
                 WHERE table_schema = {s} AND table_type NOT LIKE '%VIEW' ORDER BY table_name"
            ),
            Listing::Views => format!(
                "SELECT table_name, NULL FROM information_schema.tables \
                 WHERE table_schema = {s} AND table_type LIKE '%VIEW' ORDER BY table_name"
            ),
            Listing::Routines => format!(
                "SELECT routine_name, LOWER(routine_type) FROM information_schema.routines \
                 WHERE routine_schema = {s} ORDER BY routine_name, routine_type"
            ),
            Listing::Columns => format!(
                "SELECT column_name, CONCAT(column_type, IF(is_nullable = 'NO', ' NOT NULL', ''), \
                 IF(extra = '', '', CONCAT(' ', extra))) FROM information_schema.columns \
                 WHERE table_schema = {s} AND table_name = {t} ORDER BY ordinal_position"
            ),
            Listing::Indexes => format!(
                "SELECT index_name, CONCAT(IF(MIN(non_unique) = 0, 'UNIQUE ', ''), '(', \
                 GROUP_CONCAT(COALESCE(column_name, '?') ORDER BY seq_in_index SEPARATOR ', '), ')') \
                 FROM information_schema.statistics WHERE table_schema = {s} AND table_name = {t} \
                 GROUP BY index_name ORDER BY index_name <> 'PRIMARY', index_name"
            ),
            Listing::Keys => format!(
                "SELECT k.constraint_name, CONCAT(MIN(c.constraint_type), ' (', \
                 GROUP_CONCAT(k.column_name ORDER BY k.ordinal_position SEPARATOR ', '), ')', \
                 IF(MIN(k.referenced_table_name) IS NULL, '', CONCAT(' -> ', MIN(k.referenced_table_name), ' (', \
                 GROUP_CONCAT(k.referenced_column_name ORDER BY k.ordinal_position SEPARATOR ', '), ')'))) \
                 FROM information_schema.key_column_usage k JOIN information_schema.table_constraints c \
                 ON c.constraint_schema = k.constraint_schema AND c.constraint_name = k.constraint_name \
                 AND c.table_schema = k.table_schema AND c.table_name = k.table_name \
                 WHERE k.table_schema = {s} AND k.table_name = {t} \
                 GROUP BY k.constraint_name ORDER BY k.constraint_name <> 'PRIMARY', k.constraint_name"
            ),
        })
    }

    fn completion_sql(&self) -> &'static str {
        "SELECT table_schema, table_name, column_name FROM information_schema.columns \
         WHERE table_schema = DATABASE() OR (DATABASE() IS NULL AND table_schema NOT IN \
         ('information_schema', 'mysql', 'performance_schema', 'sys')) \
         ORDER BY table_schema, table_name, ordinal_position"
    }

    async fn ddl(&self, conn: &mut dyn Conn, schema: Option<&str>, name: &str) -> DbResult<String> {
        let table = qualified(schema, name, DbDriver::Mysql);
        let r = rows(conn, &format!("SHOW CREATE TABLE {table}")).await?;
        let sql = r.first().map_or("", |r| cell(r, 1));
        if sql.is_empty() {
            return Err(Error::not_found(name).into());
        }
        Ok(format!("{sql};"))
    }

    async fn table_info(
        &self,
        conn: &mut dyn Conn,
        table: &[String],
    ) -> DbResult<Option<TableInfo>> {
        let (schema, name) = match table {
            [t] => ("DATABASE()".to_owned(), plain(t)),
            [s, t] => (plain(s), plain(t)),
            _ => return Ok(None),
        };
        // CAST evens out the collations of the UNION's columns.
        let sql = format!(
            "SELECT 'T', CAST(t.table_schema AS CHAR), CAST(t.table_name AS CHAR), \
             CAST(COALESCE(e.transactions = 'YES', 0) AS CHAR), '', '0' \
             FROM information_schema.tables t LEFT JOIN information_schema.engines e ON e.engine = t.engine \
             WHERE t.table_schema = {schema} AND t.table_name = {name} AND t.table_type = 'BASE TABLE' \
             UNION ALL SELECT 'C', CAST(column_name AS CHAR), CAST(column_type AS CHAR), '', '', \
             CAST(ordinal_position AS CHAR) FROM information_schema.columns \
             WHERE table_schema = {schema} AND table_name = {name} \
             UNION ALL SELECT 'K', CAST(index_name AS CHAR), CAST(COALESCE(column_name, '') AS CHAR), \
             IF(nullable = 'YES' OR sub_part IS NOT NULL, '0', '1'), IF(index_name = 'PRIMARY', '1', '0'), \
             CAST(seq_in_index AS CHAR) FROM information_schema.statistics \
             WHERE table_schema = {schema} AND table_name = {name} AND non_unique = 0"
        );
        Ok(super::table_from_rows(
            &rows(conn, &sql).await?,
            DbDriver::Mysql,
        ))
    }

    fn explain(
        &self,
        sql: &str,
        analyze: bool,
        pure: bool,
        version: &str,
    ) -> Result<ExplainPlan, Error> {
        let maria = version.contains("MariaDB");
        let number = version_number(version.trim_start_matches("MySQL "));
        let prefix = match (maria, analyze) {
            (true, false) => "EXPLAIN FORMAT=JSON ",
            (true, true) => "ANALYZE FORMAT=JSON ",
            // The tree format only describes reads.
            (false, false) if pure && number >= (8, 0, 16) => "EXPLAIN FORMAT=TREE ",
            (false, false) => "EXPLAIN FORMAT=JSON ",
            (false, true) if number >= (8, 0, 18) => "EXPLAIN ANALYZE ",
            (false, true) => {
                return Err(Error::new(
                    ErrorCode::Unsupported,
                    "EXPLAIN ANALYZE requires MySQL 8.0.18 or newer",
                ));
            }
        };
        Ok(ExplainPlan {
            sql: format!("{prefix}{sql}"),
            executes: analyze,
            ..ExplainPlan::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_protocol_text() {
        let int = |b: &[u8], signed| read_cell(b, Read::Int { signed });
        assert_eq!(int(&[255; 8], false), "18446744073709551615");
        assert_eq!(int(&[255; 8], true), "-1");
        assert_eq!(int(&[0x80], true), "-128");
        assert_eq!(int(&[0, 0x80], true), "-32768");
        let float = |f: f32| read_cell(&f.to_le_bytes(), Read::Float);
        assert_eq!(float(16_777_216.0), "16777216");
        assert_eq!(float(0.1), "0.1");
        assert_eq!(float(2.141_592_7), "2.1415927");
        assert_eq!(float(1e38), "1e38");
        assert_eq!(read_cell(&[0], Read::Date), "0000-00-00 00:00:00");
        assert_eq!(
            read_cell(&[4, 0xE8, 7, 2, 29], Read::Date),
            "2024-02-29 00:00:00"
        );
        assert_eq!(
            read_cell(&[11, 0xE8, 7, 2, 29, 1, 2, 3, 0x20, 0xA1, 7, 0], Read::Date),
            "2024-02-29 01:02:03.5"
        );
        assert_eq!(
            read_cell(&[8, 1, 34, 0, 0, 0, 22, 59, 59], Read::Time),
            "-838:59:59"
        );
        assert_eq!(read_cell(&[0], Read::Time), "00:00:00");
    }

    #[test]
    fn bits() {
        assert_eq!(read_cell(&[5], Read::Bit), "101");
        assert_eq!(read_cell(&[0], Read::Bit), "0");
        assert_eq!(read_cell(&[1, 0], Read::Bit), "100000000");
    }

    #[test]
    fn versions() {
        assert!(version_number("8.4.3") >= (8, 0, 18));
        assert!(version_number("5.7.44-log") < (8, 0, 16));
    }
}
