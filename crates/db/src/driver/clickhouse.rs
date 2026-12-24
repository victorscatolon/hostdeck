use super::{
    Conn, Driver, ExplainPlan, Feed, Interrupt, Item, ItemStream, Listing, Opened, Slot, TableInfo,
    exec, feed, give, scalar,
};
use crate::dialect::{qualified, quote_text};
use crate::error::{DbResult, Fail};
use crate::lexer::{Flavor, Lexer};
use async_trait::async_trait;
use futures::StreamExt;
use hostdeck_core::db::{CellKind, DbTarget, ResultColumn, Row};
use hostdeck_core::model::{DbDriver, TlsMode};
use hostdeck_core::{Error, ErrorCode, Secret, new_id};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

pub(crate) struct Clickhouse(pub DbTarget);

/// Every value as the text ClickHouse itself shows, one JSON array per line, after the names and
/// the types.
const FORMAT: &str = "JSONCompactStringsEachRowWithNamesAndTypes";
/// How that format shows NULL.
const NULL: &str = "ᴺᵁᴸᴸ";

struct ClickhouseConn {
    http: reqwest::Client,
    url: String,
    username: String,
    password: Option<Secret>,
    database: Option<String>,
    /// Keeps the `SET`s and the temporary tables between requests.
    session: String,
    read_only: bool,
    /// The user cannot change any option.
    fixed: bool,
    slot: Slot,
}

fn network(e: &reqwest::Error) -> Fail {
    // The error's own text has the URL, which says nothing to the user.
    let mut cause: &dyn std::error::Error = e;
    while let Some(next) = cause.source() {
        cause = next;
    }
    Fail::lost(cause)
}

/// "Code: 60. DB::Exception: message. (UNKNOWN_TABLE) (version 25.8...)".
fn failure(text: &str) -> Fail {
    let text = text.trim();
    // With a JSON format, the error comes in the place of the last row.
    let inside = text
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<[String; 1]>(l).ok())
        .map(|[t]| t);
    let text = inside.as_deref().unwrap_or(text);
    let number = text
        .strip_prefix("Code: ")
        .and_then(|t| t.split('.').next())
        .and_then(|n| n.parse::<u32>().ok())
        .unwrap_or(0);
    let code = match number {
        192..=195 | 516 => ErrorCode::AuthFailed,
        497 => ErrorCode::PermissionDenied,
        164 => ErrorCode::ReadOnly,
        159 | 209 => ErrorCode::Timeout,
        394 => ErrorCode::Cancelled,
        _ => ErrorCode::Database,
    };
    let message = text.split_once("DB::Exception: ").map_or(text, |(_, m)| m);
    let message = message
        .rsplit_once(" (version ")
        .map_or(message, |(m, _)| m)
        .trim();
    let mut error = Error::new(code, message);
    if number > 0 {
        error = error.with_detail(number.to_string());
    }
    error.into()
}

fn kind_of(db_type: &str) -> CellKind {
    let mut inner = db_type;
    for wrapper in ["LowCardinality(", "Nullable("] {
        inner = inner.strip_prefix(wrapper).unwrap_or(inner);
    }
    let base = inner
        .split(['(', ')'])
        .next()
        .unwrap_or("")
        .trim_end_matches(|c: char| c.is_ascii_digit());
    match base {
        "Int" | "UInt" => CellKind::Integer,
        "Float" | "BFloat" => CellKind::Float,
        "Decimal" => CellKind::Decimal,
        "Bool" => CellKind::Boolean,
        "Date" | "DateTime" => CellKind::DateTime,
        "String" | "FixedString" | "Enum" => CellKind::Text,
        "JSON" => CellKind::Json,
        _ => CellKind::Other,
    }
}

fn text_column(name: &str) -> ResultColumn {
    ResultColumn {
        name: name.to_owned(),
        db_type: "String".to_owned(),
        kind: CellKind::Text,
    }
}

/// Reads the lines of the response, which may bring an error after the rows.
struct Lines {
    ours: bool,
    names: Option<Vec<String>>,
    header: Option<Vec<ResultColumn>>,
    nullable: Vec<bool>,
    failed: Option<String>,
    /// The server may write an error as if it were a row.
    mixed: bool,
    /// Text of the last row, when it looks like an error.
    last: Option<String>,
}

impl Lines {
    fn new(ours: bool, mixed: bool) -> Self {
        Self {
            ours,
            names: None,
            // With a FORMAT of the user, the text is shown as it came.
            header: (!ours).then(|| vec![text_column("result")]),
            nullable: Vec::new(),
            failed: None,
            mixed,
            last: None,
        }
    }

    fn line(&mut self, bytes: &[u8]) -> DbResult<Option<Row>> {
        let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
        let text = String::from_utf8_lossy(bytes);
        if let Some(failed) = &mut self.failed {
            failed.push('\n');
            failed.push_str(&text);
            return Ok(None);
        }
        if text.starts_with("__exception__")
            || (text.starts_with("Code: ") && text.contains("DB::Exception"))
        {
            self.failed = Some(text.into_owned());
            return Ok(None);
        }
        if !self.ours {
            return Ok(Some(vec![Some(text.into_owned())]));
        }
        if text.is_empty() {
            return Ok(None);
        }
        let cells: Vec<Option<String>> = serde_json::from_str(&text)
            .map_err(|_| Fail::lost(format!("unexpected answer: {text:.200}")))?;
        self.last = match cells.as_slice() {
            [Some(only)]
                if self.mixed && only.starts_with("Code: ") && only.contains("DB::Exception: ") =>
            {
                Some(only.clone())
            }
            _ => None,
        };
        if self.header.is_none() && self.nullable.is_empty() {
            let cells = cells.into_iter().map(Option::unwrap_or_default).collect();
            let Some(names) = self.names.take() else {
                self.names = Some(cells);
                return Ok(None);
            };
            self.nullable = cells
                .iter()
                // Dynamic types also hold NULL.
                .map(|t| {
                    ["Nullable(", "Variant(", "Dynamic", "Nothing"]
                        .iter()
                        .any(|n| t.contains(n))
                })
                .collect();
            self.header = Some(
                names
                    .into_iter()
                    .zip(cells)
                    .map(|(name, db_type)| ResultColumn {
                        name,
                        kind: kind_of(&db_type),
                        db_type,
                    })
                    .collect(),
            );
            return Ok(None);
        }
        Ok(Some(
            cells
                .into_iter()
                .zip(&self.nullable)
                .map(|(c, n)| c.filter(|c| !(*n && c == NULL)))
                .collect(),
        ))
    }

    fn end(self) -> DbResult<()> {
        match self.failed {
            // "__exception__\n<tag>\nCode: ...\n<size> <tag>\n__exception__".
            Some(text) => Err(failure(
                text.lines()
                    .find(|l| l.contains("DB::Exception"))
                    .unwrap_or(&text),
            )),
            None => self.last.map_or(Ok(()), |text| Err(failure(&text))),
        }
    }
}

impl ClickhouseConn {
    fn request(&self, sql: &str, extra: &[(&str, &str)]) -> reqwest::RequestBuilder {
        let mut query: Vec<(&str, &str)> = vec![("default_format", FORMAT)];
        if let Some(d) = &self.database {
            query.push(("database", d));
        }
        // Reads only, but still accepts options such as max_threads.
        if self.read_only {
            query.push(("readonly", "2"));
        }
        if !self.fixed {
            // Otherwise an error after the first rows would look like one more row.
            query.push(("http_write_exception_in_output_format", "0"));
        }
        query.extend_from_slice(extra);
        let mut r = self.http.post(&self.url).query(&query).body(sql.to_owned());
        if !self.username.is_empty() {
            r = r.header("X-ClickHouse-User", &self.username);
        }
        if let Some(p) = &self.password {
            let mut value = reqwest::header::HeaderValue::from_bytes(p.expose().as_bytes())
                .unwrap_or(reqwest::header::HeaderValue::from_static(""));
            value.set_sensitive(true);
            r = r.header("X-ClickHouse-Key", value);
        }
        r
    }

    async fn run(&self, sql: &str, id: &str, out: &Feed) -> DbResult<()> {
        let tokens = Lexer::all(sql, Flavor::new(DbDriver::Clickhouse));
        let first = tokens.first().map_or("", |t| t.text(sql));
        let reads = [
            "SELECT", "WITH", "SHOW", "DESCRIBE", "DESC", "EXPLAIN", "EXISTS", "(", "VALUES",
        ]
        .iter()
        .any(|w| first.eq_ignore_ascii_case(w));
        let mut extra = vec![
            ("session_id", self.session.as_str()),
            ("session_timeout", "3600"),
            ("query_id", id),
        ];
        if !reads {
            // The summary with the rows written is only complete at the end.
            extra.push(("wait_end_of_query", "1"));
        }
        let response = self
            .request(sql, &extra)
            .send()
            .await
            .map_err(|e| network(&e))?;
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned()
        };
        if !response.status().is_success() {
            let status = response.status();
            let known = !header("x-clickhouse-exception-code").is_empty();
            let text = response.text().await.map_err(|e| network(&e))?;
            if !known && !text.contains("DB::Exception") {
                return Err(Error::new(
                    ErrorCode::Network,
                    format!("this address is not the HTTP port of a ClickHouse ({status})"),
                )
                .into());
            }
            return Err(failure(&text));
        }
        if header("x-clickhouse-server-display-name").is_empty()
            && header("x-clickhouse-query-id").is_empty()
        {
            return Err(Error::new(
                ErrorCode::Network,
                "this address is not the HTTP port of a ClickHouse",
            )
            .into());
        }
        let written = serde_json::from_str::<serde_json::Value>(&header("x-clickhouse-summary"))
            .ok()
            .and_then(|s| s["written_rows"].as_str()?.parse::<u64>().ok())
            .unwrap_or(0);
        let format = header("x-clickhouse-format");
        let mut lines = Lines::new(format.is_empty() || format == FORMAT, self.fixed);
        let mut body = response.bytes_stream();
        let mut rest: Vec<u8> = Vec::new();
        while let Some(chunk) = body.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    // After a late error the server writes it and cuts the response.
                    lines.line(&rest)?;
                    lines.end()?;
                    return Err(network(&e));
                }
            };
            let mut from = 0;
            for (i, _) in chunk.iter().enumerate().filter(|(_, b)| **b == b'\n') {
                let row = if rest.is_empty() {
                    lines.line(&chunk[from..i])?
                } else {
                    rest.extend_from_slice(&chunk[from..i]);
                    let line = std::mem::take(&mut rest);
                    lines.line(&line)?
                };
                from = i + 1;
                if let Some(row) = row
                    && !give(out, &mut lines.header, row).await
                {
                    return Ok(());
                }
            }
            rest.extend_from_slice(&chunk[from..]);
        }
        if !rest.is_empty()
            && let Some(row) = lines.line(&rest)?
        {
            give(out, &mut lines.header, row).await;
        }
        lines.end()?;
        let _ = out.send(Item::Done(if reads { 0 } else { written })).await;
        Ok(())
    }

    /// Stops the statement on the server. Closing the request is not enough for a write.
    async fn kill(&mut self, id: &str) {
        let sql = format!("KILL QUERY WHERE query_id = {} SYNC", plain(id));
        let request = self.http.post(&self.url).body(sql);
        let request = if self.username.is_empty() {
            request
        } else {
            request.header("X-ClickHouse-User", &self.username)
        };
        let request = match &self.password {
            Some(p) => request.header("X-ClickHouse-Key", p.expose()),
            None => request,
        };
        let done = tokio::time::timeout(Duration::from_secs(10), request.send()).await;
        if !matches!(done, Ok(Ok(r)) if r.status().is_success()) {
            // The session stays busy until the statement ends.
            self.session = new_id();
        }
    }
}

#[async_trait]
impl Conn for ClickhouseConn {
    fn stream<'a>(&'a mut self, sql: &str, _pure: bool) -> ItemStream<'a> {
        let token = self.slot.arm();
        let sql = sql.to_owned();
        let id = new_id();
        feed(move |out| async move {
            let outcome = tokio::select! {
                biased;
                () = token.cancelled() => None,
                r = self.run(&sql, &id, &out) => Some(r),
            };
            match outcome {
                Some(r) => r,
                None => {
                    self.kill(&id).await;
                    Err(Fail::interrupted())
                }
            }
        })
    }

    async fn describe(&mut self, sql: &str) -> DbResult<Vec<ResultColumn>> {
        // Only queries have a header without running them again.
        let sql = format!("DESCRIBE TABLE ({sql}\n)");
        Ok(super::rows(self, &sql)
            .await?
            .iter()
            .map(|r| ResultColumn {
                name: super::cell(r, 0).to_owned(),
                db_type: super::cell(r, 1).to_owned(),
                kind: kind_of(super::cell(r, 1)),
            })
            .collect())
    }

    async fn ping(&mut self) -> DbResult<()> {
        exec(self, "SELECT 1").await.map(|_| ())
    }

    async fn close(self: Box<Self>) {}
}

fn plain(value: &str) -> String {
    quote_text(value, Flavor::new(DbDriver::Clickhouse))
}

fn unsupported(what: &str) -> Error {
    Error::new(ErrorCode::Unsupported, what)
}

#[async_trait]
impl Driver for Clickhouse {
    fn kind(&self) -> DbDriver {
        DbDriver::Clickhouse
    }

    async fn connect(&self) -> DbResult<Opened> {
        let t = &self.0;
        super::tls::no_ca_mode(t)?;
        let name = super::tls_name(t)?;
        let mut http = reqwest::Client::builder()
            .user_agent("Hostdeck")
            .connect_timeout(Duration::from_secs(15))
            // The tunnel and the local network do not go through the system's proxy.
            .no_proxy();
        let scheme = match t.tls {
            TlsMode::Disabled | TlsMode::Preferred => "http",
            TlsMode::Required => {
                http = http.tls_danger_accept_invalid_certs(true);
                "https"
            }
            TlsMode::VerifyCa | TlsMode::VerifyFull => {
                if let Some(ca) = &t.ca_cert_path {
                    let pem = tokio::fs::read(ca).await.map_err(Error::from)?;
                    let certs = reqwest::Certificate::from_pem_bundle(&pem)
                        .map_err(|_| Error::invalid(format!("not a PEM certificate: {ca}")))?;
                    http = http.tls_certs_only(certs);
                }
                "https"
            }
        };
        // With a tunnel, the certificate is still the one of the real server.
        let mut host = t.address.clone();
        if t.tls == TlsMode::VerifyFull
            && name != t.address
            && let Ok(ip) = t.address.parse::<IpAddr>()
        {
            http = http.resolve(name, SocketAddr::new(ip, t.port));
            host = name.to_owned();
        }
        if host.contains(':') && !host.starts_with('[') {
            host = format!("[{host}]");
        }
        let slot = Slot::default();
        let mut conn = ClickhouseConn {
            http: http.build().map_err(|e| network(&e).error)?,
            url: format!("{scheme}://{host}:{}/", t.port),
            username: t.username.clone(),
            password: t.password.clone(),
            database: t.database.clone().filter(|d| !d.is_empty()),
            session: new_id(),
            read_only: false,
            fixed: true,
            slot: slot.clone(),
        };
        let now = scalar(&mut conn, "SELECT toString(getSetting('readonly'))").await?;
        conn.fixed = now == "1";
        // A user that is already read-only cannot change this option.
        conn.read_only = t.read_only && now == "0";
        Ok(Opened {
            conn: Box::new(conn),
            interrupt: Interrupt::Token(slot),
        })
    }

    async fn flavor(&self, _conn: &mut dyn Conn) -> DbResult<Flavor> {
        Ok(Flavor::new(DbDriver::Clickhouse))
    }

    async fn version(&self, conn: &mut dyn Conn) -> DbResult<String> {
        Ok(format!(
            "ClickHouse {}",
            scalar(conn, "SELECT version()").await?
        ))
    }

    fn read_only_guard(&self, _in_transaction: bool) -> &'static [&'static str] {
        // It goes along with each request.
        &[]
    }

    fn folders(&self) -> (&'static [&'static str], &'static [&'static str]) {
        (&["tables", "views"], &["columns", "indexes", "keys"])
    }

    fn listing_sql(&self, what: Listing, schema: &str, table: &str) -> Option<String> {
        let (s, t) = (plain(schema), plain(table));
        Some(match what {
            Listing::Schemas => "SELECT name, '' FROM system.databases ORDER BY \
                 name IN ('system', 'information_schema', 'INFORMATION_SCHEMA'), name"
                .to_owned(),
            Listing::Tables => format!(
                "SELECT name, engine FROM system.tables WHERE database = {s} \
                 AND engine NOT LIKE '%View' AND NOT is_temporary ORDER BY name"
            ),
            Listing::Views => format!(
                "SELECT name, if(engine = 'MaterializedView', 'materialized', '') FROM system.tables \
                 WHERE database = {s} AND engine LIKE '%View' ORDER BY name"
            ),
            Listing::Columns => format!(
                "SELECT name, concat(type, if(default_kind = '', '', concat(' ', default_kind, ' ', default_expression))) \
                 FROM system.columns WHERE database = {s} AND table = {t} ORDER BY position"
            ),
            Listing::Indexes => format!(
                "SELECT name, concat(type, ' (', expr, ')') FROM system.data_skipping_indices \
                 WHERE database = {s} AND table = {t} ORDER BY name"
            ),
            // They are not unique, but they are what a query needs to know about the table.
            Listing::Keys => format!(
                "SELECT k.1, k.2 FROM (SELECT arrayJoin([('PRIMARY KEY', primary_key), ('ORDER BY', sorting_key), \
                 ('PARTITION BY', partition_key)]) AS k FROM system.tables \
                 WHERE database = {s} AND name = {t}) WHERE k.2 != ''"
            ),
            Listing::Routines => return None,
        })
    }

    fn completion_sql(&self) -> &'static str {
        "SELECT database, table, name FROM system.columns WHERE database = currentDatabase() \
         ORDER BY database, table, position"
    }

    async fn ddl(&self, conn: &mut dyn Conn, schema: Option<&str>, name: &str) -> DbResult<String> {
        let table = qualified(schema, name, DbDriver::Clickhouse);
        let sql = scalar(conn, &format!("SHOW CREATE TABLE {table}")).await?;
        Ok(format!("{sql};"))
    }

    async fn table_info(&self, _: &mut dyn Conn, _: &[String]) -> DbResult<Option<TableInfo>> {
        // Without unique keys or transactions, a row cannot be edited safely.
        Ok(None)
    }

    fn explain(
        &self,
        sql: &str,
        analyze: bool,
        pure: bool,
        _version: &str,
    ) -> Result<ExplainPlan, Error> {
        if analyze {
            return Err(unsupported("ClickHouse has no EXPLAIN ANALYZE"));
        }
        if !pure {
            return Err(unsupported("ClickHouse only explains queries"));
        }
        Ok(ExplainPlan {
            sql: format!("EXPLAIN indexes = 1 {sql}"),
            ..ExplainPlan::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_format() {
        let mut l = Lines::new(true, false);
        let mut read = |s: &str| l.line(s.as_bytes()).ok().flatten();
        assert_eq!(read(r#"["a","b"]"#), None);
        assert_eq!(read(r#"["Nullable(String)","String"]"#), None);
        assert_eq!(
            read(r#"["ᴺᵁᴸᴸ","ᴺᵁᴸᴸ"]"#),
            Some(vec![None, Some(NULL.to_owned())])
        );
        assert_eq!(
            read(r#"["é\n","1"]"#),
            Some(vec![Some("é\n".into()), Some("1".into())])
        );
        assert_eq!(
            read("Code: 395. DB::Exception: Value: boom. (X) (version 25.8)"),
            None
        );
        let e = l.end().expect_err("failed");
        assert_eq!(e.error.message, "Value: boom. (X)");
        assert_eq!(e.error.detail.as_deref(), Some("395"));
    }

    #[test]
    fn kinds() {
        assert_eq!(kind_of("LowCardinality(Nullable(String))"), CellKind::Text);
        assert_eq!(kind_of("Nullable(UInt64)"), CellKind::Integer);
        assert_eq!(kind_of("DateTime64(3, 'UTC')"), CellKind::DateTime);
        assert_eq!(kind_of("Decimal(10, 2)"), CellKind::Decimal);
        assert_eq!(kind_of("Array(Int8)"), CellKind::Other);
    }
}
