//! YAML 1.2 to and from `serde_json::Value`, keeping the order of the keys.
//!
//! The reader is built on the events of `saphyr-parser`, as in the notes, because it needs three
//! things the serde libraries do not give together: limits on what aliases copy, only the booleans
//! of YAML 1.2 (`no` is text) and repeated keys refused.
use hostdeck_core::{Error, ErrorCode, Result};
use saphyr_parser::{Event, Marker, Parser, ScalarStyle, Tag};
use serde_json::{Map, Number, Value};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Debug, Clone)]
pub struct Limits {
    pub bytes: usize,
    /// Below the 128 of `serde_json`, so that a value read here can be written as JSON.
    pub depth: usize,
    /// Values in the whole document, counting again what each alias copies.
    pub values: usize,
    /// Bytes of text copied by aliases.
    pub copied: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: crate::MAX_FILE as usize,
            depth: 100,
            values: 5_000_000,
            copied: 32 << 20,
        }
    }
}

/// `line` counts from 1. The message never quotes the text of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub message: String,
    pub line: Option<u32>,
}

impl Problem {
    fn at(message: impl Into<String>, mark: &Marker) -> Self {
        Self {
            message: message.into(),
            line: u32::try_from(mark.line()).ok().filter(|l| *l > 0),
        }
    }
}

impl From<Problem> for Error {
    fn from(p: Problem) -> Self {
        let message = match p.line {
            Some(line) => format!("{} at line {line}", p.message),
            None => p.message,
        };
        Error::new(ErrorCode::Corrupted, message)
    }
}

pub fn parse(text: &str) -> Result<Value> {
    Ok(parse_with(text, &Limits::default())?)
}

/// One document; an empty one is `Null`.
pub fn parse_with(text: &str, limits: &Limits) -> std::result::Result<Value, Problem> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.len() > limits.bytes {
        return Err(Problem {
            message: "the YAML is too large".into(),
            line: None,
        });
    }
    if let Some(line) = conflict_marker(text) {
        return Err(Problem {
            message: "the file has an unresolved merge conflict".into(),
            line: Some(line),
        });
    }
    // The parser has internal `unwrap`s, and the text may be hostile.
    std::panic::catch_unwind(|| build(text, limits)).unwrap_or_else(|_| {
        Err(Problem {
            message: "invalid YAML".into(),
            line: None,
        })
    })
}

/// The three marks of git, each at the start of a line and in order.
fn conflict_marker(text: &str) -> Option<u32> {
    let mut start = None;
    let mut middle = false;
    for (i, line) in text.lines().enumerate() {
        if line.starts_with("<<<<<<< ") {
            start = u32::try_from(i + 1).ok();
            middle = false;
        } else if start.is_some() && line.trim_end() == "=======" {
            middle = true;
        } else if middle && line.starts_with(">>>>>>> ") {
            return start;
        }
    }
    None
}

enum Items {
    List(Vec<Value>),
    Map {
        map: Map<String, Value>,
        key: Option<Key>,
        /// Values of `<<`, which only fill the keys that are missing.
        merges: Vec<Value>,
    },
}

enum Key {
    Name(String),
    Merge,
}

struct Frame {
    items: Items,
    anchor: usize,
    /// Totals when it was opened.
    values: usize,
    bytes: usize,
    /// Of what is inside.
    depth: usize,
}

struct Anchored {
    value: Value,
    values: usize,
    bytes: usize,
    depth: usize,
}

fn build(text: &str, limits: &Limits) -> std::result::Result<Value, Problem> {
    let mut parser = Parser::new_from_str(text);
    let mut stack: Vec<Frame> = Vec::new();
    let mut anchors: HashMap<usize, Anchored> = HashMap::new();
    let mut result: Option<Value> = None;
    let (mut values, mut bytes, mut copied) = (0usize, 0usize, 0usize);
    while let Some(event) = parser.next_event() {
        let (event, span) = event.map_err(|e| Problem::at("invalid YAML", e.marker()))?;
        let mark = span.start;
        let fail = |message: &str| Err(Problem::at(message, &mark));
        let mut plain = false;
        let (value, anchor, own_values, own_bytes, depth) = match event {
            Event::SequenceStart(anchor, _) | Event::MappingStart(anchor, _) => {
                if stack.len() >= limits.depth {
                    return fail("the YAML is nested too deeply");
                }
                stack.push(Frame {
                    items: if matches!(event, Event::SequenceStart(..)) {
                        Items::List(Vec::new())
                    } else {
                        Items::Map {
                            map: Map::new(),
                            key: None,
                            merges: Vec::new(),
                        }
                    },
                    anchor,
                    values,
                    bytes,
                    depth: 0,
                });
                values += 1;
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let Some(frame) = stack.pop() else {
                    return fail("invalid YAML");
                };
                let value = match frame.items {
                    Items::List(list) => Value::Array(list),
                    Items::Map {
                        mut map, merges, ..
                    } => {
                        for merge in merges {
                            if !fill(&mut map, merge) {
                                return fail("a merge key needs a mapping");
                            }
                        }
                        Value::Object(map)
                    }
                };
                let inside = (values - frame.values, bytes - frame.bytes);
                (value, frame.anchor, inside.0, inside.1, frame.depth + 1)
            }
            Event::Scalar(text, style, anchor, tag) => {
                values += 1;
                bytes += text.len();
                let size = text.len();
                plain = matches!(style, ScalarStyle::Plain) && text == "<<";
                (scalar(text, style, tag.as_deref()), anchor, 1, size, 0)
            }
            Event::Alias(id) => {
                // The anchor of a value still open would contain itself.
                let Some(found) = anchors.get(&id) else {
                    return fail("invalid alias in the YAML");
                };
                if stack.len() + found.depth > limits.depth {
                    return fail("the YAML is nested too deeply");
                }
                values = values.saturating_add(found.values);
                copied = copied.saturating_add(found.bytes);
                if values > limits.values || copied > limits.copied {
                    return fail("the aliases of the YAML expand to too much data");
                }
                bytes += found.bytes;
                // Already added to the totals.
                (
                    found.value.clone(),
                    0,
                    found.values,
                    found.bytes,
                    found.depth,
                )
            }
            Event::DocumentStart(_) if result.is_some() => {
                return fail("the file has more than one YAML document");
            }
            Event::StreamEnd => break,
            Event::Nothing | Event::StreamStart | Event::DocumentStart(_) | Event::DocumentEnd => {
                continue;
            }
        };
        if values > limits.values {
            return fail("the YAML has too many values");
        }
        if anchor != 0 {
            // The copy kept for the aliases also takes memory.
            values = values.saturating_add(own_values);
            copied = copied.saturating_add(own_bytes);
            if values > limits.values || copied > limits.copied {
                return fail("the aliases of the YAML expand to too much data");
            }
            anchors.insert(
                anchor,
                Anchored {
                    value: value.clone(),
                    values: own_values,
                    bytes: own_bytes,
                    depth,
                },
            );
        }
        let Some(parent) = stack.last_mut() else {
            result = Some(value);
            continue;
        };
        parent.depth = parent.depth.max(depth);
        match &mut parent.items {
            Items::List(list) => list.push(value),
            Items::Map { map, key, merges } => match key.take() {
                None if plain => *key = Some(Key::Merge),
                None => {
                    let Some(name) = key_text(value) else {
                        return fail("a key of the YAML is not text");
                    };
                    if map.contains_key(&name) {
                        return fail("repeated key in the YAML");
                    }
                    *key = Some(Key::Name(name));
                }
                Some(Key::Merge) => merges.push(value),
                Some(Key::Name(name)) => {
                    map.insert(name, value);
                }
            },
        }
    }
    Ok(result.unwrap_or(Value::Null))
}

/// Adds what is missing from a mapping, or from each of a list of them.
fn fill(map: &mut Map<String, Value>, merge: Value) -> bool {
    match merge {
        Value::Object(other) => {
            for (k, v) in other {
                map.entry(k).or_insert(v);
            }
            true
        }
        Value::Array(list) => list
            .into_iter()
            .all(|item| item.is_object() && fill(map, item)),
        _ => false,
    }
}

fn key_text(value: Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null => Some("null".into()),
        Value::Array(_) | Value::Object(_) => None,
    }
}

fn scalar(text: Cow<'_, str>, style: ScalarStyle, tag: Option<&Tag>) -> Value {
    let quoted = !matches!(style, ScalarStyle::Plain);
    if quoted || tag.is_some_and(|t| t.is_yaml_core_schema() && t.suffix == "str") {
        return Value::String(text.into_owned());
    }
    match text.as_ref() {
        "" | "~" | "null" | "Null" | "NULL" => Value::Null,
        "true" | "True" | "TRUE" => Value::Bool(true),
        "false" | "False" | "FALSE" => Value::Bool(false),
        t => match number(t) {
            Some(n) => Value::Number(n),
            None => Value::String(text.into_owned()),
        },
    }
}

/// Numbers of the core schema. `010` stays text: it is a code or a phone more often than a ten.
/// So does what JSON cannot hold, such as `.nan`.
fn number(text: &str) -> Option<Number> {
    let radix = |digits: &str, radix| {
        let valid = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit());
        valid.then(|| u64::from_str_radix(digits, radix).ok())?
    };
    if let Some(hex) = text.strip_prefix("0x") {
        return radix(hex, 16).map(Number::from);
    }
    if let Some(octal) = text.strip_prefix("0o") {
        return radix(octal, 8).map(Number::from);
    }
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    // Rust also reads `inf` and `nan`, which are text here.
    if !unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        || !unsigned
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return None;
    }
    if unsigned.len() > 1 && unsigned.starts_with('0') && unsigned.as_bytes()[1].is_ascii_digit() {
        return None;
    }
    if unsigned.bytes().all(|b| b.is_ascii_digit()) {
        let text = text.strip_prefix('+').unwrap_or(text);
        if let Ok(n) = text.parse::<i64>() {
            return Some(n.into());
        }
        if let Ok(n) = text.parse::<u64>() {
            return Some(n.into());
        }
    }
    text.parse::<f64>().ok().and_then(Number::from_f64)
}

// ---------------------------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------------------------

/// Block style, two spaces, long texts never folded and texts of several lines as `|`, so that a
/// diff shows the line that changed.
pub fn to_string(value: &Value) -> String {
    write_document(value, Quote::Single)
}

/// Quotes of the texts that need them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quote {
    Single,
    Double,
}

pub fn write_document(value: &Value, quote: Quote) -> String {
    let mut out = Writer {
        out: String::new(),
        quote,
    };
    match value {
        Value::Object(map) if !map.is_empty() => out.map(map, 0, false),
        Value::Array(list) if !list.is_empty() => out.list(list, 0, false),
        other => {
            out.scalar(other, 0);
            out.out.push('\n');
        }
    }
    out.out
}

struct Writer {
    out: String,
    quote: Quote,
}

impl Writer {
    fn indent(&mut self, level: usize) {
        self.out.extend(std::iter::repeat_n("  ", level));
    }

    /// `inline`: the first line already has its indentation, as after `- `.
    fn map(&mut self, map: &Map<String, Value>, level: usize, inline: bool) {
        for (i, (key, value)) in map.iter().enumerate() {
            if i > 0 || !inline {
                self.indent(level);
            }
            self.key(key);
            self.out.push(':');
            match value {
                Value::Object(inner) if !inner.is_empty() => {
                    self.out.push('\n');
                    self.map(inner, level + 1, false);
                }
                Value::Array(inner) if !inner.is_empty() => {
                    self.out.push('\n');
                    self.list(inner, level + 1, false);
                }
                other => {
                    self.out.push(' ');
                    self.scalar(other, level + 1);
                    self.out.push('\n');
                }
            }
        }
    }

    fn list(&mut self, list: &[Value], level: usize, inline: bool) {
        for (i, value) in list.iter().enumerate() {
            if i > 0 || !inline {
                self.indent(level);
            }
            self.out.push_str("- ");
            match value {
                Value::Object(inner) if !inner.is_empty() => self.map(inner, level + 1, true),
                Value::Array(inner) if !inner.is_empty() => self.list(inner, level + 1, true),
                other => {
                    self.scalar(other, level + 1);
                    self.out.push('\n');
                }
            }
        }
    }

    fn key(&mut self, key: &str) {
        // A key longer than 1024 characters must be explicit in YAML; quoting does not change that.
        if key.chars().count() > 900 {
            self.out.push_str("? ");
            self.quoted(key);
            self.out.push('\n');
        } else if is_plain(key) {
            self.out.push_str(key);
        } else {
            self.quoted(key);
        }
    }

    fn scalar(&mut self, value: &Value, level: usize) {
        match value {
            Value::String(s) if s.contains('\n') && fits_block(s) => self.block(s, level),
            Value::String(s) if is_plain(s) => self.out.push_str(s),
            Value::String(s) => self.quoted(s),
            Value::Array(_) => self.out.push_str("[]"),
            Value::Object(_) => self.out.push_str("{}"),
            other => {
                // Numbers, booleans and null are the same as in JSON.
                let _ = write!(self.out, "{other}");
            }
        }
    }

    fn block(&mut self, s: &str, level: usize) {
        self.out.push('|');
        if s.starts_with(['\n', ' '])
            || s.lines().any(|l| l.starts_with(' ') && l.trim().is_empty())
        {
            // The indentation of the first line would be taken as that of the block.
            self.out.push('2');
        }
        if !s.ends_with('\n') {
            self.out.push('-');
        } else if s.ends_with("\n\n") {
            self.out.push('+');
        }
        let body = s.strip_suffix('\n').unwrap_or(s);
        for line in body.split('\n') {
            self.out.push('\n');
            if !line.is_empty() {
                self.indent(level.max(1));
                self.out.push_str(line);
            }
        }
    }

    fn quoted(&mut self, s: &str) {
        if self.quote == Quote::Single && s.chars().all(printable) {
            self.out.push('\'');
            self.out.push_str(&s.replace('\'', "''"));
            self.out.push('\'');
            return;
        }
        self.out.push('"');
        for c in s.chars() {
            match c {
                '"' => self.out.push_str("\\\""),
                '\\' => self.out.push_str("\\\\"),
                '\n' => self.out.push_str("\\n"),
                '\r' => self.out.push_str("\\r"),
                '\t' => self.out.push_str("\\t"),
                c if printable(c) => self.out.push(c),
                c if (c as u32) < 0x100 => {
                    let _ = write!(self.out, "\\x{:02x}", c as u32);
                }
                c => {
                    let _ = write!(self.out, "\\u{:04x}", c as u32);
                }
            }
        }
        self.out.push('"');
    }
}

fn printable(c: char) -> bool {
    !(c.is_control()
        || matches!(
            c,
            '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}'
        ))
}

fn fits_block(s: &str) -> bool {
    // Without a line of text the final line breaks would be ambiguous.
    !s.trim_matches('\n').is_empty()
        && s.chars().all(|c| c == '\n' || c == '\t' || printable(c))
        // Lines of only spaces before the first text confuse the indentation.
        && !s
            .lines()
            .find(|l| !l.is_empty())
            .is_some_and(|l| l.trim_matches([' ', '\t']).is_empty() || l.starts_with('\t'))
}

/// Safe without quotes for readers of YAML 1.1 as well, where `no`, `0x1F`, `1_000` and `12:30`
/// are not text.
fn is_plain(s: &str) -> bool {
    let Some(first) = s.chars().next() else {
        return false;
    };
    let numeric = |c: char| c.is_ascii_digit() || matches!(c, '.' | '+' | '-');
    if s.ends_with([' ', ':'])
        || first == ' '
        || "!&*|>'\"%@`#,[]{}?:=<~-".contains(first)
        || numeric(first)
        || s.contains(": ")
        || s.contains(" #")
        || !s.chars().all(printable)
    {
        // Paths, dates and texts that start with a digit are common enough to look twice.
        return numeric(first)
            && first != '-'
            && s.contains([' ', '/'])
            && !s.ends_with([' ', ':'])
            && !s.contains(": ")
            && !s.contains(" #")
            && s.chars().all(printable)
            && s.contains(|c: char| c.is_ascii_alphabetic());
    }
    !matches!(
        s.to_ascii_lowercase().as_str(),
        "null" | "true" | "false" | "yes" | "no" | "on" | "off" | "y" | "n"
    )
}

// ---------------------------------------------------------------------------------------------
// Editing
// ---------------------------------------------------------------------------------------------

/// Writes `value` over a file that already exists: the fields of the first level that did not
/// change keep their lines, comments included, and the rest follows the quotes and the line breaks
/// of the file.
pub fn edit(existing: &str, value: &Value) -> String {
    let text = existing.strip_prefix('\u{feff}').unwrap_or(existing);
    let mark = &existing[..existing.len() - text.len()];
    let unix = text.replace("\r\n", "\n");
    let quoted = |with: char| {
        let value = |l: &&str| {
            l.split_once(": ")
                .is_some_and(|l| l.1.trim_start().starts_with(with))
        };
        // Inside a JSON body the names are quoted as well.
        let own = |l: &&str| !l.trim_start().starts_with('"');
        unix.lines().filter(own).filter(value).count()
    };
    let quote = match quoted('"') >= quoted('\'') {
        true => Quote::Double,
        false => Quote::Single,
    };
    let out = splice(&unix, value, quote)
        .filter(|out| parse(out).as_ref() == Ok(value))
        .unwrap_or_else(|| write_document(value, quote));
    let out = match text.contains("\r\n") {
        true => out.replace('\n', "\r\n"),
        false => out,
    };
    format!("{mark}{out}")
}

/// `None` when the file is not a mapping in block style.
fn splice(text: &str, value: &Value, quote: Quote) -> Option<String> {
    let Value::Object(old) = parse(text).ok()? else {
        return None;
    };
    let new = value.as_object().filter(|m| !m.is_empty())?;
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut starts = first_level(text)?;
    if starts.len() != old.len() || starts.is_empty() {
        return None;
    }
    let floor = starts[0];
    for start in &mut starts[1..] {
        // A comment belongs to what follows it.
        while *start > floor + 1 && lines.get(*start - 1)?.starts_with('#') {
            *start -= 1;
        }
    }
    let mut out: String = lines.get(..floor)?.concat();
    let ends = starts[1..].iter().copied().chain([lines.len()]);
    let parts: HashMap<&String, &[&str]> = old
        .keys()
        .zip(starts.iter().zip(ends))
        .map(|(key, (start, end))| Some((key, lines.get(*start..end)?)))
        .collect::<Option<_>>()?;
    for (key, value) in new {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        match parts.get(key) {
            Some(part) if old.get(key) == Some(value) => out.push_str(&part.concat()),
            part => {
                for line in part.into_iter().flat_map(|p| p.iter()) {
                    match line.starts_with('#') {
                        true => out.push_str(line),
                        false => break,
                    }
                }
                let single = Map::from_iter([(key.clone(), value.clone())]);
                out.push_str(&write_document(&Value::Object(single), quote));
            }
        }
    }
    Some(out)
}

/// Line, from 0, of each key of the first level.
fn first_level(text: &str) -> Option<Vec<usize>> {
    let read = || {
        let mut parser = Parser::new_from_str(text);
        let (mut depth, mut key, mut starts) = (0usize, true, Vec::new());
        while let Some(event) = parser.next_event() {
            let (event, span) = event.ok()?;
            match event {
                Event::SequenceStart(..) | Event::MappingStart(..) => depth += 1,
                Event::SequenceEnd | Event::MappingEnd => {
                    depth = depth.checked_sub(1)?;
                    if depth == 1 {
                        key = !key;
                    }
                }
                Event::Scalar(..) | Event::Alias(_) if depth == 1 => {
                    if key {
                        // In flow style, or with an explicit key, lines do not separate them.
                        if span.start.col() != 0 {
                            return None;
                        }
                        starts.push(span.start.line().checked_sub(1)?);
                    }
                    key = !key;
                }
                _ => {}
            }
        }
        Some(starts)
    };
    std::panic::catch_unwind(read).ok()?
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    #[test]
    fn scalars_follow_yaml_1_2() {
        let doc = "no: no\nyes: yes\ndate: 2024-05-01\nn: 42\nf: 1.5\ne: 1e3\nhex: 0x1F\noct: 0o17\n\
                   zero: 010\nb: true\nnil: ~\nempty:\nq: \"1\"\ntag: !!str 5\nip: 1.2.3.4\nnan: .nan\n\
                   under: 1_000\nbig: 18446744073709551615\nneg: -7\nplus: +5\ntime: 12:30:45\n";
        assert_eq!(
            parse(doc).unwrap(),
            json!({"no": "no", "yes": "yes", "date": "2024-05-01", "n": 42, "f": 1.5, "e": 1000.0,
                "hex": 31, "oct": 15, "zero": "010", "b": true, "nil": null, "empty": null, "q": "1",
                "tag": "5", "ip": "1.2.3.4", "nan": ".nan", "under": "1_000",
                "big": 18446744073709551615u64, "neg": -7, "plus": 5, "time": "12:30:45"})
        );
    }

    #[test]
    fn keeps_the_order_and_accepts_numeric_keys() {
        let value = parse("z: 1\na: 2\n200: ok\nm: 3\n").unwrap();
        let keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["z", "a", "200", "m"]);
        assert_eq!(
            parse(&to_string(&value)).unwrap().to_string(),
            value.to_string()
        );
    }

    #[test]
    fn merge_keys() {
        assert_eq!(
            parse("a: &a {x: 1, y: 2}\nb: &b {z: 9}\nc:\n  <<: [*a, *b]\n  y: 3\n").unwrap()["c"],
            json!({"y": 3, "x": 1, "z": 9})
        );
        assert_eq!(parse("'<<': 1\n").unwrap(), json!({"<<": 1}));
        assert!(parse("<<: 1\n").is_err());
    }

    fn problem(text: &str) -> Problem {
        parse_with(text, &Limits::default()).unwrap_err()
    }

    #[test]
    fn problems_have_the_line_and_never_the_text() {
        assert_eq!(problem("a: 1\nb: 2\na: 3\n").line, Some(3));
        assert_eq!(problem("a: 1\n---\nb: 1\n").line, Some(2));
        let conflict = problem("x: 1\n<<<<<<< HEAD\na: 1\n=======\na: 2\n>>>>>>> other\n");
        assert_eq!(conflict.line, Some(2));
        assert!(conflict.message.contains("conflict"));
        for text in [
            "ok: 1\ntoken: \"open\nother",
            "a: b: hunter2\n",
            "a: *hunter2\n",
            "? [a]\n: 1\n",
        ] {
            let p = problem(text);
            assert!(p.line.is_some(), "{text:?}");
            assert!(
                !p.message.contains("hunter2") && !p.message.contains("open"),
                "{p:?}"
            );
        }
    }

    #[test]
    fn bombs_are_refused_quickly() {
        let started = std::time::Instant::now();
        let mut bomb = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
        for i in 1..20 {
            let refs = vec![format!("*a{}", i - 1); 10].join(", ");
            bomb.push_str(&format!("a{i}: &a{i} [{refs}]\n"));
        }
        let long = format!(
            "a: &a {}\nb:\n{}",
            "x".repeat(1 << 20),
            "- *a\n".repeat(1000)
        );
        let mut deep = String::from("a0: &a0 [x]\n");
        for i in 1..200 {
            deep.push_str(&format!("a{i}: &a{i} [*a{}]\n", i - 1));
        }
        let blocks: String = (0..1000)
            .map(|i| format!("{}a:\n", " ".repeat(i)))
            .collect();
        for doc in [
            bomb,
            long,
            deep,
            blocks,
            "[".repeat(500_000),
            "{a: ".repeat(200_000),
            "- ".repeat(400_000),
            "a: &x [*x]\n".into(),
        ] {
            assert!(parse(&doc).is_err());
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }

    #[test]
    fn output_is_easy_to_review() {
        let value = json!({
            "$kind": "http-request",
            "url": "{{base}}/orders/:id?x=1",
            "plain": "https://example.com/a b",
            "code": "pm.test('ok', () => {\n  pm.expect(1);\n});",
            "text": "one\ntwo\n",
            "no": "no", "n": "12", "date": "2024-01-01", "s": "it's", "empty": "", "none": null,
            "list": [{"key": "a", "value": "b: c"}, [1, 2], [], {}],
        });
        let text = to_string(&value);
        assert_eq!(
            text,
            "$kind: http-request\nurl: '{{base}}/orders/:id?x=1'\nplain: https://example.com/a b\n\
             code: |-\n  pm.test('ok', () => {\n    pm.expect(1);\n  });\ntext: |\n  one\n  two\n\
             'no': 'no'\n'n': '12'\ndate: '2024-01-01'\ns: it's\nempty: ''\nnone: null\n\
             list:\n  - key: a\n    value: 'b: c'\n  - - 1\n    - 2\n  - []\n  - {}\n"
        );
        assert_eq!(parse(&text).unwrap(), value);
    }

    #[test]
    fn difficult_texts_come_back() {
        for s in [
            " lead",
            "trail ",
            "\n",
            "\n\n",
            "\na",
            "a\n\n",
            "a\n\n\n",
            "  a\nb",
            "\n  a\nb\n",
            "a\n   \nb",
            "   \na",
            "\t\na",
            "\ta\nb",
            "a\r\nb",
            "a\rb",
            "\u{85}",
            "\u{2028}\n",
            "\u{feff}a",
            "\u{0}",
            "é😀",
            "---",
            "a\n---\nb",
            "...",
            "- a",
            "-",
            "? a",
            "?a",
            ": a",
            ":a",
            "a:",
            "a: b",
            "a #b",
            "#a",
            "'",
            "\"",
            "''",
            "\\n",
            "*a",
            "&a",
            "!a",
            "%a",
            "@a",
            "`a",
            "{a}",
            "[a]",
            "a, b",
            "~",
            "null",
            "Null",
            "NO",
            "0x1f",
            "1e3",
            ".5",
            "+1",
            "-1",
            "=",
            "<<",
            "<<<<<<< a",
            "a\n\tb",
            "a \nb \n",
            "#a\nb",
            "x\n#y",
            "12:30",
            "1.2.3 beta",
            "3 items",
            "a\n ",
            " \n ",
            "\u{e000}",
            "\u{ffff}",
        ] {
            for value in [
                json!(s),
                json!([s]),
                json!({"k": s}),
                json!({s: 1}),
                json!([[{"a": [s, s]}]]),
            ] {
                let text = to_string(&value);
                assert_eq!(parse(&text).as_ref(), Ok(&value), "{text:?}");
            }
        }
    }

    #[test]
    fn an_edit_keeps_the_lines_that_did_not_change() {
        let file = "# header\r\n$kind: http-request\r\nurl:   \"{{b}}/x\" # why\r\n\r\n# about the order\r\norder: 1000\r\n\
                    body:\r\n  type: json\r\n  content: |-\r\n    {\r\n      \"a\": 1\r\n    }\r\nx-mine: [1, 2]\r\n";
        let mut value = parse(file).unwrap();
        assert_eq!(edit(file, &value), file);
        value["order"] = 2000.into();
        value["name"] = "a: b".into();
        assert_eq!(
            edit(file, &value),
            file.replace("1000", "2000") + "name: \"a: b\"\r\n"
        );
        value.as_object_mut().unwrap().shift_remove("body");
        let text = edit(file, &value);
        assert!(!text.contains("json") && text.contains("# why") && text.contains("[1, 2]"));
        for odd in [
            "{a: 1, b: 2}\n",
            "? a\n: 1\n",
            "a: 1",
            "",
            "- 1\n",
            "a: 1\n...\n",
            "a: |+\n  x\n\n",
            "a: &x 1\nb: *x\n",
        ] {
            let new = json!({"a": 5, "b": "x"});
            assert_eq!(parse(&edit(odd, &new)).unwrap(), new, "{odd:?}");
        }
    }

    fn any_value() -> impl Strategy<Value = Value> {
        let text = prop_oneof!["[ a:#'\"\\n\\t|>-]{0,12}", "\\PC{0,20}", any::<String>()];
        let leaf = prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::from),
            any::<i64>().prop_map(Value::from),
            (-1e9..1e9f64).prop_map(Value::from),
            text.clone().prop_map(Value::from),
        ];
        leaf.prop_recursive(4, 40, 6, move |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..6).prop_map(Value::from),
                prop::collection::vec((text.clone(), inner), 0..6)
                    .prop_map(|v| Value::Object(v.into_iter().collect())),
            ]
        })
    }

    proptest! {
        #[test]
        fn what_is_written_is_read_back(value in any_value()) {
            let text = to_string(&value);
            prop_assert_eq!(parse(&text).map(|v| v.to_string()).ok(), Some(value.to_string()), "{}", text);
        }

        #[test]
        fn any_edit_gives_the_new_value(
            old in prop::collection::vec(("[a-d]", any_value()), 0..5),
            new in prop::collection::vec(("[a-d]", any_value()), 0..5),
            double in any::<bool>(),
        ) {
            let quote = if double { Quote::Double } else { Quote::Single };
            let old = Value::Object(old.into_iter().collect());
            let mut merged = old.clone();
            merged.as_object_mut().unwrap().extend(new);
            let file = write_document(&old, quote);
            prop_assert_eq!(parse(&edit(&file, &merged)).ok(), Some(merged));
        }

        #[test]
        fn odd_text_never_panics(text in "[a:\\-\\[\\]{}&*!|>'\"#%@`,? \\n0]{0,60}") {
            let _ = parse(&text);
        }
    }
}
