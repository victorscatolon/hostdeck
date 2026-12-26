//! Reading of the MongoDB shell syntax: `db.collection.method(...)`, `use`, `show` and commands as
//! an object. Only the literals of `mongosh` are understood; there is no JavaScript here.
use mongodb::bson::oid::ObjectId;
use mongodb::bson::spec::BinarySubtype;
use mongodb::bson::{Binary, Bson, DateTime, Decimal128, Document, Regex, Timestamp, Uuid};
use portopus_core::{Error, Result};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Call {
    pub name: String,
    pub args: Vec<Bson>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Op {
    Use(String),
    ShowDatabases,
    ShowCollections,
    /// `{ ping: 1 }`, sent as it is.
    Command(Document),
    /// `db.method(...)`; `db` comes from `getSiblingDB`.
    Database {
        db: Option<String>,
        call: Call,
    },
    /// `db.collection.method(...).modifier(...)`.
    Collection {
        db: Option<String>,
        name: String,
        call: Call,
        chain: Vec<Call>,
    },
}

const MAX_DEPTH: u32 = 100;

struct Reader<'a> {
    src: &'a str,
    pos: usize,
    depth: u32,
}

/// End of the string or template opened at `at`; `None` when it is not closed.
pub(crate) fn string_end(src: &str, at: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let quote = *bytes.get(at)?;
    let mut i = at + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b if b == quote => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
    None
}

/// End of the comment that starts at `at`, if there is one.
pub(crate) fn comment_end(src: &str, at: usize) -> Option<usize> {
    let rest = src.get(at..)?;
    if rest.starts_with("//") {
        Some(rest.find('\n').map_or(src.len(), |n| at + n))
    } else if rest.starts_with("/*") {
        Some(rest.find("*/").map_or(src.len(), |n| at + n + 2))
    } else {
        None
    }
}

impl Reader<'_> {
    fn fail<T>(&self, what: &str) -> Result<T> {
        let near: String = self.src[self.pos..].chars().take(20).collect();
        Err(Error::invalid(if near.is_empty() {
            format!("{what} at the end of the statement")
        } else {
            format!("{what} near `{near}`")
        }))
    }

    fn space(&mut self) {
        loop {
            let rest = &self.src[self.pos..];
            self.pos += rest.len() - rest.trim_start().len();
            match comment_end(self.src, self.pos) {
                Some(end) => self.pos = end,
                None => return,
            }
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.space();
        self.src[self.pos..].chars().next()
    }

    fn eat(&mut self, c: char) -> bool {
        let is = self.peek() == Some(c);
        if is {
            self.pos += c.len_utf8();
        }
        is
    }

    fn expect(&mut self, c: char) -> Result<()> {
        if self.eat(c) {
            Ok(())
        } else {
            self.fail(&format!("expected `{c}`"))
        }
    }

    fn word(&mut self) -> &str {
        self.space();
        let rest = &self.src[self.pos..];
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .unwrap_or(rest.len());
        self.pos += end;
        &rest[..end]
    }

    fn string(&mut self) -> Result<String> {
        let Some(end) = string_end(self.src, self.pos) else {
            return self.fail("unterminated string");
        };
        let body = &self.src[self.pos + 1..end - 1];
        let mut out = String::with_capacity(body.len());
        let mut chars = body.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('b') => out.push('\u{8}'),
                Some('f') => out.push('\u{c}'),
                Some('0') => out.push('\0'),
                Some('\n') | None => {}
                Some(kind @ ('u' | 'x')) => {
                    let mut unit = |n| {
                        let hex: String = chars.by_ref().take(n).collect();
                        u16::from_str_radix(&hex, 16).ok()
                    };
                    let mut units = vec![unit(if kind == 'u' { 4 } else { 2 })];
                    // Outside the basic plane, JSON uses a pair of `\u`.
                    if units[0].is_some_and(|u| (0xD800..0xDC00).contains(&u)) {
                        if chars.by_ref().take(2).collect::<String>() != "\\u" {
                            return self.fail("invalid escape");
                        }
                        let hex: String = chars.by_ref().take(4).collect();
                        units.push(u16::from_str_radix(&hex, 16).ok());
                    }
                    let units: Option<Vec<u16>> = units.into_iter().collect();
                    match units.and_then(|u| String::from_utf16(&u).ok()) {
                        Some(s) => out.push_str(&s),
                        None => return self.fail("invalid escape"),
                    }
                }
                Some(o) => out.push(o),
            }
        }
        self.pos = end;
        Ok(out)
    }

    fn number(&mut self) -> Result<Bson> {
        self.space();
        let rest = &self.src[self.pos..];
        let mut end = 0;
        for (i, c) in rest.char_indices() {
            let sign = matches!(c, '-' | '+') && (i == 0 || rest[..i].ends_with(['e', 'E']));
            if c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E') || sign {
                end = i + 1;
            } else {
                break;
            }
        }
        let text = &rest[..end];
        let value = if let Ok(n) = text.parse::<i32>() {
            Bson::Int32(n)
        } else if let Ok(n) = text.parse::<i64>() {
            Bson::Int64(n)
        } else if let Ok(n) = text.parse::<f64>() {
            Bson::Double(n)
        } else {
            return self.fail("expected a value");
        };
        self.pos += end;
        Ok(value)
    }

    fn regex(&mut self) -> Result<Bson> {
        let from = self.pos + 1;
        let mut class = false;
        let mut escaped = false;
        for (i, c) in self.src[from..].char_indices() {
            match c {
                '\n' => break,
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '[' => class = true,
                ']' => class = false,
                '/' if !class => {
                    let pattern = self.src[from..from + i].to_owned();
                    self.pos = from + i + 1;
                    let mut options: Vec<char> = Vec::new();
                    while let Some(c) = self.src[self.pos..].chars().next()
                        && c.is_ascii_alphabetic()
                    {
                        options.push(c);
                        self.pos += 1;
                    }
                    options.sort_unstable();
                    return self.pattern(pattern, options.into_iter().collect());
                }
                _ => {}
            }
        }
        self.fail("unterminated regular expression")
    }

    fn pattern(&self, pattern: String, options: String) -> Result<Bson> {
        match (pattern.try_into(), options.try_into()) {
            (Ok(pattern), Ok(options)) => Ok(Bson::RegularExpression(Regex { pattern, options })),
            _ => self.fail("invalid regular expression"),
        }
    }

    fn key(&mut self) -> Result<String> {
        match self.peek() {
            Some('"' | '\'') => self.string(),
            _ => {
                let word = self.word().to_owned();
                if word.is_empty() {
                    self.fail("expected a field name")
                } else {
                    Ok(word)
                }
            }
        }
    }

    fn object(&mut self) -> Result<Document> {
        self.expect('{')?;
        let mut doc = Document::new();
        while !self.eat('}') {
            let key = self.key()?;
            self.expect(':')?;
            let value = self.value()?;
            doc.insert(key, value);
            if !self.eat(',') {
                self.expect('}')?;
                break;
            }
        }
        Ok(doc)
    }

    fn list(&mut self, close: char) -> Result<Vec<Bson>> {
        let mut out = Vec::new();
        while !self.eat(close) {
            out.push(self.value()?);
            if !self.eat(',') {
                self.expect(close)?;
                break;
            }
        }
        Ok(out)
    }

    fn value(&mut self) -> Result<Bson> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.fail("too many nested values");
        }
        let value = match self.peek() {
            Some('{') => {
                let doc = self.object()?;
                scalar(doc).or_else(|e| self.fail(&e.message))?
            }
            Some('[') => {
                self.pos += 1;
                Bson::Array(self.list(']')?)
            }
            Some('"' | '\'' | '`') => Bson::String(self.string()?),
            Some('/') => self.regex()?,
            Some(c) if c.is_ascii_digit() || matches!(c, '-' | '+' | '.') => {
                if self.src[self.pos..].starts_with("-Infinity") {
                    self.pos += "-Infinity".len();
                    Bson::Double(f64::NEG_INFINITY)
                } else {
                    self.number()?
                }
            }
            _ => self.named()?,
        };
        self.depth -= 1;
        Ok(value)
    }

    /// `true`, `ObjectId("...")`, `new Date()` and the like.
    fn named(&mut self) -> Result<Bson> {
        let start = self.pos;
        let mut word = self.word().to_owned();
        if word == "new" {
            word = self.word().to_owned();
        }
        match word.as_str() {
            "true" => return Ok(Bson::Boolean(true)),
            "false" => return Ok(Bson::Boolean(false)),
            "null" => return Ok(Bson::Null),
            "undefined" => return Ok(Bson::Undefined),
            "NaN" => return Ok(Bson::Double(f64::NAN)),
            "Infinity" => return Ok(Bson::Double(f64::INFINITY)),
            _ => {}
        }
        // `NumberLong.fromString("1")` and `ObjectId.createFromHexString("...")`.
        if self.eat('.') {
            self.word();
        }
        if word.is_empty() || !self.eat('(') {
            self.pos = start;
            return self.fail("unknown value");
        }
        let args = self.list(')')?;
        let text = args.first().map(|a| match a {
            Bson::String(s) => s.clone(),
            other => other.to_string(),
        });
        let arg = text.as_deref().unwrap_or("");
        let built = match (word.as_str(), args.as_slice()) {
            ("ObjectId", []) => Some(Bson::ObjectId(ObjectId::new())),
            ("ObjectId", _) => ObjectId::parse_str(arg).ok().map(Bson::ObjectId),
            ("Date" | "ISODate", []) => Some(Bson::DateTime(DateTime::now())),
            ("Date" | "ISODate", [_]) => date(&args[0]).map(Bson::DateTime),
            ("NumberInt" | "Int32", _) => arg.parse().ok().map(Bson::Int32),
            ("NumberLong" | "Long", _) => arg.parse().ok().map(Bson::Int64),
            ("NumberDecimal" | "Decimal128", _) => {
                arg.parse::<Decimal128>().ok().map(Bson::Decimal128)
            }
            ("Double" | "Number", _) => arg.parse().ok().map(Bson::Double),
            ("UUID", []) => Some(Bson::Binary(Uuid::new().into())),
            ("UUID", _) => Uuid::parse_str(arg).ok().map(|u| Bson::Binary(u.into())),
            ("BinData" | "Binary", [Bson::Int32(kind), Bson::String(data)]) => {
                binary(u8::try_from(*kind).unwrap_or(0), data)
            }
            ("Timestamp", [t, i]) => stamp(t, i),
            ("MinKey", _) => Some(Bson::MinKey),
            ("MaxKey", _) => Some(Bson::MaxKey),
            ("RegExp", [Bson::String(p)]) => return self.pattern(p.clone(), String::new()),
            ("RegExp", [Bson::String(p), Bson::String(o)]) => {
                return self.pattern(p.clone(), o.clone());
            }
            _ => {
                self.pos = start;
                return self.fail("unknown value");
            }
        };
        match built {
            Some(v) => Ok(v),
            None => {
                self.pos = start;
                self.fail(&format!("invalid {word}"))
            }
        }
    }

    fn call(&mut self, name: String) -> Result<Call> {
        self.expect('(')?;
        let args = self.list(')')?;
        Ok(Call { name, args })
    }

    fn statement(&mut self) -> Result<Op> {
        if self.peek() == Some('{') {
            return Ok(Op::Command(self.object()?));
        }
        let start = self.pos;
        let first = self.word().to_owned();
        match first.as_str() {
            "use" => {
                self.space();
                let name = self.src[self.pos..].trim().trim_end_matches(';').to_owned();
                self.pos = self.src.len();
                if name.is_empty() {
                    return self.fail("expected a database name");
                }
                return Ok(Op::Use(name));
            }
            "show" => {
                let what = self.word().to_owned();
                return match what.as_str() {
                    "dbs" | "databases" => Ok(Op::ShowDatabases),
                    "collections" | "tables" => Ok(Op::ShowCollections),
                    _ => self.fail("`show` accepts dbs or collections"),
                };
            }
            "db" => {}
            _ => {
                self.pos = start;
                return self.fail(
                    "expected db.collection.method(...), use, show or a command as an object",
                );
            }
        }
        let mut db = None;
        let mut path: Vec<String> = Vec::new();
        loop {
            if self.eat('[') {
                let Bson::String(name) = self.value()? else {
                    return self.fail("expected a collection name");
                };
                self.expect(']')?;
                path.push(name);
                continue;
            }
            if !self.eat('.') {
                return self.fail("expected a method call");
            }
            let name = self.word().to_owned();
            if name.is_empty() {
                return self.fail("expected a name");
            }
            if self.peek() != Some('(') {
                path.push(name);
                continue;
            }
            let call = self.call(name)?;
            let text = match call.args.as_slice() {
                [Bson::String(s)] => Some(s.clone()),
                _ => None,
            };
            match (call.name.as_str(), text) {
                ("getSiblingDB" | "getSisterDB", Some(name)) if path.is_empty() => {
                    db = Some(name);
                    continue;
                }
                ("getCollection", Some(name)) if path.is_empty() => {
                    path.push(name);
                    continue;
                }
                _ => {}
            }
            let mut chain = Vec::new();
            while self.eat('.') {
                let name = self.word().to_owned();
                chain.push(self.call(name)?);
            }
            if path.is_empty() {
                return Ok(Op::Database { db, call });
            }
            return Ok(Op::Collection {
                db,
                name: path.join("."),
                call,
                chain,
            });
        }
    }
}

fn date(value: &Bson) -> Option<DateTime> {
    let text = match value {
        Bson::Int32(n) => return Some(DateTime::from_millis(i64::from(*n))),
        Bson::Int64(n) => return Some(DateTime::from_millis(*n)),
        Bson::String(s) => s.trim(),
        _ => return None,
    };
    let zoned = |s: String| DateTime::parse_rfc3339_str(s).ok();
    match text.len() {
        10 => zoned(format!("{text}T00:00:00Z")),
        16 => zoned(format!("{text}:00Z")),
        _ => zoned(text.to_owned()).or_else(|| zoned(format!("{text}Z"))),
    }
}

fn stamp(time: &Bson, increment: &Bson) -> Option<Bson> {
    let number = |b: &Bson| b.as_i64().or(b.as_i32().map(i64::from));
    Some(Bson::Timestamp(Timestamp {
        time: u32::try_from(number(time)?).ok()?,
        increment: u32::try_from(number(increment)?).ok()?,
    }))
}

fn binary(kind: u8, data: &str) -> Option<Bson> {
    let decoded = Binary::from_base64(data, BinarySubtype::from(kind)).ok()?;
    Some(Bson::Binary(decoded))
}

/// Extended JSON, which is what the results show: `{ "$oid": "..." }`.
fn scalar(doc: Document) -> Result<Bson> {
    let mut entries = doc.iter();
    let (Some((key, value)), None) = (entries.next(), entries.next()) else {
        return Ok(Bson::Document(doc));
    };
    let text = value.as_str().unwrap_or("");
    let built = match key.as_str() {
        "$oid" => ObjectId::parse_str(text).ok().map(Bson::ObjectId),
        "$date" => match value {
            Bson::Document(_) => None,
            // `{ $numberLong }` inside was already converted.
            v => date(v).map(Bson::DateTime),
        },
        "$numberInt" => text.parse().ok().map(Bson::Int32),
        "$numberLong" => text.parse().ok().map(Bson::Int64),
        "$numberDouble" => match text {
            "Infinity" => Some(Bson::Double(f64::INFINITY)),
            "-Infinity" => Some(Bson::Double(f64::NEG_INFINITY)),
            t => t.parse().ok().map(Bson::Double),
        },
        "$numberDecimal" => text.parse::<Decimal128>().ok().map(Bson::Decimal128),
        "$uuid" => Uuid::parse_str(text).ok().map(|u| Bson::Binary(u.into())),
        _ => return Ok(Bson::Document(doc)),
    };
    built.ok_or_else(|| Error::invalid(format!("invalid {key}")))
}

pub(crate) fn parse(src: &str) -> Result<Op> {
    let mut reader = Reader {
        src,
        pos: 0,
        depth: 0,
    };
    let op = reader.statement()?;
    reader.eat(';');
    if reader.peek().is_some() {
        return reader.fail("unexpected text");
    }
    Ok(op)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::doc;

    fn find(src: &str) -> Bson {
        match parse(src) {
            Ok(Op::Collection { call, .. }) => call.args[0].clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn statements() {
        assert_eq!(parse("use shop").unwrap(), Op::Use("shop".into()));
        assert_eq!(parse("show dbs;").unwrap(), Op::ShowDatabases);
        assert_eq!(
            parse("{ ping: 1 }").unwrap(),
            Op::Command(doc! { "ping": 1 })
        );
        let Ok(Op::Collection {
            db,
            name,
            call,
            chain,
        }) = parse(
            "db.getSiblingDB('shop').orders.items // c\n .find({ a: 1, }, {_id: 0})\n  .sort({b: -1}).limit(5)",
        )
        else {
            panic!("not a collection");
        };
        assert_eq!(
            (db.as_deref(), name.as_str()),
            (Some("shop"), "orders.items")
        );
        assert_eq!((call.name.as_str(), call.args.len()), ("find", 2));
        assert_eq!(chain[0].args, [Bson::Document(doc! { "b": -1 })]);
        assert_eq!(chain[1].args, [Bson::Int32(5)]);
        for src in ["db['a b'].drop()", "db.getCollection(\"a b\").drop()"] {
            assert!(matches!(parse(src), Ok(Op::Collection { name, .. }) if name == "a b"));
        }
        assert!(matches!(
            parse("db.dropDatabase()"),
            Ok(Op::Database { db: None, .. })
        ));
    }

    #[test]
    fn literals() {
        let id = "65a1b2c3d4e5f60718293a4b";
        for src in [
            format!("db.a.find({{_id: ObjectId('{id}')}})"),
            format!("db.a.find({{_id: {{\"$oid\": \"{id}\"}}}})"),
        ] {
            let doc = find(&src);
            assert_eq!(
                doc.as_document().and_then(|d| d.get_object_id("_id").ok()),
                ObjectId::parse_str(id).ok()
            );
        }
        assert_eq!(
            find(
                r#"db.a.find({'x.y': [1, 2.5, "\u00e9\uD83E\uDD80\n", null, true], n: NumberLong("9007199254740993")})"#
            ),
            Bson::Document(
                doc! { "x.y": [1, 2.5, "é🦀\n", null, true], "n": 9_007_199_254_740_993_i64 }
            )
        );
        let dates =
            find("db.a.find({a: ISODate('2024-02-29'), b: new Date('2024-02-29T00:00:00Z')})");
        let dates = dates.as_document().cloned().unwrap_or_default();
        assert_eq!(dates.get("a"), dates.get("b"));
        assert!(matches!(
            find("db.a.find({n: /a\\/[/]b/i})")
                .as_document()
                .and_then(|d| d.get("n")),
            Some(Bson::RegularExpression(_))
        ));
    }

    #[test]
    fn errors_instead_of_guessing() {
        for src in [
            "",
            "db",
            "db.a",
            "db.a.find(",
            "db.a.find({a: x})",
            "db.a.find({a: ObjectId('1')})",
            "db.a.find({}) db.b.drop()",
            "SELECT 1",
            "db.a.find({a: 'x})",
            "db.a.find(function() {})",
            "use",
        ] {
            assert!(parse(src).is_err(), "{src}");
        }
        assert!(parse(&format!("db.a.find({})", "[".repeat(100_000))).is_err());
    }
}
