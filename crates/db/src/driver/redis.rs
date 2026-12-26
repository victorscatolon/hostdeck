use super::{
    Conn, Driver, ExplainPlan, Interrupt, Item, ItemStream, Listing, Opened, Slot, TableInfo, feed,
    give,
};
use crate::command::arguments;
use crate::error::{DbResult, Fail};
use crate::lexer::Flavor;
use async_trait::async_trait;
use futures::FutureExt;
use futures::future::BoxFuture;
use portopus_core::db::{CellKind, DbTarget, ResultColumn, Row};
use portopus_core::model::DbDriver;
use portopus_core::{Error, ErrorCode, Secret};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufStream};
use tokio::net::TcpStream;

pub(crate) struct Redis(pub DbTarget);

trait Socket: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Socket for T {}

/// Reply in the RESP2 protocol, which every version speaks.
#[derive(Debug, Clone, PartialEq)]
enum Reply {
    Nil,
    Int(i64),
    Text(Vec<u8>),
    Error(String),
    List(Vec<Reply>),
}

const MAX_DEPTH: u32 = 32;
/// Limit of the server itself for a value.
const MAX_TEXT: usize = 512 * 1024 * 1024;
/// Keys shown in the tree of each database.
const TREE_KEYS: usize = 1000;

struct RedisConn {
    socket: BufStream<Box<dyn Socket>>,
    slot: Slot,
}

fn parse(kind: u8, line: &str) -> DbResult<i64> {
    line.parse()
        .map_err(|_| Fail::lost(format!("invalid reply `{}{line}`", char::from(kind))))
}

fn failure(message: &str) -> Fail {
    let (word, _) = message.split_once(' ').unwrap_or((message, ""));
    let code = match word {
        "NOAUTH" | "WRONGPASS" => ErrorCode::AuthFailed,
        "NOPERM" => ErrorCode::PermissionDenied,
        "READONLY" => ErrorCode::ReadOnly,
        _ if message.contains("without any password configured") => ErrorCode::AuthFailed,
        _ => ErrorCode::Database,
    };
    Error::new(code, message).into()
}

impl RedisConn {
    fn read(&mut self, depth: u32) -> BoxFuture<'_, DbResult<Reply>> {
        async move {
            if depth > MAX_DEPTH {
                return Err(Fail::lost("reply with too many levels"));
            }
            let mut line = Vec::new();
            let n = self
                .socket
                .read_until(b'\n', &mut line)
                .await
                .map_err(Fail::lost)?;
            if n == 0 || !line.ends_with(b"\r\n") {
                return Err(Fail::lost("closed by the server"));
            }
            line.truncate(line.len() - 2);
            let kind = line.remove(0);
            let text = String::from_utf8_lossy(&line).into_owned();
            Ok(match kind {
                b'+' => Reply::Text(line),
                b'-' => Reply::Error(text),
                b':' => Reply::Int(parse(kind, &text)?),
                b'$' => match usize::try_from(parse(kind, &text)?) {
                    Err(_) => Reply::Nil,
                    Ok(size) if size > MAX_TEXT => return Err(Fail::lost("value too large")),
                    Ok(size) => {
                        // Grows with what arrives, not with what was announced.
                        let mut body = Vec::new();
                        (&mut self.socket)
                            .take(size as u64 + 2)
                            .read_to_end(&mut body)
                            .await
                            .map_err(Fail::lost)?;
                        if body.len() != size + 2 {
                            return Err(Fail::lost("closed by the server"));
                        }
                        body.truncate(size);
                        Reply::Text(body)
                    }
                },
                b'*' => match usize::try_from(parse(kind, &text)?) {
                    Err(_) => Reply::Nil,
                    Ok(size) => {
                        let mut list = Vec::new();
                        for _ in 0..size {
                            list.push(self.read(depth + 1).await?);
                        }
                        Reply::List(list)
                    }
                },
                _ => return Err(Fail::lost("invalid reply")),
            })
        }
        .boxed()
    }

    async fn write(&mut self, args: &[Vec<u8>]) -> DbResult<()> {
        let mut out = format!("*{}\r\n", args.len()).into_bytes();
        for a in args {
            out.extend_from_slice(format!("${}\r\n", a.len()).as_bytes());
            out.extend_from_slice(a);
            out.extend_from_slice(b"\r\n");
        }
        self.socket.write_all(&out).await.map_err(Fail::lost)
    }

    async fn send(&mut self, args: &[Vec<u8>]) -> DbResult<Reply> {
        self.write(args).await?;
        self.socket.flush().await.map_err(Fail::lost)?;
        match self.read(0).await? {
            Reply::Error(e) => Err(failure(&e)),
            r => Ok(r),
        }
    }

    async fn command(&mut self, args: &[&str]) -> DbResult<Reply> {
        let args: Vec<_> = args.iter().map(|a| a.as_bytes().to_vec()).collect();
        self.send(&args).await
    }

    async fn run(&mut self, line: &str) -> DbResult<(Vec<ResultColumn>, Vec<Row>)> {
        let args = arguments(line)?;
        let names: Vec<String> = args
            .iter()
            .map(|a| String::from_utf8_lossy(a).to_ascii_uppercase())
            .collect();
        let name = names.first().map_or("", String::as_str);
        let stream = [
            "SUBSCRIBE",
            "PSUBSCRIBE",
            "SSUBSCRIBE",
            "MONITOR",
            "SYNC",
            "PSYNC",
            "HELLO",
        ];
        let silent = name == "CLIENT" && names.get(1).is_some_and(|n| n == "REPLY");
        if stream.contains(&name) || silent {
            return Err(Error::new(
                ErrorCode::Unsupported,
                format!("{name} changes the protocol of the connection and is not supported"),
            )
            .into());
        }
        let reply = match name {
            // The tree and the key list, which need more than one command.
            "@KEYS" => self.keys(names.get(1).map_or("0", String::as_str)).await?,
            _ => self.send(&args).await?,
        };
        Ok(table(&names, reply))
    }

    /// First keys of a database, with their types.
    async fn keys(&mut self, db: &str) -> DbResult<Reply> {
        self.command(&["SELECT", db]).await?;
        let mut cursor = "0".to_owned();
        let mut keys: Vec<Vec<u8>> = Vec::new();
        // A sparse database may return many empty pages.
        for _ in 0..100 {
            let reply = self.command(&["SCAN", &cursor, "COUNT", "1000"]).await?;
            let Reply::List(parts) = reply else { break };
            let [Reply::Text(next), Reply::List(page)] = parts.as_slice() else {
                break;
            };
            cursor = String::from_utf8_lossy(next).into_owned();
            keys.extend(page.iter().filter_map(|k| match k {
                Reply::Text(t) => Some(t.clone()),
                _ => None,
            }));
            if cursor == "0" || keys.len() >= TREE_KEYS {
                break;
            }
        }
        keys.sort_unstable();
        // SCAN may repeat a key.
        keys.dedup();
        keys.truncate(TREE_KEYS);
        for k in &keys {
            self.write(&[b"TYPE".to_vec(), k.clone()]).await?;
        }
        self.socket.flush().await.map_err(Fail::lost)?;
        let mut out = Vec::new();
        for k in keys {
            let kind = match self.read(0).await? {
                Reply::Error(_) => Reply::Nil,
                r => r,
            };
            out.push(Reply::Text(k));
            out.push(kind);
        }
        Ok(Reply::List(out))
    }
}

fn json(reply: &Reply) -> serde_json::Value {
    match reply {
        Reply::Nil => serde_json::Value::Null,
        Reply::Int(n) => (*n).into(),
        Reply::Text(t) => super::text(t).into(),
        Reply::Error(e) => e.as_str().into(),
        Reply::List(l) => l.iter().map(json).collect(),
    }
}

fn cell_of(reply: &Reply) -> Option<String> {
    match reply {
        Reply::Nil => None,
        Reply::Int(n) => Some(n.to_string()),
        Reply::Text(t) => Some(super::text(t)),
        Reply::Error(e) => Some(e.clone()),
        Reply::List(_) => Some(json(reply).to_string()),
    }
}

fn column(name: &str, sample: Option<&Reply>) -> ResultColumn {
    let (db_type, kind) = match sample {
        Some(Reply::Int(_)) => ("integer", CellKind::Integer),
        Some(Reply::List(_)) => ("array", CellKind::Json),
        _ => ("string", CellKind::Text),
    };
    ResultColumn {
        name: name.to_owned(),
        db_type: db_type.to_owned(),
        kind,
    }
}

/// Lays a reply out in rows, according to the command.
fn table(names: &[String], reply: Reply) -> (Vec<ResultColumn>, Vec<Row>) {
    let name = names.first().map_or("", String::as_str);
    let has = |w: &str| names.iter().skip(1).any(|n| n == w);
    let list = match reply {
        Reply::List(l) => l,
        Reply::Text(t) if matches!(name, "INFO") => {
            let text = super::text(&t);
            let rows = text
                .lines()
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| vec![Some(k.to_owned()), Some(v.to_owned())])
                .collect();
            return (vec![column("field", None), column("value", None)], rows);
        }
        one => {
            return (
                vec![column("result", Some(&one))],
                vec![vec![cell_of(&one)]],
            );
        }
    };
    let pairs = |list: Vec<Reply>, titles: [&str; 2]| {
        let columns = vec![
            column(titles[0], list.first()),
            column(titles[1], list.get(1)),
        ];
        let rows = list
            .chunks(2)
            .map(|p| vec![cell_of(&p[0]), p.get(1).and_then(cell_of)])
            .collect();
        (columns, rows)
    };
    match name {
        "@KEYS" => pairs(list, ["key", "type"]),
        "HGETALL" => pairs(list, ["field", "value"]),
        "CONFIG" if has("GET") => pairs(list, ["field", "value"]),
        "HRANDFIELD" if has("WITHVALUES") => pairs(list, ["field", "value"]),
        "ZPOPMIN" | "ZPOPMAX" => pairs(list, ["member", "score"]),
        _ if name.starts_with('Z') && has("WITHSCORES") => pairs(list, ["member", "score"]),
        "SCAN" | "SSCAN" | "HSCAN" | "ZSCAN" => {
            let mut parts = list.into_iter();
            let cursor = parts.next().as_ref().and_then(cell_of);
            let items = match parts.next() {
                Some(Reply::List(l)) => l,
                _ => Vec::new(),
            };
            let titles: &[&str] = match name {
                "SCAN" => &["key"],
                "SSCAN" => &["member"],
                "HSCAN" if has("NOVALUES") => &["field"],
                "HSCAN" => &["field", "value"],
                _ => &["member", "score"],
            };
            let columns = std::iter::once("cursor")
                .chain(titles.iter().copied())
                .map(|t| column(t, None))
                .collect();
            let row = |c: &[Reply]| {
                std::iter::once(cursor.clone())
                    .chain(c.iter().map(cell_of))
                    .collect()
            };
            let mut rows: Vec<Row> = items.chunks(titles.len()).map(row).collect();
            if rows.is_empty() {
                // An empty page still has a cursor to go on from.
                rows.push(row(&vec![Reply::Nil; titles.len()]));
            }
            (columns, rows)
        }
        "XRANGE" | "XREVRANGE" => {
            let columns = vec![
                column("id", None),
                ResultColumn {
                    name: "fields".into(),
                    db_type: "map".into(),
                    kind: CellKind::Json,
                },
            ];
            let rows = list
                .iter()
                .map(|entry| match entry {
                    Reply::List(e) => {
                        // In the order they were written; a field may repeat.
                        let fields: Vec<String> = match e.get(1) {
                            Some(Reply::List(f)) => f
                                .chunks(2)
                                .map(|p| {
                                    let key = serde_json::Value::from(cell_of(&p[0]));
                                    format!(
                                        "{key}:{}",
                                        p.get(1).map_or_else(Default::default, json)
                                    )
                                })
                                .collect(),
                            _ => Vec::new(),
                        };
                        let fields = format!("{{{}}}", fields.join(","));
                        vec![e.first().and_then(cell_of), Some(fields)]
                    }
                    other => vec![cell_of(other), None],
                })
                .collect();
            (columns, rows)
        }
        _ => {
            let sample = list.iter().find(|r| **r != Reply::Nil);
            let columns = vec![column("result", sample)];
            (columns, list.iter().map(|r| vec![cell_of(r)]).collect())
        }
    }
}

#[async_trait]
impl Conn for RedisConn {
    fn stream<'a>(&'a mut self, sql: &str, _pure: bool) -> ItemStream<'a> {
        let token = self.slot.arm();
        let line = sql.to_owned();
        feed(move |out| async move {
            let (columns, rows) = tokio::select! {
                biased;
                () = token.cancelled() => {
                    // The reply would arrive in the middle of the next one: the connection ends here.
                    let mut f = Fail::lost("cancelled");
                    f.interrupted = true;
                    return Err(f);
                }
                r = self.run(&line) => r?,
            };
            let deliver = async {
                let mut header = Some(columns);
                for row in rows {
                    if !give(&out, &mut header, row).await {
                        return;
                    }
                }
                let _ = out.send(Item::Done(0)).await;
            };
            tokio::select! {
                biased;
                // The whole reply was read: the connection goes on.
                () = token.cancelled() => Err(Fail::interrupted()),
                () = deliver => Ok(()),
            }
        })
    }

    async fn describe(&mut self, _sql: &str) -> DbResult<Vec<ResultColumn>> {
        Ok(vec![column("result", None)])
    }

    async fn ping(&mut self) -> DbResult<()> {
        self.command(&["PING"]).await.map(|_| ())
    }

    async fn close(mut self: Box<Self>) {
        let _ = self.socket.shutdown().await;
    }
}

fn unsupported(what: &str) -> Error {
    Error::new(ErrorCode::Unsupported, format!("Redis has no {what}"))
}

/// Number in `db3` or `3`.
fn number(db: &str) -> Result<u32, Error> {
    let digits = db.trim().trim_start_matches("db");
    if digits.is_empty() {
        return Ok(0);
    }
    digits
        .parse()
        .map_err(|_| Error::invalid("the Redis database is a number, such as 0"))
}

#[async_trait]
impl Driver for Redis {
    fn kind(&self) -> DbDriver {
        DbDriver::Redis
    }

    async fn connect(&self) -> DbResult<Opened> {
        let t = &self.0;
        let database = number(t.database.as_deref().unwrap_or(""))?;
        let tls = super::tls::connector(t)?;
        let tcp = TcpStream::connect((t.address.as_str(), t.port))
            .await
            .map_err(Fail::lost)?;
        tcp.set_nodelay(true).map_err(Fail::lost)?;
        let socket: Box<dyn Socket> = match tls {
            Some((connector, name)) => {
                let stream = connector
                    .connect(name, tcp)
                    .await
                    .map_err(|e| Error::new(ErrorCode::Network, format!("TLS: {e}")))?;
                Box::new(stream)
            }
            None => Box::new(tcp),
        };
        let slot = Slot::default();
        let mut conn = RedisConn {
            socket: BufStream::new(socket),
            slot: slot.clone(),
        };
        if let Some(password) = t
            .password
            .as_ref()
            .map(Secret::expose)
            .filter(|p| !p.is_empty())
        {
            if t.username.is_empty() {
                conn.command(&["AUTH", password]).await?;
            } else {
                conn.command(&["AUTH", &t.username, password]).await?;
            }
        }
        // Also finds out here that a password is missing.
        conn.command(&["SELECT", &database.to_string()]).await?;
        Ok(Opened {
            conn: Box::new(conn),
            interrupt: Interrupt::Token(slot),
        })
    }

    async fn flavor(&self, _conn: &mut dyn Conn) -> DbResult<Flavor> {
        Ok(Flavor::new(DbDriver::Redis))
    }

    async fn version(&self, conn: &mut dyn Conn) -> DbResult<String> {
        let info = super::rows(conn, "INFO server").await?;
        let of = |k: &str| {
            info.iter()
                .find(|r| super::cell(r, 0) == k)
                .map(|r| super::cell(r, 1).to_owned())
        };
        Ok(match (of("valkey_version"), of("redis_version")) {
            (Some(v), _) => format!("Valkey {v}"),
            (_, Some(v)) => format!("Redis {v}"),
            _ => "Redis".to_owned(),
        })
    }

    fn read_only_guard(&self, _in_transaction: bool) -> &'static [&'static str] {
        &[]
    }

    fn listing_sql(&self, _: Listing, _: &str, _: &str) -> Option<String> {
        None
    }

    fn folders(&self) -> (&'static [&'static str], &'static [&'static str]) {
        (&["tables"], &[])
    }

    async fn listing(
        &self,
        conn: &mut dyn Conn,
        what: Listing,
        schema: &str,
        _table: &str,
    ) -> DbResult<Vec<Row>> {
        match what {
            Listing::Schemas => {
                // "db0:keys=1,expires=0,avg_ttl=0"; empty databases are not there.
                let mut found: Vec<(u32, String)> = super::rows(conn, "INFO keyspace")
                    .await?
                    .iter()
                    .filter_map(|r| {
                        let keys = super::cell(r, 1).split(',').next()?;
                        let n = number(super::cell(r, 0)).ok()?;
                        Some((n, keys.trim_start_matches("keys=").to_owned()))
                    })
                    .collect();
                let own = number(self.0.database.as_deref().unwrap_or(""))?;
                if !found.iter().any(|(n, _)| *n == own) {
                    found.push((own, "0".to_owned()));
                }
                found.sort_unstable();
                Ok(found
                    .into_iter()
                    .map(|(n, keys)| vec![Some(format!("db{n}")), Some(keys)])
                    .collect())
            }
            Listing::Tables => super::rows(conn, &format!("@KEYS {}", number(schema)?)).await,
            _ => Ok(Vec::new()),
        }
    }

    fn completion_sql(&self) -> &'static str {
        ""
    }

    async fn completion_rows(&self, _conn: &mut dyn Conn) -> DbResult<Vec<Row>> {
        Ok(Vec::new())
    }

    async fn ddl(&self, _: &mut dyn Conn, _: Option<&str>, _: &str) -> DbResult<String> {
        Err(unsupported("definitions").into())
    }

    async fn table_info(&self, _: &mut dyn Conn, _: &[String]) -> DbResult<Option<TableInfo>> {
        Ok(None)
    }

    fn explain(&self, _: &str, _: bool, _: bool, _: &str) -> Result<ExplainPlan, Error> {
        Err(unsupported("query plans"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Reply {
        Reply::Text(s.as_bytes().to_vec())
    }

    fn shown(command: &str, reply: Reply) -> (Vec<String>, Vec<Vec<String>>) {
        let names: Vec<String> = command.split(' ').map(str::to_owned).collect();
        let (columns, rows) = table(&names, reply);
        (
            columns.into_iter().map(|c| c.name).collect(),
            rows.into_iter()
                .map(|r| r.into_iter().map(|c| c.unwrap_or("NULL".into())).collect())
                .collect(),
        )
    }

    #[test]
    fn replies_become_rows() {
        let (columns, rows) = shown("GET a", Reply::Nil);
        assert_eq!(
            (columns[0].as_str(), rows),
            ("result", vec![vec!["NULL".to_owned()]])
        );
        let pair = Reply::List(vec![text("f"), text("v"), text("g"), Reply::Int(2)]);
        assert_eq!(shown("HGETALL a", pair.clone()).1, [["f", "v"], ["g", "2"]]);
        assert_eq!(
            shown("ZRANGE a 0 -1 WITHSCORES", pair.clone()).0,
            ["member", "score"]
        );
        assert_eq!(shown("LRANGE a 0 -1", pair.clone()).1.len(), 4);
        let scan = Reply::List(vec![text("17"), Reply::List(vec![text("k")])]);
        assert_eq!(
            shown("SCAN 0", scan),
            (
                vec!["cursor".into(), "key".into()],
                vec![vec!["17".into(), "k".into()]]
            )
        );
        let entry = Reply::List(vec![Reply::List(vec![text("1-0"), pair])]);
        assert_eq!(
            shown("XRANGE a - +", entry).1,
            [["1-0", r#"{"f":"v","g":2}"#]]
        );
        assert_eq!(
            shown("INFO server", text("# Server\r\nredis_version:8.0\r\n")).1,
            [["redis_version", "8.0"]]
        );
        assert_eq!(
            shown(
                "X",
                Reply::List(vec![Reply::List(vec![Reply::Int(1), Reply::Nil])])
            )
            .1,
            [["[1,null]"]]
        );
    }

    #[test]
    fn database_numbers() {
        assert_eq!(number("db3").unwrap(), 3);
        assert_eq!(number("").unwrap(), 0);
        assert!(number("shop").is_err());
    }
}
