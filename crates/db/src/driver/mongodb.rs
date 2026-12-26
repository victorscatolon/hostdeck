use super::shell::{Call, Op, parse};
use super::{
    Conn, Driver, ExplainPlan, Feed, Interrupt, Item, ItemStream, Listing, Opened, Slot, TableInfo,
    feed, give, rows, scalar,
};
use crate::dialect::{float_text, hex};
use crate::error::{DbResult, Fail};
use crate::lexer::Flavor;
use async_trait::async_trait;
use futures::StreamExt;
use mongodb::Client;
use mongodb::bson::spec::BinarySubtype;
use mongodb::bson::{Bson, Document, doc};
use mongodb::error::ErrorKind;
use mongodb::options::{ClientOptions, ServerAddress, Tls, TlsOptions};
use portopus_core::db::{CellKind, DbTarget, ResultColumn, Row};
use portopus_core::model::{DbDriver, TlsMode};
use portopus_core::{Error, ErrorCode, Secret, new_id};
use serde::{Serialize, Serializer};
use std::time::Duration;

pub(crate) struct Mongodb(pub DbTarget);

/// Documents read before deciding the columns.
const SAMPLE: usize = 200;
const OTHER_FIELDS: &str = "…";

impl From<mongodb::error::Error> for Fail {
    fn from(e: mongodb::error::Error) -> Self {
        let plain = |code, message: String| Self::from(Error::new(code, message));
        match e.kind.as_ref() {
            ErrorKind::Command(c) => {
                let code = match c.code {
                    13 | 8000 => ErrorCode::PermissionDenied,
                    18 => ErrorCode::AuthFailed,
                    50 => ErrorCode::Timeout,
                    11601 | 11602 => ErrorCode::Cancelled,
                    _ => ErrorCode::Database,
                };
                let mut f = plain(code, c.message.clone());
                f.error = f.error.with_detail(format!("{} ({})", c.code, c.code_name));
                f
            }
            ErrorKind::Authentication { message, .. } => {
                plain(ErrorCode::AuthFailed, message.clone())
            }
            ErrorKind::InvalidArgument { message, .. } => {
                plain(ErrorCode::InvalidInput, message.clone())
            }
            // The client reconnects by itself, but the user must know that the statement was lost.
            ErrorKind::Io(e) => Self::lost(e),
            ErrorKind::ServerSelection { message, .. }
            | ErrorKind::ConnectionPoolCleared { message, .. }
            | ErrorKind::DnsResolve { message, .. } => Self::lost(message),
            ErrorKind::InvalidTlsConfig { message, .. } => {
                plain(ErrorCode::Network, format!("TLS: {message}"))
            }
            _ => plain(ErrorCode::Database, e.to_string()),
        }
    }
}

/// A value as extended JSON, which the shell reads back. The fields keep the order of the document:
/// in the keys of an index, the order is part of the meaning.
struct Json<'a>(&'a Bson);

impl Serialize for Json<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let tagged = |k: &str, v: String| serde_json::json!({ k: v });
        let other = match self.0 {
            Bson::Document(d) => return s.collect_map(d.iter().map(|(k, v)| (k, Json(v)))),
            Bson::Array(a) => return s.collect_seq(a.iter().map(Json)),
            Bson::String(t) | Bson::Symbol(t) => return s.serialize_str(t),
            Bson::Boolean(b) => return s.serialize_bool(*b),
            Bson::Null | Bson::Undefined => return s.serialize_unit(),
            Bson::Int32(n) => return s.serialize_i32(*n),
            Bson::Int64(n) => return s.serialize_i64(*n),
            Bson::Double(n) if n.is_finite() => return s.serialize_f64(*n),
            Bson::Double(n) => tagged("$numberDouble", number(*n)),
            Bson::ObjectId(id) => tagged("$oid", id.to_hex()),
            Bson::DateTime(_) => tagged("$date", text(self.0)),
            Bson::Decimal128(_) => tagged("$numberDecimal", text(self.0)),
            Bson::Binary(b) if b.subtype == BinarySubtype::Uuid => tagged("$uuid", text(self.0)),
            other => other.clone().into_relaxed_extjson(),
        };
        other.serialize(s)
    }
}

fn json(value: &Bson) -> String {
    serde_json::to_string(&Json(value)).unwrap_or_default()
}

fn number(n: f64) -> String {
    if n.is_infinite() {
        return if n > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    float_text(n.to_string(), format!("{n:e}"), n.abs())
}

fn text(value: &Bson) -> String {
    match value {
        Bson::String(s) | Bson::Symbol(s) | Bson::JavaScriptCode(s) => s.clone(),
        Bson::Double(n) => number(*n),
        Bson::Int32(n) => n.to_string(),
        Bson::Int64(n) => n.to_string(),
        Bson::Boolean(b) => b.to_string(),
        Bson::ObjectId(id) => id.to_hex(),
        Bson::Decimal128(d) => d.to_string(),
        Bson::DateTime(d) => d
            .try_to_rfc3339_string()
            .unwrap_or_else(|_| d.timestamp_millis().to_string()),
        Bson::Binary(b) => match (b.subtype, <[u8; 16]>::try_from(b.bytes.as_slice())) {
            (BinarySubtype::Uuid, Ok(bytes)) => mongodb::bson::Uuid::from_bytes(bytes).to_string(),
            _ => hex(&b.bytes),
        },
        Bson::RegularExpression(r) => format!("/{}/{}", r.pattern.as_str(), r.options.as_str()),
        Bson::Document(_) | Bson::Array(_) => json(value),
        other => other.to_string(),
    }
}

fn cell(value: Option<&Bson>) -> Option<String> {
    match value {
        None | Some(Bson::Null | Bson::Undefined) => None,
        Some(v) => Some(text(v)),
    }
}

fn type_of(value: &Bson) -> (&'static str, CellKind) {
    match value {
        Bson::Double(_) => ("double", CellKind::Float),
        Bson::String(_) => ("string", CellKind::Text),
        Bson::Array(_) => ("array", CellKind::Json),
        Bson::Document(_) => ("object", CellKind::Json),
        Bson::Boolean(_) => ("bool", CellKind::Boolean),
        Bson::Null | Bson::Undefined => ("null", CellKind::Other),
        Bson::RegularExpression(_) => ("regex", CellKind::Other),
        Bson::Int32(_) => ("int", CellKind::Integer),
        Bson::Int64(_) => ("long", CellKind::Integer),
        Bson::Binary(b) if b.subtype == BinarySubtype::Uuid => ("uuid", CellKind::Other),
        Bson::Binary(_) => ("binData", CellKind::Binary),
        Bson::ObjectId(_) => ("objectId", CellKind::Other),
        Bson::DateTime(_) => ("date", CellKind::DateTime),
        Bson::Decimal128(_) => ("decimal", CellKind::Decimal),
        Bson::Timestamp(_) => ("timestamp", CellKind::Other),
        _ => ("other", CellKind::Other),
    }
}

/// Columns of a set of documents: the union of their fields, in the order they show up.
fn columns(docs: &[Document]) -> Vec<ResultColumn> {
    let mut out: Vec<ResultColumn> = Vec::new();
    for d in docs {
        for (i, (k, v)) in d.iter().enumerate() {
            let (db_type, kind) = type_of(v);
            match out.iter_mut().find(|c| c.name == *k) {
                Some(c) if db_type == "null" || c.db_type == db_type => {}
                Some(c) if c.db_type == "null" => {
                    c.db_type = db_type.to_owned();
                    c.kind = kind;
                }
                Some(c) => {
                    c.db_type = "mixed".to_owned();
                    c.kind = CellKind::Other;
                }
                None => {
                    // Keeps the neighbourhood of the document that brought the field.
                    let at = d
                        .keys()
                        .take(i)
                        .filter_map(|p| out.iter().position(|c| c.name == *p))
                        .last()
                        .map_or(0, |n| n + 1);
                    out.insert(
                        at,
                        ResultColumn {
                            name: k.clone(),
                            db_type: db_type.to_owned(),
                            kind,
                        },
                    );
                }
            }
        }
    }
    out
}

/// Lays documents out in rows. Fields that only show up after the sample go into the last column.
struct Rows<'a> {
    out: &'a Feed,
    pending: Vec<Document>,
    names: Vec<String>,
    header: Option<Vec<ResultColumn>>,
    started: bool,
}

impl<'a> Rows<'a> {
    fn new(out: &'a Feed) -> Self {
        Self {
            out,
            pending: Vec::new(),
            names: Vec::new(),
            header: None,
            started: false,
        }
    }

    async fn start(&mut self, more: bool) -> bool {
        self.started = true;
        let mut columns = columns(&self.pending);
        self.names = columns.iter().map(|c| c.name.clone()).collect();
        if more {
            columns.push(ResultColumn {
                name: OTHER_FIELDS.to_owned(),
                db_type: "object".to_owned(),
                kind: CellKind::Json,
            });
        }
        let width = columns.len();
        self.header = Some(columns);
        for d in std::mem::take(&mut self.pending) {
            if !self.row(&d, width).await {
                return false;
            }
        }
        true
    }

    async fn row(&mut self, d: &Document, width: usize) -> bool {
        let mut row: Row = self.names.iter().map(|n| cell(d.get(n))).collect();
        if width > row.len() {
            let other: Document = d
                .iter()
                .filter(|(k, _)| !self.names.contains(k))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            row.push((!other.is_empty()).then(|| json(&Bson::Document(other))));
        }
        give(self.out, &mut self.header, row).await
    }

    /// `false` when nobody is reading any more.
    async fn push(&mut self, d: Document) -> bool {
        if self.started {
            return self.row(&d, self.names.len() + 1).await;
        }
        self.pending.push(d);
        self.pending.len() < SAMPLE || self.start(true).await
    }

    async fn finish(mut self) {
        if !self.started && !self.pending.is_empty() && !self.start(false).await {
            return;
        }
        let _ = self.out.send(Item::Done(0)).await;
    }
}

struct MongoConn {
    client: Client,
    database: String,
    slot: Slot,
}

fn bad<T>(message: impl Into<String>) -> DbResult<T> {
    Err(Error::invalid(message.into()).into())
}

/// Fields that only matter to the driver.
fn clean(mut reply: Document) -> Document {
    for k in ["ok", "$clusterTime", "operationTime"] {
        reply.remove(k);
    }
    reply
}

fn index_name(keys: &Document) -> String {
    let parts: Vec<String> = keys
        .iter()
        .map(|(k, v)| format!("{k}_{}", text(v)))
        .collect();
    parts.join("_")
}

fn index_detail(index: &Document) -> String {
    let keys = index.get_document("key").map_or_else(
        |_| String::new(),
        |k| {
            let parts: Vec<String> = k
                .iter()
                .map(|(k, v)| match v {
                    Bson::Int32(1) => k.clone(),
                    v => format!("{k}: {}", text(v)),
                })
                .collect();
            parts.join(", ")
        },
    );
    let unique = index.get_bool("unique").unwrap_or(false);
    format!("{}({keys})", if unique { "UNIQUE " } else { "" })
}

fn document(call: &Call, i: usize) -> DbResult<Option<Document>> {
    match call.args.get(i) {
        None | Some(Bson::Null | Bson::Undefined) => Ok(None),
        Some(Bson::Document(d)) => Ok(Some(d.clone())),
        Some(_) => bad(format!(
            "{}: argument {} must be an object",
            call.name,
            i + 1
        )),
    }
}

fn required(call: &Call, i: usize) -> DbResult<Document> {
    match document(call, i)? {
        Some(d) => Ok(d),
        None => bad(format!("{}: argument {} is missing", call.name, i + 1)),
    }
}

fn pipeline(call: &Call) -> DbResult<Vec<Bson>> {
    match call.args.first() {
        None => Ok(Vec::new()),
        Some(Bson::Array(a)) => Ok(a.clone()),
        // Also accepted as separate stages.
        Some(Bson::Document(_)) => Ok(call.args.clone()),
        Some(_) => bad(format!("{}: expected a list of stages", call.name)),
    }
}

/// `find` command with the modifiers of the chain. The second value is what to do with it.
fn find_command(collection: &str, call: &Call, chain: &[Call]) -> DbResult<(Document, Ending)> {
    let mut command = doc! { "find": collection };
    if let Some(filter) = document(call, 0)? {
        command.insert("filter", filter);
    }
    if let Some(p) = document(call, 1)? {
        command.insert("projection", p);
    }
    let one = call.name == "findOne";
    let mut ending = Ending::Read;
    for c in chain {
        let value = || match c.args.first() {
            Some(v) => Ok(v.clone()),
            None => bad(format!("{}: missing argument", c.name)),
        };
        match c.name.as_str() {
            "sort" | "limit" | "skip" | "hint" | "collation" | "maxTimeMS" | "min" | "max"
            | "batchSize" => {
                command.insert(c.name.clone(), value()?);
            }
            "projection" | "project" => {
                command.insert("projection", value()?);
            }
            "allowDiskUse" => {
                command.insert("allowDiskUse", true);
            }
            "count" | "size" => ending = Ending::Count,
            "explain" => ending = Ending::Explain,
            "toArray" | "pretty" => {}
            other => return bad(format!("find: `{other}` is not supported")),
        }
    }
    if one {
        command.insert("limit", 1);
        command.insert("singleBatch", true);
    }
    Ok((command, ending))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ending {
    Read,
    Count,
    Explain,
}

fn merge(command: &mut Document, options: Option<Document>, allowed: &[&str]) -> DbResult<()> {
    for (k, v) in options.unwrap_or_default() {
        if !allowed.contains(&k.as_str()) {
            return bad(format!("option `{k}` is not supported"));
        }
        command.insert(k, v);
    }
    Ok(())
}

const UPDATE_OPTIONS: &[&str] = &["upsert", "arrayFilters", "collation", "hint"];

/// Command of a method that writes.
fn write_command(collection: &str, call: &Call) -> DbResult<Document> {
    let operators = |u: &Bson| match u {
        Bson::Array(_) => true,
        Bson::Document(d) => !d.is_empty() && d.keys().all(|k| k.starts_with('$')),
        _ => false,
    };
    let change = |i: usize| match call.args.get(i) {
        Some(u) => Ok(u.clone()),
        None => bad(format!("{}: argument {} is missing", call.name, i + 1)),
    };
    let name = call.name.as_str();
    Ok(match name {
        "insertOne" => doc! { "insert": collection, "documents": [required(call, 0)?] },
        "insert" | "insertMany" => {
            let documents = match call.args.first() {
                Some(Bson::Array(a)) => a.clone(),
                Some(d @ Bson::Document(_)) if name == "insert" => vec![d.clone()],
                _ => return bad(format!("{name}: expected a list of documents")),
            };
            let mut c = doc! { "insert": collection, "documents": documents };
            merge(&mut c, document(call, 1)?, &["ordered"])?;
            c
        }
        "updateOne" | "updateMany" | "replaceOne" => {
            let u = change(1)?;
            // An object without operators would replace the whole document.
            if (name == "replaceOne") == operators(&u) {
                return bad(if name == "replaceOne" {
                    "replaceOne: the new document cannot have operators such as $set"
                } else {
                    "the update needs operators such as $set; to change the whole document, use replaceOne"
                });
            }
            let mut one = doc! { "q": required(call, 0)?, "u": u, "multi": name == "updateMany" };
            merge(&mut one, document(call, 2)?, UPDATE_OPTIONS)?;
            doc! { "update": collection, "updates": [one] }
        }
        "deleteOne" | "deleteMany" | "remove" => {
            let one = match (name, call.args.get(1)) {
                ("deleteOne", _) | ("remove", Some(Bson::Boolean(true))) => 1,
                _ => 0,
            };
            let mut d = doc! { "q": required(call, 0)?, "limit": one };
            if name != "remove" {
                merge(&mut d, document(call, 1)?, &["collation", "hint"])?;
            }
            doc! { "delete": collection, "deletes": [d] }
        }
        "findOneAndUpdate" | "findOneAndReplace" | "findOneAndDelete" => {
            let mut c = doc! { "findAndModify": collection, "query": required(call, 0)? };
            let at = if name == "findOneAndDelete" {
                c.insert("remove", true);
                1
            } else {
                let u = change(1)?;
                if (name == "findOneAndReplace") == operators(&u) {
                    return bad(format!("{name}: invalid second argument"));
                }
                c.insert("update", u);
                2
            };
            for (k, v) in document(call, at)?.unwrap_or_default() {
                match k.as_str() {
                    "returnDocument" => c.insert("new", v.as_str() == Some("after")),
                    "returnNewDocument" => c.insert("new", v),
                    "projection" => c.insert("fields", v),
                    "sort" | "upsert" | "arrayFilters" | "collation" | "hint" => c.insert(k, v),
                    _ => return bad(format!("option `{k}` is not supported")),
                };
            }
            c
        }
        "createIndex" => {
            let keys = required(call, 0)?;
            let mut index = document(call, 1)?.unwrap_or_default();
            if !index.contains_key("name") {
                index.insert("name", index_name(&keys));
            }
            index.insert("key", keys);
            doc! { "createIndexes": collection, "indexes": [index] }
        }
        "dropIndex" => doc! { "dropIndexes": collection, "index": change(0)? },
        "dropIndexes" => {
            let which = call.args.first().cloned();
            doc! { "dropIndexes": collection, "index": which.unwrap_or_else(|| "*".into()) }
        }
        "drop" => doc! { "drop": collection },
        other => return bad(format!("`{other}` is not a supported method")),
    })
}

/// Rows changed, according to the reply.
fn affected(reply: &Document) -> u64 {
    let of = |k: &str| match reply.get(k) {
        Some(Bson::Int32(n)) => u64::try_from(*n).unwrap_or(0),
        Some(Bson::Int64(n)) => u64::try_from(*n).unwrap_or(0),
        Some(Bson::Double(n)) => *n as u64,
        _ => 0,
    };
    if reply.contains_key("nModified") {
        let created = reply.get_array("upserted").map_or(0, Vec::len);
        of("nModified") + created as u64
    } else {
        of("n")
    }
}

impl MongoConn {
    fn db(&self, name: Option<&str>) -> mongodb::Database {
        self.client.database(name.unwrap_or(&self.database))
    }

    async fn command(&self, db: Option<&str>, command: Document) -> DbResult<Document> {
        let reply = self.db(db).run_command(command).await?;
        // A write reports its failures inside a successful reply.
        let first = |k: &str| {
            reply
                .get_array(k)
                .ok()
                .and_then(|l| l.first()?.as_document().cloned())
        };
        let failed =
            first("writeErrors").or_else(|| reply.get_document("writeConcernError").ok().cloned());
        if let Some(e) = failed {
            let done = affected(&reply);
            let mut message = e.get_str("errmsg").unwrap_or("write failed").to_owned();
            if done > 0 {
                message.push_str(&format!(
                    "\n({done} documents were written before the failure)"
                ));
            }
            return Err(Error::new(ErrorCode::Database, message).into());
        }
        Ok(reply)
    }

    async fn cursor(&self, db: Option<&str>, command: Document, out: &Feed) -> DbResult<()> {
        let mut cursor = self.db(db).run_cursor_command(command).await?;
        let mut rows = Rows::new(out);
        while let Some(d) = cursor.next().await {
            if !rows.push(d?).await {
                return Ok(());
            }
        }
        rows.finish().await;
        Ok(())
    }

    async fn one(&self, d: Document, out: &Feed) -> DbResult<()> {
        let mut rows = Rows::new(out);
        rows.push(d).await;
        rows.finish().await;
        Ok(())
    }

    async fn pairs(out: &Feed, titles: [&str; 2], rows: Vec<Row>) -> DbResult<()> {
        let mut header = Some(
            titles
                .iter()
                .map(|t| ResultColumn {
                    name: (*t).to_owned(),
                    db_type: "string".to_owned(),
                    kind: CellKind::Text,
                })
                .collect(),
        );
        for r in rows {
            if !give(out, &mut header, r).await {
                break;
            }
        }
        let _ = out.send(Item::Done(0)).await;
        Ok(())
    }

    async fn collect(&self, db: Option<&str>, command: Document) -> DbResult<Vec<Document>> {
        let mut cursor = self.db(db).run_cursor_command(command).await?;
        let mut out = Vec::new();
        while let Some(d) = cursor.next().await {
            out.push(d?);
        }
        Ok(out)
    }

    async fn run(&mut self, src: &str, id: &str, out: &Feed) -> DbResult<()> {
        match parse(src)? {
            Op::Use(name) => {
                self.database = name;
                let _ = out.send(Item::Done(0)).await;
                Ok(())
            }
            Op::ShowDatabases => {
                let reply = self
                    .command(Some("admin"), doc! { "listDatabases": 1 })
                    .await?;
                let mut rows = Rows::new(out);
                for d in reply.get_array("databases").cloned().unwrap_or_default() {
                    if let Bson::Document(d) = d {
                        rows.push(d).await;
                    }
                }
                rows.finish().await;
                Ok(())
            }
            Op::ShowCollections => self.collections(None, None, out).await,
            Op::Command(d) => self.raw(None, d, out).await,
            Op::Database { db, call } => self.database_call(db.as_deref(), &call, out).await,
            Op::Collection {
                db,
                name,
                call,
                chain,
            } => {
                self.collection_call(db.as_deref(), &name, &call, &chain, id, out)
                    .await
            }
        }
    }

    async fn raw(&self, db: Option<&str>, command: Document, out: &Feed) -> DbResult<()> {
        let name = command.keys().next().cloned().unwrap_or_default();
        if ["find", "aggregate", "listIndexes", "listCollections"].contains(&name.as_str()) {
            return self.cursor(db, command, out).await;
        }
        let writes = ["insert", "update", "delete"].contains(&name.as_str());
        let reply = self.command(db, command).await?;
        if writes {
            let _ = out.send(Item::Done(affected(&reply))).await;
            return Ok(());
        }
        self.one(clean(reply), out).await
    }

    async fn collections(
        &self,
        db: Option<&str>,
        filter: Option<Document>,
        out: &Feed,
    ) -> DbResult<()> {
        let mut found = self
            .collect(
                db,
                doc! { "listCollections": 1, "filter": filter.unwrap_or_default() },
            )
            .await?;
        found.sort_by(|a, b| a.get_str("name").ok().cmp(&b.get_str("name").ok()));
        let rows = found
            .iter()
            .map(|d| vec![cell(d.get("name")), cell(d.get("type"))])
            .collect();
        Self::pairs(out, ["name", "type"], rows).await
    }

    async fn database_call(&self, db: Option<&str>, call: &Call, out: &Feed) -> DbResult<()> {
        let name = |i: usize| match call.args.get(i) {
            Some(Bson::String(s)) => Ok(s.clone()),
            _ => bad(format!("{}: argument {} must be a name", call.name, i + 1)),
        };
        let command = match call.name.as_str() {
            "runCommand" | "adminCommand" => {
                let d = match call.args.first() {
                    Some(Bson::Document(d)) => d.clone(),
                    Some(Bson::String(s)) => doc! { s.clone(): 1 },
                    _ => return bad(format!("{}: expected a command", call.name)),
                };
                let db = if call.name == "adminCommand" {
                    Some("admin")
                } else {
                    db
                };
                return self.raw(db, d, out).await;
            }
            "getCollectionNames" => return self.collections(db, None, out).await,
            "getCollectionInfos" => return self.collections(db, document(call, 0)?, out).await,
            "aggregate" => {
                let c = doc! { "aggregate": 1, "pipeline": pipeline(call)?, "cursor": {} };
                return self.cursor(db, c, out).await;
            }
            "getName" => {
                let name = db.unwrap_or(&self.database);
                return self.one(doc! { "result": name }, out).await;
            }
            "createCollection" => {
                let mut c = doc! { "create": name(0)? };
                c.extend(document(call, 1)?.unwrap_or_default());
                c
            }
            "createView" => {
                let stages = match call.args.get(2) {
                    Some(Bson::Array(a)) => a.clone(),
                    _ => return bad("createView: expected name, source and a list of stages"),
                };
                doc! { "create": name(0)?, "viewOn": name(1)?, "pipeline": stages }
            }
            "dropDatabase" => doc! { "dropDatabase": 1 },
            "stats" => doc! { "dbStats": 1 },
            "serverStatus" => doc! { "serverStatus": 1 },
            "hello" => doc! { "hello": 1 },
            "version" => {
                let reply = self.command(db, doc! { "buildInfo": 1 }).await?;
                let version = reply.get_str("version").unwrap_or("").to_owned();
                return self.one(doc! { "result": version }, out).await;
            }
            other => return bad(format!("db.{other}() is not supported; use db.runCommand")),
        };
        let reply = clean(self.command(db, command).await?);
        if reply.is_empty() {
            let _ = out.send(Item::Done(0)).await;
            return Ok(());
        }
        self.one(reply, out).await
    }

    async fn collection_call(
        &self,
        db: Option<&str>,
        collection: &str,
        call: &Call,
        chain: &[Call],
        id: &str,
        out: &Feed,
    ) -> DbResult<()> {
        let reads = ["find", "findOne", "aggregate"].contains(&call.name.as_str());
        if !reads && let Some(c) = chain.first() {
            return bad(format!("`{}` cannot follow {}", c.name, call.name));
        }
        let explain = |c: Document| doc! { "explain": c, "verbosity": "queryPlanner" };
        match call.name.as_str() {
            "find" | "findOne" => {
                let (mut c, ending) = find_command(collection, call, chain)?;
                match ending {
                    Ending::Read => {
                        c.insert("comment", id);
                        self.cursor(db, c, out).await
                    }
                    Ending::Explain => {
                        let reply = self.command(db, explain(c)).await?;
                        self.one(clean(reply), out).await
                    }
                    Ending::Count => {
                        let mut count = doc! { "count": collection };
                        for (from, to) in [
                            ("filter", "query"),
                            ("limit", "limit"),
                            ("skip", "skip"),
                            ("hint", "hint"),
                        ] {
                            if let Some(v) = c.remove(from) {
                                count.insert(to, v);
                            }
                        }
                        self.count(db, count, out).await
                    }
                }
            }
            "aggregate" => {
                let mut c =
                    doc! { "aggregate": collection, "pipeline": pipeline(call)?, "cursor": {} };
                if matches!(call.args.first(), Some(Bson::Array(_))) {
                    let known = ["allowDiskUse", "collation", "hint", "let", "maxTimeMS"];
                    merge(&mut c, document(call, 1)?, &known)?;
                }
                for m in chain {
                    match m.name.as_str() {
                        "toArray" | "pretty" => {}
                        "explain" => {
                            let reply = self.command(db, explain(c)).await?;
                            return self.one(clean(reply), out).await;
                        }
                        other => return bad(format!("aggregate: `{other}` is not supported")),
                    }
                }
                c.insert("comment", id);
                self.cursor(db, c, out).await
            }
            "count" | "countDocuments" | "estimatedDocumentCount" => {
                let mut c = doc! { "count": collection };
                if let Some(q) = document(call, 0)? {
                    c.insert("query", q);
                }
                merge(
                    &mut c,
                    document(call, 1)?,
                    &["limit", "skip", "hint", "collation"],
                )?;
                self.count(db, c, out).await
            }
            "distinct" => {
                let Some(Bson::String(field)) = call.args.first() else {
                    return bad("distinct: expected a field name");
                };
                let mut c = doc! { "distinct": collection, "key": field };
                if let Some(q) = document(call, 1)? {
                    c.insert("query", q);
                }
                let reply = self.command(db, c).await?;
                let mut rows = Rows::new(out);
                for v in reply.get_array("values").cloned().unwrap_or_default() {
                    if !rows.push(doc! { field: v }).await {
                        return Ok(());
                    }
                }
                rows.finish().await;
                Ok(())
            }
            "getIndexes" => {
                self.cursor(db, doc! { "listIndexes": collection }, out)
                    .await
            }
            "stats" => {
                let reply = self.command(db, doc! { "collStats": collection }).await?;
                self.one(clean(reply), out).await
            }
            "renameCollection" => {
                let Some(Bson::String(to)) = call.args.first() else {
                    return bad("renameCollection: expected the new name");
                };
                let db = db.unwrap_or(&self.database);
                let c = doc! {
                    "renameCollection": format!("{db}.{collection}"),
                    "to": format!("{db}.{to}"),
                    "dropTarget": call.args.get(1) == Some(&Bson::Boolean(true)),
                };
                self.command(Some("admin"), c).await?;
                let _ = out.send(Item::Done(0)).await;
                Ok(())
            }
            // For the tree and "show definition"; they are not part of the shell.
            "_fields" => {
                let docs = self
                    .collect(
                        db,
                        doc! { "find": collection, "limit": 100, "singleBatch": true },
                    )
                    .await?;
                let rows = columns(&docs)
                    .into_iter()
                    .map(|c| vec![Some(c.name), Some(c.db_type)])
                    .collect();
                Self::pairs(out, ["name", "type"], rows).await
            }
            "_indexes" => {
                let rows = self
                    .collect(db, doc! { "listIndexes": collection })
                    .await?
                    .iter()
                    .map(|i| vec![cell(i.get("name")), Some(index_detail(i))])
                    .collect();
                Self::pairs(out, ["name", "keys"], rows).await
            }
            "_definition" => {
                let sql = self.definition(db, collection).await?;
                self.one(doc! { "definition": sql }, out).await
            }
            name => {
                let c = write_command(collection, call)?;
                let reply = self.command(db, c).await?;
                if name.starts_with("findOneAnd") {
                    let mut rows = Rows::new(out);
                    if let Some(Bson::Document(d)) = reply.get("value") {
                        rows.push(d.clone()).await;
                    }
                    rows.finish().await;
                    return Ok(());
                }
                let _ = out.send(Item::Done(affected(&reply))).await;
                Ok(())
            }
        }
    }

    async fn count(&self, db: Option<&str>, command: Document, out: &Feed) -> DbResult<()> {
        let reply = self.command(db, command).await?;
        let n = reply.get("n").cloned().unwrap_or(Bson::Int32(0));
        self.one(doc! { "count": n }, out).await
    }

    /// Statements that create the collection again, without its documents.
    async fn definition(&self, db: Option<&str>, collection: &str) -> DbResult<String> {
        let found = self
            .collect(
                db,
                doc! { "listCollections": 1, "filter": { "name": collection } },
            )
            .await?;
        let Some(info) = found.first() else {
            return Err(Error::not_found(format!("collection {collection}")).into());
        };
        let pretty = |v: &Bson| serde_json::to_string_pretty(&Json(v)).unwrap_or_default();
        let name = quoted(collection);
        let options = info.get_document("options").cloned().unwrap_or_default();
        if info.get_str("type").is_ok_and(|t| t == "view") {
            return Ok(format!(
                "db.createView({name}, {}, {});",
                pretty(options.get("viewOn").unwrap_or(&Bson::Null)),
                pretty(options.get("pipeline").unwrap_or(&Bson::Null))
            ));
        }
        let mut out = if options.is_empty() {
            format!("db.createCollection({name});")
        } else {
            format!(
                "db.createCollection({name}, {});",
                pretty(&Bson::Document(options))
            )
        };
        for mut index in self.collect(db, doc! { "listIndexes": collection }).await? {
            // Created along with the collection.
            if index.get_str("name").is_ok_and(|n| n == "_id_") {
                continue;
            }
            index.remove("v");
            index.remove("ns");
            let keys = index.remove("key").unwrap_or(Bson::Null);
            out.push_str(&format!(
                "\ndb.getCollection({name}).createIndex({}, {});",
                json(&keys),
                json(&Bson::Document(index))
            ));
        }
        Ok(out)
    }
}

fn quoted(name: &str) -> String {
    serde_json::Value::from(name).to_string()
}

/// Stops on the server what was left running. Without permission to see its own operations, the
/// server ends it alone when the next batch is not requested.
async fn kill(client: Client, id: String) {
    let admin = client.database("admin");
    let command = doc! {
        "aggregate": 1,
        "pipeline": [{ "$currentOp": { "allUsers": false } }, { "$match": { "command.comment": &id } }],
        "cursor": {},
    };
    let Ok(mut found) = admin.run_cursor_command(command).await else {
        return;
    };
    while let Some(Ok(op)) = found.next().await {
        if let Some(opid) = op.get("opid") {
            let _ = admin
                .run_command(doc! { "killOp": 1, "op": opid.clone() })
                .await;
        }
    }
}

#[async_trait]
impl Conn for MongoConn {
    fn stream<'a>(&'a mut self, sql: &str, _pure: bool) -> ItemStream<'a> {
        let token = self.slot.arm();
        let sql = sql.to_owned();
        let id = format!("portopus {}", new_id());
        feed(move |out| async move {
            let outcome = tokio::select! {
                biased;
                () = token.cancelled() => None,
                r = self.run(&sql, &id, &out) => Some(r),
            };
            match outcome {
                Some(r) => r,
                None => {
                    // Dropping the cursor already closes it; this is for what was still computing.
                    let _ =
                        tokio::time::timeout(Duration::from_secs(5), kill(self.client.clone(), id))
                            .await;
                    Err(Fail::interrupted())
                }
            }
        })
    }

    async fn describe(&mut self, sql: &str) -> DbResult<Vec<ResultColumn>> {
        let reads = matches!(
            parse(sql),
            Ok(Op::Collection { call, .. }) if ["find", "findOne", "aggregate"].contains(&call.name.as_str())
        );
        // An empty result has no fields to show, but the grid needs a column.
        Ok(if reads {
            columns(&[doc! { "_id": Bson::Null }])
        } else {
            Vec::new()
        })
    }

    async fn ping(&mut self) -> DbResult<()> {
        self.command(Some("admin"), doc! { "ping": 1 })
            .await
            .map(|_| ())
    }

    async fn close(self: Box<Self>) {
        self.client.shutdown().await;
    }
}

impl Mongodb {
    async fn options(&self) -> DbResult<ClientOptions> {
        let t = &self.0;
        super::tls::no_ca_mode(t)?;
        let name = super::tls_name(t)?;
        let mut options = if t.address.contains("://") {
            // A full connection string, as Atlas gives it. The address is not a secret for the rest
            // of the app: it shows up in lists and in the logs.
            if t.address.contains('@') {
                return bad(
                    "put the username and the password in their own fields, not in the address",
                );
            }
            if t.server_name.is_some() {
                return bad(
                    "a connection string cannot go through an SSH tunnel; use the server address",
                );
            }
            ClientOptions::parse(&t.address).await?
        } else {
            let mut o = ClientOptions::default();
            o.hosts = vec![ServerAddress::Tcp {
                host: t.address.clone(),
                port: Some(t.port),
            }];
            // One server, even when it belongs to a replica set with names only it can resolve.
            o.direct_connection = Some(true);
            o
        };
        if !t.username.is_empty() {
            let mut credential = options.credential.take().unwrap_or_default();
            credential.username = Some(t.username.clone());
            credential.password = t.password.as_ref().map(|p| p.expose().to_owned());
            options.credential = Some(credential);
        } else if let (Some(c), Some(p)) = (&mut options.credential, &t.password) {
            c.password = Some(Secret::expose(p).to_owned());
        }
        match t.tls {
            // The connection string may ask for TLS by itself.
            TlsMode::Disabled | TlsMode::Preferred => {}
            TlsMode::Required => {
                let mut tls = TlsOptions::default();
                tls.allow_invalid_certificates = Some(true);
                options.tls = Some(Tls::Enabled(tls));
            }
            TlsMode::VerifyCa | TlsMode::VerifyFull => {
                if name != t.address && !t.address.contains("://") {
                    return Err(Error::new(
                        ErrorCode::Unsupported,
                        "MongoDB cannot verify the certificate through an SSH tunnel; use \"required\"",
                    )
                    .into());
                }
                let mut tls = TlsOptions::default();
                tls.ca_file_path = t.ca_cert_path.as_ref().map(Into::into);
                options.tls = Some(Tls::Enabled(tls));
            }
        }
        options.app_name = Some("Portopus".to_owned());
        options.connect_timeout = Some(Duration::from_secs(15));
        options.server_selection_timeout = Some(Duration::from_secs(15));
        options.max_pool_size = Some(3);
        Ok(options)
    }

    fn collection(schema: &str, table: &str, method: &str) -> String {
        format!(
            "db.getSiblingDB({}).getCollection({}).{method}()",
            quoted(schema),
            quoted(table)
        )
    }
}

#[async_trait]
impl Driver for Mongodb {
    fn kind(&self) -> DbDriver {
        DbDriver::Mongodb
    }

    async fn connect(&self) -> DbResult<Opened> {
        let options = self.options().await?;
        let database = self
            .0
            .database
            .clone()
            .filter(|d| !d.is_empty())
            .or_else(|| options.default_database.clone())
            .unwrap_or_else(|| "test".to_owned());
        let slot = Slot::default();
        let mut conn = MongoConn {
            client: Client::with_options(options)?,
            database,
            slot: slot.clone(),
        };
        // The client connects on the first command.
        conn.ping().await?;
        Ok(Opened {
            conn: Box::new(conn),
            interrupt: Interrupt::Token(slot),
        })
    }

    async fn flavor(&self, _conn: &mut dyn Conn) -> DbResult<Flavor> {
        Ok(Flavor::new(DbDriver::Mongodb))
    }

    async fn version(&self, conn: &mut dyn Conn) -> DbResult<String> {
        Ok(format!("MongoDB {}", scalar(conn, "db.version()").await?))
    }

    fn read_only_guard(&self, _in_transaction: bool) -> &'static [&'static str] {
        &[]
    }

    fn folders(&self) -> (&'static [&'static str], &'static [&'static str]) {
        (&["tables", "views"], &["columns", "indexes"])
    }

    fn listing_sql(&self, what: Listing, schema: &str, table: &str) -> Option<String> {
        let infos = |kind: &str| {
            format!(
                "db.getSiblingDB({}).getCollectionInfos({{ type: {kind} }})",
                quoted(schema)
            )
        };
        match what {
            Listing::Tables => Some(infos("{ $ne: 'view' }")),
            Listing::Views => Some(infos("'view'")),
            Listing::Columns => Some(Self::collection(schema, table, "_fields")),
            Listing::Indexes => Some(Self::collection(schema, table, "_indexes")),
            Listing::Schemas | Listing::Routines | Listing::Keys => None,
        }
    }

    async fn listing(
        &self,
        conn: &mut dyn Conn,
        what: Listing,
        schema: &str,
        table: &str,
    ) -> DbResult<Vec<Row>> {
        let plain = |rows: Vec<Row>| -> Vec<Row> {
            rows.into_iter()
                .map(|r| r.into_iter().take(1).collect())
                .collect()
        };
        match (what, self.listing_sql(what, schema, table)) {
            (Listing::Schemas, _) => match rows(conn, "show dbs").await {
                Ok(found) => Ok(plain(found)),
                // Without permission to list them, there is still the one of the connection.
                Err(f) if f.error.code == ErrorCode::PermissionDenied => {
                    Ok(vec![vec![Some(scalar(conn, "db.getName()").await?)]])
                }
                Err(f) => Err(f),
            },
            (Listing::Tables | Listing::Views, Some(sql)) => Ok(plain(rows(conn, &sql).await?)),
            (_, Some(sql)) => rows(conn, &sql).await,
            _ => Ok(Vec::new()),
        }
    }

    fn completion_sql(&self) -> &'static str {
        "show collections"
    }

    async fn completion_rows(&self, conn: &mut dyn Conn) -> DbResult<Vec<Row>> {
        let db = scalar(conn, "db.getName()").await?;
        Ok(rows(conn, self.completion_sql())
            .await?
            .into_iter()
            .map(|r| vec![Some(db.clone()), r.into_iter().next().flatten(), None])
            .collect())
    }

    async fn ddl(&self, conn: &mut dyn Conn, schema: Option<&str>, name: &str) -> DbResult<String> {
        let db = match schema {
            Some(s) => s.to_owned(),
            None => scalar(conn, "db.getName()").await?,
        };
        scalar(conn, &Self::collection(&db, name, "_definition")).await
    }

    async fn table_info(&self, _: &mut dyn Conn, _: &[String]) -> DbResult<Option<TableInfo>> {
        Ok(None)
    }

    fn explain(&self, _: &str, _: bool, _: bool, _: &str) -> Result<ExplainPlan, Error> {
        Err(Error::new(
            ErrorCode::Unsupported,
            "add .explain() to the query to see its plan",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::oid::ObjectId;

    #[test]
    fn columns_of_different_documents() {
        let docs = [
            doc! { "_id": 1, "a": Bson::Null, "z": 1 },
            doc! { "_id": 2, "a": "x", "b": [1], "z": "s" },
        ];
        let found: Vec<_> = columns(&docs)
            .into_iter()
            .map(|c| format!("{} {}", c.name, c.db_type))
            .collect();
        assert_eq!(found, ["_id int", "a string", "b array", "z mixed"]);
    }

    #[test]
    fn values_as_text() {
        let id = ObjectId::parse_str("65a1b2c3d4e5f60718293a4b").unwrap();
        assert_eq!(text(&id.into()), "65a1b2c3d4e5f60718293a4b");
        assert_eq!(text(&Bson::Double(1.0)), "1");
        assert_eq!(text(&Bson::Int64(i64::MAX)), i64::MAX.to_string());
        let nested = Bson::Document(
            doc! { "id": id, "n": 9_007_199_254_740_993_i64, "l": [true, Bson::Null] },
        );
        assert_eq!(
            text(&nested),
            r#"{"id":{"$oid":"65a1b2c3d4e5f60718293a4b"},"n":9007199254740993,"l":[true,null]}"#
        );
        // What is shown can be pasted back into a query.
        let Ok(Op::Command(read)) = parse(&text(&nested)) else {
            panic!("not read back");
        };
        assert_eq!(Bson::Document(read), nested);
    }

    fn write(src: &str) -> DbResult<Document> {
        match parse(src)? {
            Op::Collection { name, call, .. } => write_command(&name, &call),
            _ => bad("not a collection"),
        }
    }

    #[test]
    fn writes_become_commands() {
        assert_eq!(
            write("db.a.updateMany({x: 1}, {$set: {y: 2}}, {upsert: true})").unwrap(),
            doc! { "update": "a", "updates": [
                { "q": { "x": 1 }, "u": { "$set": { "y": 2 } }, "multi": true, "upsert": true }
            ] }
        );
        assert_eq!(
            write("db.a.createIndex({x: 1, y: -1}, {unique: true})").unwrap(),
            doc! { "createIndexes": "a", "indexes": [
                { "unique": true, "name": "x_1_y_-1", "key": { "x": 1, "y": -1 } }
            ] }
        );
        for src in [
            "db.a.updateOne({x: 1}, {y: 2})",
            "db.a.replaceOne({x: 1}, {$set: {y: 2}})",
            "db.a.deleteMany()",
            "db.a.updateOne({}, {$set: {a: 1}}, {typo: 1})",
            "db.a.nothing()",
        ] {
            assert!(write(src).is_err(), "{src}");
        }
    }
}
