//! Splitting and analysis of what is not SQL: Redis command lines and the MongoDB shell.
use crate::driver::shell::{self, Call, Op, comment_end, string_end};
use mongodb::bson::{Bson, Document};
use portopus_core::db::DangerKind;
use portopus_core::model::DbDriver;
use portopus_core::{Error, ErrorCode, Result};
use std::ops::Range;

/// Next statement from `pos` and where the search goes on.
pub(crate) fn next(src: &str, pos: usize, driver: DbDriver) -> (Option<Range<usize>>, usize) {
    if driver == DbDriver::Redis {
        next_line(src, pos)
    } else {
        next_expression(src, pos)
    }
}

/// One Redis command per line; `#` starts a comment.
fn next_line(src: &str, mut pos: usize) -> (Option<Range<usize>>, usize) {
    while pos < src.len() {
        let line = src[pos..].split('\n').next().unwrap_or("");
        let after = (pos + line.len() + 1).min(src.len());
        let text = line.trim().trim_start_matches('\u{feff}');
        if !text.is_empty() && !text.starts_with('#') {
            let start = pos + (line.len() - line.trim_start().len());
            let start = src[start..].find(text).map_or(start, |extra| start + extra);
            return (Some(start..start + text.len()), after);
        }
        pos = after;
    }
    (None, src.len())
}

/// A statement ends at `;` or at the end of the line, unless something is open or the next line
/// goes on with `.method()`.
fn next_expression(src: &str, mut pos: usize) -> (Option<Range<usize>>, usize) {
    let bytes = src.as_bytes();
    let mut start: Option<usize> = None;
    let mut end = pos;
    let mut depth = 0u32;
    while pos < src.len() {
        if let Some(after) = comment_end(src, pos) {
            // `/` after a value could only be a division, which the shell does not run here.
            pos = after;
            continue;
        }
        let b = bytes[pos];
        let step = match b {
            b'"' | b'\'' | b'`' => string_end(src, pos).unwrap_or(src.len()) - pos,
            _ => src[pos..].chars().next().map_or(1, char::len_utf8),
        };
        match b {
            b';' if depth == 0 => match start {
                Some(s) => return (Some(s..end), pos + 1),
                None => {
                    pos += 1;
                    continue;
                }
            },
            b'\n' if depth == 0 => {
                if let Some(s) = start {
                    let mut ahead = pos;
                    loop {
                        let rest = &src[ahead..];
                        ahead += rest.len() - rest.trim_start().len();
                        match comment_end(src, ahead) {
                            Some(after) => ahead = after,
                            None => break,
                        }
                    }
                    if bytes.get(ahead) != Some(&b'.') {
                        return (Some(s..end), pos + 1);
                    }
                }
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if !b.is_ascii_whitespace() && !src[pos..].starts_with('\u{feff}') {
            start.get_or_insert(pos);
            end = pos + step;
        }
        pos += step;
    }
    (start.map(|s| s..end), src.len())
}

/// Splits a Redis line like `redis-cli`: quotes, `\n` and `\xHH`.
pub(crate) fn arguments(line: &str) -> Result<Vec<Vec<u8>>> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let open = || Error::invalid("unbalanced quotes");
    loop {
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        let Some(first) = bytes.get(i).copied() else {
            return Ok(out);
        };
        let mut arg = Vec::new();
        if first == b'"' || first == b'\'' {
            i += 1;
            loop {
                let b = *bytes.get(i).ok_or_else(open)?;
                i += 1;
                if b == first {
                    break;
                }
                if b != b'\\' || (first == b'\'' && bytes.get(i) != Some(&b'\'')) {
                    arg.push(b);
                    continue;
                }
                let escaped = *bytes.get(i).ok_or_else(open)?;
                i += 1;
                arg.push(match escaped {
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b't' => b'\t',
                    b'b' => 8,
                    b'a' => 7,
                    b'x' => {
                        let code = line
                            .get(i..i + 2)
                            .and_then(|h| u8::from_str_radix(h, 16).ok());
                        match code {
                            Some(c) => {
                                i += 2;
                                c
                            }
                            None => b'x',
                        }
                    }
                    other => other,
                });
            }
            if bytes.get(i).is_some_and(|b| !b.is_ascii_whitespace()) {
                return Err(open());
            }
        } else {
            while let Some(b) = bytes.get(i).filter(|b| !b.is_ascii_whitespace()) {
                arg.push(*b);
                i += 1;
            }
        }
        out.push(arg);
    }
}

/// Command and subcommand, in uppercase.
fn redis_name(line: &str) -> Result<(String, String)> {
    let args = arguments(line)?;
    let name = |i: usize| {
        args.get(i).map_or(String::new(), |a| {
            String::from_utf8_lossy(a).to_ascii_uppercase()
        })
    };
    Ok((name(0), name(1)))
}

/// Commands that only read. What is missing from the list is refused on a read-only connection.
const REDIS_READ: &[&str] = &[
    "AUTH",
    "BITCOUNT",
    "BITFIELD_RO",
    "BITPOS",
    "COMMAND",
    "DBSIZE",
    "DUMP",
    "ECHO",
    "EVALSHA_RO",
    "EVAL_RO",
    "EXISTS",
    "EXPIRETIME",
    "FCALL_RO",
    "GEODIST",
    "GEOHASH",
    "GEOPOS",
    "GEORADIUSBYMEMBER_RO",
    "GEORADIUS_RO",
    "GEOSEARCH",
    "GET",
    "GETBIT",
    "GETRANGE",
    "HEXISTS",
    "HEXPIRETIME",
    "HGET",
    "HGETALL",
    "HKEYS",
    "HLEN",
    "HMGET",
    "HPEXPIRETIME",
    "HPTTL",
    "HRANDFIELD",
    "HSCAN",
    "HSTRLEN",
    "HTTL",
    "HVALS",
    "INFO",
    "KEYS",
    "LASTSAVE",
    "LCS",
    "LINDEX",
    "LLEN",
    "LOLWUT",
    "LPOS",
    "LRANGE",
    "MGET",
    "PEXPIRETIME",
    "PFCOUNT",
    "PING",
    "PTTL",
    "RANDOMKEY",
    "ROLE",
    "SCAN",
    "SCARD",
    "SDIFF",
    "SELECT",
    "SINTER",
    "SINTERCARD",
    "SISMEMBER",
    "SMEMBERS",
    "SMISMEMBER",
    "SORT_RO",
    "SRANDMEMBER",
    "SSCAN",
    "STRLEN",
    "SUBSTR",
    "SUNION",
    "TIME",
    "TOUCH",
    "TTL",
    "TYPE",
    "WAIT",
    "XLEN",
    "XPENDING",
    "XRANGE",
    "XREAD",
    "XREVRANGE",
    "ZCARD",
    "ZCOUNT",
    "ZDIFF",
    "ZINTER",
    "ZINTERCARD",
    "ZLEXCOUNT",
    "ZMSCORE",
    "ZRANDMEMBER",
    "ZRANGE",
    "ZRANGEBYLEX",
    "ZRANGEBYSCORE",
    "ZRANK",
    "ZREVRANGE",
    "ZREVRANGEBYLEX",
    "ZREVRANGEBYSCORE",
    "ZREVRANK",
    "ZSCAN",
    "ZSCORE",
    "ZUNION",
    "JSON.GET",
    "JSON.MGET",
    "JSON.TYPE",
    "JSON.OBJKEYS",
    "JSON.OBJLEN",
    "JSON.ARRLEN",
    "JSON.STRLEN",
    "FT.SEARCH",
    "FT.INFO",
    "FT._LIST",
    "TS.GET",
    "TS.RANGE",
    "TS.INFO",
];
const REDIS_READ_SUB: &[(&str, &[&str])] = &[
    (
        "OBJECT",
        &["ENCODING", "FREQ", "IDLETIME", "REFCOUNT", "HELP"],
    ),
    ("MEMORY", &["USAGE", "STATS", "DOCTOR", "HELP"]),
    ("XINFO", &["STREAM", "GROUPS", "CONSUMERS", "HELP"]),
    ("CLIENT", &["LIST", "INFO", "ID", "GETNAME", "HELP"]),
    ("CONFIG", &["GET", "HELP"]),
    ("SLOWLOG", &["GET", "LEN", "HELP"]),
    ("LATENCY", &["LATEST", "HISTORY", "DOCTOR", "HELP"]),
    (
        "ACL",
        &["LIST", "USERS", "WHOAMI", "CAT", "GETUSER", "HELP"],
    ),
    (
        "CLUSTER",
        &[
            "INFO",
            "NODES",
            "SHARDS",
            "SLOTS",
            "MYID",
            "KEYSLOT",
            "COUNTKEYSINSLOT",
        ],
    ),
    (
        "PUBSUB",
        &[
            "CHANNELS",
            "NUMSUB",
            "NUMPAT",
            "SHARDCHANNELS",
            "SHARDNUMSUB",
        ],
    ),
    ("SCRIPT", &["EXISTS"]),
    ("FUNCTION", &["LIST", "STATS", "DUMP"]),
    ("MODULE", &["LIST"]),
];

fn redis_reads(name: &str, sub: &str) -> bool {
    REDIS_READ.contains(&name)
        || REDIS_READ_SUB
            .iter()
            .any(|(n, subs)| *n == name && subs.contains(&sub))
}

const MONGO_READ_METHODS: &[&str] = &[
    "find",
    "findOne",
    "aggregate",
    "count",
    "countDocuments",
    "estimatedDocumentCount",
    "distinct",
    "getIndexes",
    "stats",
    "getCollectionNames",
    "getCollectionInfos",
    "version",
    "serverStatus",
    "hello",
    "getName",
    "_fields",
    "_indexes",
    "_definition",
];
const MONGO_READ_COMMANDS: &[&str] = &[
    "aggregate",
    "buildInfo",
    "collStats",
    "connectionStatus",
    "count",
    "dbStats",
    "distinct",
    "explain",
    "find",
    "getParameter",
    "hello",
    "hostInfo",
    "isMaster",
    "listCollections",
    "listCommands",
    "listDatabases",
    "listIndexes",
    "ping",
    "serverStatus",
];

/// `$out` and `$merge` write from inside an aggregation, at any depth.
fn output_stage(value: &Bson) -> Option<String> {
    match value {
        Bson::Array(a) => a.iter().find_map(output_stage),
        Bson::Document(d) => d.iter().find_map(|(k, v)| {
            if k == "$out" || k == "$merge" {
                let into = match v {
                    Bson::Document(d) => d.get("into").or_else(|| d.get("coll")).unwrap_or(v),
                    v => v,
                };
                let into = match into {
                    Bson::Document(d) => d.get("coll").unwrap_or(into),
                    v => v,
                };
                Some(into.as_str().unwrap_or(k).to_owned())
            } else {
                output_stage(v)
            }
        }),
        _ => None,
    }
}

fn command_name(doc: &Document) -> &str {
    doc.keys().next().map_or("", String::as_str)
}

fn empty(filter: Option<&Bson>) -> bool {
    match filter {
        None => true,
        Some(Bson::Document(d)) => d.is_empty(),
        Some(_) => false,
    }
}

fn mongo_reads(op: &Op) -> bool {
    let quiet = |c: &Call| c.args.iter().all(|a| output_stage(a).is_none());
    match op {
        Op::Use(_) | Op::ShowDatabases | Op::ShowCollections => true,
        Op::Command(d) => {
            MONGO_READ_COMMANDS.contains(&command_name(d))
                && output_stage(&Bson::Document(d.clone())).is_none()
        }
        Op::Database { call, .. } => match (call.name.as_str(), call.args.first()) {
            ("runCommand" | "adminCommand", Some(Bson::Document(d))) => {
                mongo_reads(&Op::Command(d.clone()))
            }
            (name, _) => MONGO_READ_METHODS.contains(&name) && quiet(call),
        },
        Op::Collection { call, .. } => {
            MONGO_READ_METHODS.contains(&call.name.as_str()) && quiet(call)
        }
    }
}

fn mongo_dangers(op: &Op, found: &mut Vec<(DangerKind, String)>) {
    let stage = |args: &[Bson]| args.iter().find_map(output_stage);
    match op {
        Op::Use(_) | Op::ShowDatabases | Op::ShowCollections => {}
        Op::Command(d) => {
            let target = |k: &str| d.get_str(k).unwrap_or(k).to_owned();
            match command_name(d) {
                k @ ("drop" | "dropIndexes" | "dropUser" | "dropRole") => {
                    found.push((DangerKind::Drop, target(k)));
                }
                "dropDatabase" => found.push((DangerKind::Drop, "dropDatabase".into())),
                k @ ("delete" | "update") => {
                    let (list, kind) = if k == "delete" {
                        ("deletes", DangerKind::DeleteWithoutWhere)
                    } else {
                        ("updates", DangerKind::UpdateWithoutWhere)
                    };
                    let open = d.get_array(list).is_ok_and(|l| {
                        l.iter()
                            .any(|e| e.as_document().is_some_and(|e| empty(e.get("q"))))
                    });
                    if open {
                        found.push((kind, target(k)));
                    }
                }
                k => {
                    if let Some(into) = output_stage(&Bson::Document(d.clone())) {
                        found.push((DangerKind::Drop, into));
                    } else if !MONGO_READ_COMMANDS.contains(&k)
                        && !["insert", "create", "createIndexes", "findAndModify"].contains(&k)
                    {
                        found.push((DangerKind::Unparsed, k.to_owned()));
                    }
                }
            }
        }
        Op::Database { call, .. } => match (call.name.as_str(), call.args.first()) {
            ("runCommand" | "adminCommand", Some(Bson::Document(d))) => {
                mongo_dangers(&Op::Command(d.clone()), found);
            }
            ("dropDatabase", _) => found.push((DangerKind::Drop, "dropDatabase".into())),
            _ => {
                if let Some(into) = stage(&call.args) {
                    found.push((DangerKind::Drop, into));
                }
            }
        },
        Op::Collection { name, call, .. } => match call.name.as_str() {
            "drop" | "dropIndexes" => found.push((DangerKind::Drop, name.clone())),
            "dropIndex" => {
                let index = call.args.first().and_then(Bson::as_str).unwrap_or(name);
                found.push((DangerKind::Drop, index.to_owned()));
            }
            "deleteMany" | "remove" if empty(call.args.first()) => {
                found.push((DangerKind::DeleteWithoutWhere, name.clone()));
            }
            "renameCollection" if call.args.get(1) == Some(&Bson::Boolean(true)) => {
                let target = call.args.first().and_then(Bson::as_str).unwrap_or(name);
                found.push((DangerKind::Drop, target.to_owned()));
            }
            "updateMany" if empty(call.args.first()) => {
                found.push((DangerKind::UpdateWithoutWhere, name.clone()));
            }
            _ => {
                if let Some(into) = stage(&call.args) {
                    found.push((DangerKind::Drop, into));
                }
            }
        },
    }
}

/// Dangers of one statement. What cannot be read counts as `Unparsed`; running it fails anyway.
pub(crate) fn dangers(src: &str, driver: DbDriver) -> Vec<(DangerKind, String)> {
    let mut found = Vec::new();
    if driver == DbDriver::Redis {
        match redis_name(src) {
            Ok((name, sub)) => match (name.as_str(), sub.as_str()) {
                ("FLUSHALL" | "FLUSHDB", _) => found.push((DangerKind::Truncate, name)),
                (
                    "SHUTDOWN" | "DEBUG" | "EVAL" | "EVALSHA" | "FCALL" | "REPLICAOF" | "SLAVEOF"
                    | "FAILOVER" | "MIGRATE" | "RESET",
                    _,
                )
                | ("CONFIG", "SET" | "REWRITE" | "RESETSTAT")
                | ("ACL", "SETUSER" | "DELUSER" | "LOAD")
                | ("SCRIPT" | "FUNCTION", "FLUSH" | "DELETE" | "RESTORE")
                | ("CLUSTER", "RESET" | "FORGET" | "FAILOVER" | "FLUSHSLOTS") => {
                    found.push((DangerKind::Unparsed, name));
                }
                _ => {}
            },
            Err(_) => found.push((DangerKind::Unparsed, "REDIS".into())),
        }
    } else {
        match shell::parse(src) {
            Ok(op) => mongo_dangers(&op, &mut found),
            Err(_) => found.push((DangerKind::Unparsed, "MONGODB".into())),
        }
    }
    found
}

pub(crate) fn check_read_only(src: &str, driver: DbDriver) -> Result<()> {
    let (reads, name) = if driver == DbDriver::Redis {
        let (name, sub) = redis_name(src)?;
        (redis_reads(&name, &sub), name)
    } else {
        let op = shell::parse(src)?;
        let name = match &op {
            Op::Command(d) => command_name(d).to_owned(),
            Op::Database { call, .. } | Op::Collection { call, .. } => call.name.clone(),
            _ => String::new(),
        };
        (mongo_reads(&op), name)
    };
    if reads {
        Ok(())
    } else {
        Err(Error::new(
            ErrorCode::ReadOnly,
            format!("read-only connection: this command is not allowed ({name})"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DbDriver::{Mongodb, Redis};

    fn split(d: DbDriver, src: &str) -> Vec<&str> {
        let mut pos = 0;
        std::iter::from_fn(|| {
            let (range, after) = next(src, pos, d);
            pos = after;
            range.map(|r| &src[r])
        })
        .collect()
    }

    fn found(d: DbDriver, src: &str) -> Vec<(DangerKind, String)> {
        dangers(src, d)
    }

    #[test]
    fn redis_lines() {
        assert_eq!(
            split(Redis, "\u{feff}GET a\r\n\n# note\n  SET b \"x;y\"  \nPING"),
            ["GET a", "SET b \"x;y\"", "PING"]
        );
        let args = arguments(r#"SET "a b\n\x41\"" 'c\'d\n' é"#).unwrap();
        assert_eq!(args, [&b"SET"[..], b"a b\nA\"", br"c'd\n", "é".as_bytes()]);
        assert!(arguments("GET \"a").is_err());
        assert!(arguments("GET \"a\"b").is_err());
    }

    #[test]
    fn shell_statements() {
        let chained = "db.a.find({\n  x: ';'\n})\n  // c\n  .limit(1)";
        assert_eq!(
            split(
                Mongodb,
                &format!("use x\n{chained}\n\ndb.b.drop(); show dbs")
            ),
            ["use x", chained, "db.b.drop()", "show dbs"]
        );
        assert_eq!(split(Mongodb, " // only\n;\n"), Vec::<&str>::new());
    }

    #[test]
    fn dangerous_commands() {
        use DangerKind::{DeleteWithoutWhere, Drop, Truncate, UpdateWithoutWhere};
        let one = |k, n: &str| vec![(k, n.to_owned())];
        assert_eq!(found(Redis, "flushall async"), one(Truncate, "FLUSHALL"));
        assert_eq!(found(Redis, "DEL a"), vec![]);
        assert_eq!(found(Mongodb, "db.a.drop()"), one(Drop, "a"));
        assert_eq!(
            found(Mongodb, "db.a.deleteMany({})"),
            one(DeleteWithoutWhere, "a")
        );
        assert_eq!(found(Mongodb, "db.a.deleteMany({x: 1})"), vec![]);
        assert_eq!(
            found(Mongodb, "db.a.updateMany({}, {$set: {x: 1}})"),
            one(UpdateWithoutWhere, "a")
        );
        assert_eq!(
            found(Mongodb, "db.a.aggregate([{$out: 'b'}])"),
            one(Drop, "b")
        );
        assert_eq!(
            found(
                Mongodb,
                "db.runCommand({delete: 'a', deletes: [{q: {}, limit: 0}]})"
            ),
            one(DeleteWithoutWhere, "a")
        );
    }

    #[test]
    fn read_only_refuses_writes() {
        for (d, src) in [
            (Redis, "GET a"),
            (Redis, "config get *"),
            (Mongodb, "db.a.find({})"),
            (Mongodb, "db.a.aggregate([{$match: {}}])"),
            (Mongodb, "show dbs"),
            (Mongodb, "{ping: 1}"),
        ] {
            assert!(check_read_only(src, d).is_ok(), "{src}");
        }
        for (d, src) in [
            (Redis, "SET a 1"),
            (Redis, "CONFIG SET a b"),
            (Redis, "SORT a STORE b"),
            (Redis, "EVAL x 0"),
            (Mongodb, "db.a.insertOne({})"),
            (Mongodb, "db.a.aggregate([{$facet: {x: [{$merge: 'b'}]}}])"),
            (Mongodb, "db.runCommand({drop: 'a'})"),
            (
                Mongodb,
                "db.adminCommand({explain: {aggregate: 'a', pipeline: [{$out: 'b'}]}})",
            ),
            (Mongodb, "gibberish"),
        ] {
            assert!(check_read_only(src, d).is_err(), "{src}");
        }
    }
}
