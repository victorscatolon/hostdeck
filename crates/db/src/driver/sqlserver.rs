use super::{
    Conn, Driver, ExplainPlan, Feed, Interrupt, ItemStream, Listing, Opened, Slot, TableInfo, cell,
    exec, feed, give, rows, scalar,
};
use crate::dialect::{float_text, hex, qualified, quote_text};
use crate::driver::Item;
use crate::error::{DbResult, Fail};
use crate::lexer::Flavor;
use async_trait::async_trait;
use futures::StreamExt;
use portopus_core::db::{CellKind, DbTarget, ResultColumn};
use portopus_core::model::{DbDriver, TlsMode};
use portopus_core::{Error, ErrorCode, Secret};
use std::time::Duration;
use tiberius::{
    AuthMethod, Client, Column, ColumnData, ColumnType, Config, EncryptionLevel, QueryItem,
};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};
use tokio_util::sync::CancellationToken;

pub(crate) struct Sqlserver(pub DbTarget);

/// The server answers an interruption quickly, unless it is rolling back a long write.
const ROW_TIMEOUT: Duration = Duration::from_millis(500);
const CANCEL_TIMEOUT: Duration = Duration::from_secs(20);

impl From<tiberius::error::Error> for Fail {
    fn from(e: tiberius::error::Error) -> Self {
        use tiberius::error::Error as E;
        let plain = |code, message: String| Self::from(Error::new(code, message));
        match e {
            E::Server(t) => {
                let code = match t.code() {
                    18452 | 18456 | 18470 | 18486 | 18487 | 18488 | 4060 => ErrorCode::AuthFailed,
                    229 | 230 | 262 | 297 | 300 | 916 | 15247 => ErrorCode::PermissionDenied,
                    1222 => ErrorCode::Timeout,
                    3906 | 3908 => ErrorCode::ReadOnly,
                    _ => ErrorCode::Database,
                };
                let line = match t.line() {
                    0 | 1 => String::new(),
                    n => format!("\n(line {n})"),
                };
                let mut f = plain(code, format!("{}{line}", t.message()));
                f.error = f.error.with_detail(t.code().to_string());
                // From this severity on, the server closes the connection.
                f.lost = t.class() >= 20;
                f
            }
            E::Io { message, .. } => Self::lost(message),
            E::Protocol(m) => Self::lost(m),
            E::Tls(m) => plain(ErrorCode::Network, format!("TLS: {m}")),
            other => plain(ErrorCode::Database, other.to_string()),
        }
    }
}

fn column(c: &Column) -> ResultColumn {
    use ColumnType as T;
    let (name, kind) = match c.column_type() {
        T::Int1 => ("tinyint", CellKind::Integer),
        T::Int2 => ("smallint", CellKind::Integer),
        T::Int4 | T::Intn => ("int", CellKind::Integer),
        T::Int8 => ("bigint", CellKind::Integer),
        T::Bit | T::Bitn => ("bit", CellKind::Boolean),
        T::Float4 => ("real", CellKind::Float),
        T::Float8 | T::Floatn => ("float", CellKind::Float),
        T::Money => ("money", CellKind::Decimal),
        T::Money4 => ("smallmoney", CellKind::Decimal),
        T::Decimaln => ("decimal", CellKind::Decimal),
        T::Numericn => ("numeric", CellKind::Decimal),
        T::Datetime | T::Datetimen => ("datetime", CellKind::DateTime),
        T::Datetime4 => ("smalldatetime", CellKind::DateTime),
        T::Datetime2 => ("datetime2", CellKind::DateTime),
        T::DatetimeOffsetn => ("datetimeoffset", CellKind::DateTime),
        T::Daten => ("date", CellKind::DateTime),
        T::Timen => ("time", CellKind::DateTime),
        T::BigVarBin => ("varbinary", CellKind::Binary),
        T::BigBinary => ("binary", CellKind::Binary),
        T::Image => ("image", CellKind::Binary),
        T::Udt => ("udt", CellKind::Binary),
        T::BigVarChar => ("varchar", CellKind::Text),
        T::BigChar => ("char", CellKind::Text),
        T::NVarchar => ("nvarchar", CellKind::Text),
        T::NChar => ("nchar", CellKind::Text),
        T::Text => ("text", CellKind::Text),
        T::NText => ("ntext", CellKind::Text),
        T::Xml => ("xml", CellKind::Text),
        T::Guid => ("uniqueidentifier", CellKind::Other),
        T::SSVariant => ("sql_variant", CellKind::Other),
        T::Null => ("null", CellKind::Other),
    };
    ResultColumn {
        name: c.name().to_owned(),
        db_type: name.to_owned(),
        kind,
    }
}

/// Date from the days since 1970-01-01, by Howard Hinnant's algorithm.
fn date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{:02}", doy - (153 * mp + 2) / 5 + 1)
}

/// Days between 0001-01-01 and 1970-01-01, and between 1900-01-01 and 1970-01-01.
const FROM_YEAR_1: i64 = 719_162;
const FROM_1900: i64 = 25_567;

/// `increments` of 10^-scale seconds.
fn time(increments: u64, scale: u8) -> String {
    let unit = 10u64.pow(u32::from(scale.min(9)));
    let (seconds, fraction) = (increments / unit, increments % unit);
    let clock = format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    if scale == 0 {
        clock
    } else {
        format!("{clock}.{fraction:0width$}", width = usize::from(scale))
    }
}

fn read_cell(data: &ColumnData<'static>, db_type: &str) -> Option<String> {
    Some(match data {
        ColumnData::U8(v) => (*v)?.to_string(),
        ColumnData::I16(v) => (*v)?.to_string(),
        ColumnData::I32(v) => (*v)?.to_string(),
        ColumnData::I64(v) => (*v)?.to_string(),
        ColumnData::F32(v) => {
            let f = (*v)?;
            float_text(f.to_string(), format!("{f:e}"), f64::from(f.abs()))
        }
        // The client reads money as a float; the server's four decimal places are given back.
        ColumnData::F64(v) if db_type.contains("money") => format!("{:.4}", (*v)?),
        ColumnData::F64(v) => {
            let f = (*v)?;
            float_text(f.to_string(), format!("{f:e}"), f.abs())
        }
        ColumnData::Bit(v) => u8::from((*v)?).to_string(),
        ColumnData::String(v) => v.as_ref()?.to_string(),
        ColumnData::Guid(v) => v.as_ref()?.to_string().to_uppercase(),
        ColumnData::Binary(v) => hex(v.as_ref()?),
        ColumnData::Numeric(v) => v.as_ref()?.to_string(),
        ColumnData::Xml(v) => v.as_ref()?.to_string(),
        ColumnData::DateTime(v) => {
            let v = (*v)?;
            // Units of 1/300 s, shown in milliseconds like the server does.
            let millis = (u64::from(v.seconds_fragments()) * 10 + 1) / 3;
            format!(
                "{} {}",
                date(i64::from(v.days()) - FROM_1900),
                time(millis, 3)
            )
        }
        ColumnData::SmallDateTime(v) => {
            let v = (*v)?;
            format!(
                "{} {}",
                date(i64::from(v.days()) - FROM_1900),
                time(u64::from(v.seconds_fragments()) * 60, 0)
            )
        }
        ColumnData::Time(v) => {
            let v = (*v)?;
            time(v.increments(), v.scale())
        }
        ColumnData::Date(v) => date(i64::from((*v)?.days()) - FROM_YEAR_1),
        ColumnData::DateTime2(v) => {
            let v = (*v)?;
            format!(
                "{} {}",
                date(i64::from(v.date().days()) - FROM_YEAR_1),
                time(v.time().increments(), v.time().scale())
            )
        }
        ColumnData::DateTimeOffset(v) => {
            let v = (*v)?;
            let (utc, offset) = (v.datetime2(), i64::from(v.offset()));
            let scale = utc.time().scale();
            let unit = 10i64.pow(u32::from(scale.min(9)));
            // The value travels in UTC, with the offset aside.
            let local = i64::try_from(utc.time().increments()).ok()? + offset * 60 * unit;
            let day = 86_400 * unit;
            let days = i64::from(utc.date().days()) + local.div_euclid(day) - FROM_YEAR_1;
            let clock = time(u64::try_from(local.rem_euclid(day)).ok()?, scale);
            let sign = if offset < 0 { '-' } else { '+' };
            format!(
                "{} {clock} {sign}{:02}:{:02}",
                date(days),
                offset.abs() / 60,
                offset.abs() % 60
            )
        }
    })
}

struct SqlserverConn {
    client: Client<Compat<TcpStream>>,
    slot: Slot,
}

impl SqlserverConn {
    /// Exact types of the first result, which the protocol only gives in part.
    async fn types(&mut self, sql: &str) -> DbResult<Vec<ResultColumn>> {
        let text = quote_text(sql, Flavor::new(DbDriver::Sqlserver));
        let sql = format!(
            "SELECT name, system_type_name, error_message FROM \
             sys.dm_exec_describe_first_result_set({text}, NULL, 0) ORDER BY column_ordinal"
        );
        let found = self.client.simple_query(sql).await?;
        let mut out = Vec::new();
        for row in found.into_first_result().await? {
            let text = |i: usize| row.get::<&str, _>(i).unwrap_or("").to_owned();
            if !text(2).is_empty() {
                return Ok(Vec::new());
            }
            let db_type = text(1);
            let base = db_type.split('(').next().unwrap_or("");
            let kind = match base {
                "tinyint" | "smallint" | "int" | "bigint" => CellKind::Integer,
                "bit" => CellKind::Boolean,
                "real" | "float" => CellKind::Float,
                "money" | "smallmoney" | "decimal" | "numeric" => CellKind::Decimal,
                "date" | "time" | "datetime" | "datetime2" | "smalldatetime" | "datetimeoffset" => {
                    CellKind::DateTime
                }
                "binary" | "varbinary" | "image" | "timestamp" => CellKind::Binary,
                "char" | "varchar" | "nchar" | "nvarchar" | "text" | "ntext" | "xml" => {
                    CellKind::Text
                }
                "json" => CellKind::Json,
                _ => CellKind::Other,
            };
            out.push(ResultColumn {
                name: text(0),
                db_type,
                kind,
            });
        }
        Ok(out)
    }

    /// Runs the statement; `false` when it stopped halfway because of `token`.
    async fn pull(
        &mut self,
        sql: &str,
        pure: bool,
        out: &Feed,
        token: &CancellationToken,
    ) -> DbResult<bool> {
        let exact = if pure {
            // Without it, the types of the protocol are used.
            match self.types(sql).await {
                Err(f) if f.lost => return Err(f),
                r => r.unwrap_or_default(),
            }
        } else {
            Vec::new()
        };
        let mut stream = tokio::select! {
            biased;
            () = token.cancelled() => return Ok(false),
            s = self.client.simple_query(sql) => s?,
        };
        let mut header: Option<Vec<ResultColumn>> = None;
        let mut types: Vec<String> = Vec::new();
        let mut any = false;
        loop {
            let item = tokio::select! {
                biased;
                () = token.cancelled() => {
                    // Stopping in the middle of a row would leave the rest of it on the wire.
                    let _ = timeout(ROW_TIMEOUT, stream.next()).await;
                    return Ok(false);
                }
                item = stream.next() => item,
            };
            match item {
                None => break,
                Some(item) => match item? {
                    QueryItem::Metadata(m) => {
                        any = true;
                        let mut columns: Vec<_> = m.columns().iter().map(column).collect();
                        if columns.len() == exact.len() {
                            columns.clone_from(&exact);
                        }
                        types = columns.iter().map(|c| c.db_type.clone()).collect();
                        header = Some(columns);
                    }
                    QueryItem::Row(r) => {
                        let row = r
                            .cells()
                            .zip(&types)
                            .map(|((_, d), t)| read_cell(d, t))
                            .collect();
                        let given = tokio::select! {
                            biased;
                            () = token.cancelled() => false,
                            g = give(out, &mut header, row) => g,
                        };
                        if !given {
                            return Ok(false);
                        }
                    }
                },
            }
        }
        drop(stream);
        // The client does not tell the affected rows, but the server keeps them for the next batch.
        let affected = if any {
            0
        } else {
            let counted = self.client.simple_query("SELECT ROWCOUNT_BIG()").await?;
            let row = counted.into_row().await?;
            // With SHOWPLAN on, the answer is the plan of this very query.
            row.and_then(|r| r.try_get::<i64, _>(0).ok().flatten())
                .unwrap_or(0)
        };
        let _ = out
            .send(Item::Done(u64::try_from(affected).unwrap_or(0)))
            .await;
        Ok(true)
    }
}

#[async_trait]
impl Conn for SqlserverConn {
    fn stream<'a>(&'a mut self, sql: &str, pure: bool) -> ItemStream<'a> {
        let token = self.slot.arm();
        let sql = sql.to_owned();
        feed(move |out| async move {
            if self.pull(&sql, pure, &out, &token).await? {
                return Ok(());
            }
            match timeout(CANCEL_TIMEOUT, self.client.cancel_query()).await {
                Ok(Ok(())) => Err(Fail::interrupted()),
                Ok(Err(e)) => Err(Fail::lost(e)),
                Err(_) => Err(Fail::lost("the server did not answer the cancellation")),
            }
        })
    }

    async fn describe(&mut self, sql: &str) -> DbResult<Vec<ResultColumn>> {
        self.types(sql).await
    }

    async fn ping(&mut self) -> DbResult<()> {
        exec(self, "SELECT 1").await.map(|_| ())
    }

    async fn close(self: Box<Self>) {
        let _ = self.client.close().await;
    }
}

fn plain(value: &str) -> String {
    quote_text(value, Flavor::new(DbDriver::Sqlserver))
}

/// `nvarchar(50)`, `decimal(10,2)`: the type as written in a CREATE TABLE, from `sys.columns c` and
/// `sys.types t`.
const TYPE: &str = "t.name + CASE \
    WHEN t.name IN ('varchar', 'char', 'varbinary', 'binary') THEN '(' + \
      CASE c.max_length WHEN -1 THEN 'max' ELSE CAST(c.max_length AS varchar(10)) END + ')' \
    WHEN t.name IN ('nvarchar', 'nchar') THEN '(' + \
      CASE c.max_length WHEN -1 THEN 'max' ELSE CAST(c.max_length / 2 AS varchar(10)) END + ')' \
    WHEN t.name IN ('decimal', 'numeric') THEN \
      '(' + CAST(c.precision AS varchar(10)) + ',' + CAST(c.scale AS varchar(10)) + ')' \
    WHEN t.name IN ('datetime2', 'datetimeoffset', 'time') THEN \
      '(' + CAST(c.scale AS varchar(10)) + ')' \
    ELSE '' END";

/// Columns of an index `i`, in order. FOR XML works in every version still in use.
const INDEX_COLUMNS: &str = "STUFF((SELECT ', ' + c.name FROM sys.index_columns ic \
    JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
    WHERE ic.object_id = i.object_id AND ic.index_id = i.index_id AND ic.is_included_column = 0 \
    ORDER BY ic.key_ordinal FOR XML PATH(''), TYPE).value('.', 'nvarchar(max)'), 1, 2, '')";

#[async_trait]
impl Driver for Sqlserver {
    fn kind(&self) -> DbDriver {
        DbDriver::Sqlserver
    }

    async fn connect(&self) -> DbResult<Opened> {
        let t = &self.0;
        super::tls::no_ca_mode(t)?;
        let name = super::tls_name(t)?;
        let mut address = (t.address.clone(), t.port);
        // Azure answers with the address of the node to use.
        for _ in 0..3 {
            let mut config = Config::new();
            config.host(&address.0);
            config.port(address.1);
            config.application_name("Portopus");
            // The user decides when a slow query has gone too far.
            config.command_timeout(None);
            config.authentication(AuthMethod::sql_server(
                &t.username,
                t.password.as_ref().map_or("", Secret::expose),
            ));
            if let Some(d) = t.database.as_deref().filter(|d| !d.is_empty()) {
                config.database(d);
            }
            config.readonly(t.read_only);
            match t.tls {
                TlsMode::Disabled => config.encryption(EncryptionLevel::NotSupported),
                TlsMode::Preferred => {
                    config.encryption(EncryptionLevel::On);
                    config.trust_cert();
                }
                TlsMode::Required => {
                    config.encryption(EncryptionLevel::Required);
                    config.trust_cert();
                }
                TlsMode::VerifyCa | TlsMode::VerifyFull => {
                    config.encryption(EncryptionLevel::Required);
                    config.hostname_in_certificate(name);
                    if let Some(ca) = &t.ca_cert_path {
                        config.trust_cert_ca(ca);
                    }
                }
            }
            let tcp = TcpStream::connect(&address).await.map_err(Fail::lost)?;
            tcp.set_nodelay(true).map_err(Fail::lost)?;
            match Client::connect(config, tcp.compat_write()).await {
                Ok(client) => {
                    let slot = Slot::default();
                    let mut conn = SqlserverConn {
                        client,
                        slot: slot.clone(),
                    };
                    // The language of the login changes how '2024-01-02' is read.
                    exec(&mut conn, "SET DATEFORMAT ymd").await?;
                    return Ok(Opened {
                        conn: Box::new(conn),
                        interrupt: Interrupt::Token(slot),
                    });
                }
                Err(tiberius::error::Error::Routing { host, port }) => address = (host, port),
                Err(e) => return Err(e.into()),
            }
        }
        Err(Fail::lost("the server redirected too many times"))
    }

    async fn flavor(&self, _conn: &mut dyn Conn) -> DbResult<Flavor> {
        Ok(Flavor::new(DbDriver::Sqlserver))
    }

    async fn version(&self, conn: &mut dyn Conn) -> DbResult<String> {
        // "Microsoft SQL Server 2022 (RTM-CU16) (KB...) - 16.0.4165.4 (X64) \n\t...".
        let v = scalar(conn, "SELECT @@VERSION").await?;
        let line = v.lines().next().unwrap_or("");
        let product = line.split(" (").next().unwrap_or(line);
        let number = line
            .split(" - ")
            .nth(1)
            .and_then(|n| n.split(' ').next())
            .unwrap_or("");
        Ok(format!("{product} {number}").trim().to_owned())
    }

    fn read_only_guard(&self, _in_transaction: bool) -> &'static [&'static str] {
        // There is no such session mode: the analysis of each batch is what refuses writes.
        &[]
    }

    fn listing_sql(&self, what: Listing, schema: &str, table: &str) -> Option<String> {
        let s = plain(schema);
        let object = plain(&qualified(Some(schema), table, DbDriver::Sqlserver));
        Some(match what {
            Listing::Schemas => "SELECT s.name, NULL FROM sys.schemas s \
                 WHERE s.name NOT LIKE 'db[_]%' AND s.name <> 'guest' \
                 ORDER BY CASE WHEN s.name IN ('sys', 'INFORMATION_SCHEMA') THEN 1 ELSE 0 END, s.name"
                .to_owned(),
            Listing::Tables => format!(
                "SELECT o.name, NULL FROM sys.tables o JOIN sys.schemas s ON s.schema_id = o.schema_id \
                 WHERE s.name = {s} ORDER BY o.name"
            ),
            Listing::Views => format!(
                "SELECT o.name, NULL FROM sys.all_views o JOIN sys.schemas s ON s.schema_id = o.schema_id \
                 WHERE s.name = {s} ORDER BY o.name"
            ),
            Listing::Routines => format!(
                "SELECT o.name, CASE WHEN o.type IN ('P', 'PC') THEN 'procedure' ELSE 'function' END \
                 FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
                 WHERE s.name = {s} AND o.type IN ('P', 'PC', 'FN', 'IF', 'TF', 'FS', 'FT') ORDER BY o.name"
            ),
            Listing::Columns => format!(
                "SELECT c.name, {TYPE} + CASE WHEN c.is_nullable = 0 THEN ' NOT NULL' ELSE '' END \
                 + CASE WHEN c.is_identity = 1 THEN ' IDENTITY' ELSE '' END \
                 FROM sys.all_columns c JOIN sys.types t ON t.user_type_id = c.user_type_id \
                 WHERE c.object_id = OBJECT_ID({object}) ORDER BY c.column_id"
            ),
            Listing::Indexes => format!(
                "SELECT i.name, CASE WHEN i.is_unique = 1 THEN 'UNIQUE ' ELSE '' END + '(' \
                 + COALESCE({INDEX_COLUMNS}, '') + ')' FROM sys.indexes i \
                 WHERE i.object_id = OBJECT_ID({object}) AND i.name IS NOT NULL \
                 ORDER BY i.is_primary_key DESC, i.name"
            ),
            Listing::Keys => format!(
                "SELECT name, detail FROM (SELECT i.name, CASE WHEN i.is_primary_key = 1 \
                 THEN 'PRIMARY KEY (' ELSE 'UNIQUE (' END + {INDEX_COLUMNS} + ')' AS detail, \
                 1 - i.is_primary_key AS position FROM sys.indexes i WHERE i.object_id = OBJECT_ID({object}) \
                 AND (i.is_primary_key = 1 OR i.is_unique_constraint = 1) \
                 UNION ALL SELECT f.name, 'FOREIGN KEY (' + STUFF((SELECT ', ' + COL_NAME(k.parent_object_id, \
                 k.parent_column_id) FROM sys.foreign_key_columns k WHERE k.constraint_object_id = f.object_id \
                 ORDER BY k.constraint_column_id FOR XML PATH(''), TYPE).value('.', 'nvarchar(max)'), 1, 2, '') \
                 + ') -> ' + OBJECT_NAME(f.referenced_object_id), 2 FROM sys.foreign_keys f \
                 WHERE f.parent_object_id = OBJECT_ID({object}) \
                 UNION ALL SELECT k.name, 'CHECK ' + k.definition, 3 FROM sys.check_constraints k \
                 WHERE k.parent_object_id = OBJECT_ID({object})) x ORDER BY position, name"
            ),
        })
    }

    fn completion_sql(&self) -> &'static str {
        "SELECT s.name, o.name, c.name FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
         JOIN sys.columns c ON c.object_id = o.object_id WHERE o.type IN ('U', 'V') AND o.is_ms_shipped = 0 \
         ORDER BY s.name, o.name, c.column_id"
    }

    async fn ddl(&self, conn: &mut dyn Conn, schema: Option<&str>, name: &str) -> DbResult<String> {
        let table = qualified(schema, name, DbDriver::Sqlserver);
        let object = plain(&table);
        let module = scalar(
            conn,
            &format!("SELECT OBJECT_DEFINITION(OBJECT_ID({object}))"),
        )
        .await?;
        if !module.is_empty() {
            return Ok(module);
        }
        // The server has no equivalent of SHOW CREATE TABLE: it is put together from the catalog.
        let columns = rows(
            conn,
            &format!(
                "SELECT c.name, {TYPE}, c.is_nullable, CASE WHEN c.is_identity = 1 THEN \
                 ' IDENTITY(' + CAST(IDENT_SEED({object}) AS varchar(40)) + ',' \
                 + CAST(IDENT_INCR({object}) AS varchar(40)) + ')' ELSE '' END, d.name, d.definition, k.definition \
                 FROM sys.columns c JOIN sys.types t ON t.user_type_id = c.user_type_id \
                 LEFT JOIN sys.default_constraints d ON d.object_id = c.default_object_id \
                 LEFT JOIN sys.computed_columns k ON k.object_id = c.object_id AND k.column_id = c.column_id \
                 WHERE c.object_id = OBJECT_ID({object}) ORDER BY c.column_id"
            ),
        )
        .await?;
        if columns.is_empty() {
            return Err(Error::not_found(name).into());
        }
        let ident = |n: &str| crate::dialect::quote_ident(n, DbDriver::Sqlserver);
        let mut lines: Vec<String> = columns
            .iter()
            .map(|r| {
                if !cell(r, 6).is_empty() {
                    return format!("{} AS {}", ident(cell(r, 0)), cell(r, 6));
                }
                let null = if cell(r, 2) == "1" {
                    "NULL"
                } else {
                    "NOT NULL"
                };
                let default = if cell(r, 5).is_empty() {
                    String::new()
                } else {
                    format!(" CONSTRAINT {} DEFAULT {}", ident(cell(r, 4)), cell(r, 5))
                };
                format!(
                    "{} {}{} {null}{default}",
                    ident(cell(r, 0)),
                    cell(r, 1),
                    cell(r, 3)
                )
            })
            .collect();
        let index_columns = INDEX_COLUMNS.replace("c.name", "QUOTENAME(c.name)");
        let list = |table: &str, column: &str| {
            format!(
                "STUFF((SELECT ', ' + QUOTENAME(COL_NAME(k.{table}, k.{column})) \
                 FROM sys.foreign_key_columns k WHERE k.constraint_object_id = f.object_id \
                 ORDER BY k.constraint_column_id FOR XML PATH(''), TYPE).value('.', 'nvarchar(max)'), 1, 2, '')"
            )
        };
        let keys = format!(
            "SELECT name, detail, place FROM (SELECT i.name, CASE WHEN i.is_primary_key = 1 \
             THEN 'PRIMARY KEY' ELSE 'UNIQUE' END + CASE WHEN i.type = 1 THEN ' CLUSTERED (' ELSE ' NONCLUSTERED (' END \
             + {index_columns} + ')' AS detail, 1 - i.is_primary_key AS place FROM sys.indexes i \
             WHERE i.object_id = OBJECT_ID({object}) AND (i.is_primary_key = 1 OR i.is_unique_constraint = 1) \
             UNION ALL SELECT k.name, 'CHECK ' + k.definition, 2 FROM sys.check_constraints k \
             WHERE k.parent_object_id = OBJECT_ID({object}) \
             UNION ALL SELECT f.name, 'FOREIGN KEY (' + {} + ') REFERENCES ' \
             + QUOTENAME(OBJECT_SCHEMA_NAME(f.referenced_object_id)) + '.' \
             + QUOTENAME(OBJECT_NAME(f.referenced_object_id)) + ' (' + {} + ')' \
             + CASE f.delete_referential_action WHEN 0 THEN '' ELSE ' ON DELETE ' \
             + REPLACE(f.delete_referential_action_desc COLLATE DATABASE_DEFAULT, '_', ' ') END \
             + CASE f.update_referential_action WHEN 0 THEN '' ELSE ' ON UPDATE ' \
             + REPLACE(f.update_referential_action_desc COLLATE DATABASE_DEFAULT, '_', ' ') END, 3 \
             FROM sys.foreign_keys f WHERE f.parent_object_id = OBJECT_ID({object})) x ORDER BY place, name",
            list("parent_object_id", "parent_column_id"),
            list("referenced_object_id", "referenced_column_id"),
        );
        let mut later = Vec::new();
        for r in rows(conn, &keys).await? {
            let line = format!("CONSTRAINT {} {}", ident(cell(&r, 0)), cell(&r, 1));
            if cell(&r, 2) == "3" {
                later.push(format!("ALTER TABLE {table} ADD {line};"));
            } else {
                lines.push(line);
            }
        }
        let mut sql = format!("CREATE TABLE {table} (\n  {}\n);", lines.join(",\n  "));
        let indexes = rows(
            conn,
            &format!(
                "SELECT i.name, CASE WHEN i.is_unique = 1 THEN 'UNIQUE ' ELSE '' END, {index_columns} \
                 FROM sys.indexes i WHERE i.object_id = OBJECT_ID({object}) AND i.name IS NOT NULL \
                 AND i.is_primary_key = 0 AND i.is_unique_constraint = 0 ORDER BY i.name"
            ),
        )
        .await?;
        later.extend(indexes.iter().map(|r| {
            format!(
                "CREATE {}INDEX {} ON {table} ({});",
                cell(r, 1),
                ident(cell(r, 0)),
                cell(r, 2)
            )
        }));
        for l in later {
            sql.push('\n');
            sql.push_str(&l);
        }
        Ok(sql)
    }

    async fn table_info(
        &self,
        conn: &mut dyn Conn,
        table: &[String],
    ) -> DbResult<Option<TableInfo>> {
        let object = match table {
            // Temporary tables live in another database.
            [t] | [_, t] if t.starts_with('#') => return Ok(None),
            [t] => qualified(None, t, DbDriver::Sqlserver),
            [s, t] => qualified(Some(s), t, DbDriver::Sqlserver),
            _ => return Ok(None),
        };
        let object = format!("OBJECT_ID({})", plain(&object));
        let sql = format!(
            "SELECT 'T', s.name, o.name, '1', '', '0' FROM sys.tables o \
             JOIN sys.schemas s ON s.schema_id = o.schema_id WHERE o.object_id = {object} \
             UNION ALL SELECT 'C', c.name, t.name, '', '', CAST(c.column_id AS varchar(10)) \
             FROM sys.columns c JOIN sys.types t ON t.user_type_id = c.system_type_id \
             WHERE c.object_id = {object} \
             UNION ALL SELECT 'K', i.name, c.name, CASE WHEN c.is_nullable = 0 THEN '1' ELSE '0' END, \
             CASE WHEN i.is_primary_key = 1 THEN '1' ELSE '0' END, CAST(ic.key_ordinal AS varchar(10)) \
             FROM sys.indexes i JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
             JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
             WHERE i.object_id = {object} AND i.is_unique = 1 AND i.has_filter = 0 AND ic.is_included_column = 0"
        );
        Ok(super::table_from_rows(
            &rows(conn, &sql).await?,
            DbDriver::Sqlserver,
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
                "only the estimated plan is available for SQL Server",
            ));
        }
        Ok(ExplainPlan {
            before: vec!["SET SHOWPLAN_TEXT ON".to_owned()],
            sql: sql.to_owned(),
            after: vec!["SET SHOWPLAN_TEXT OFF".to_owned()],
            executes: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_times() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(-FROM_1900), "1900-01-01");
        assert_eq!(date(-FROM_YEAR_1), "0001-01-01");
        assert_eq!(date(19_782), "2024-02-29");
        assert_eq!(date(2_932_896), "9999-12-31");
        assert_eq!(time(0, 0), "00:00:00");
        assert_eq!(time(863_999_999_999, 7), "23:59:59.9999999");
        assert_eq!(time(45_296_007, 3), "12:34:56.007");
    }
}
