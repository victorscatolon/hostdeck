//! JSON as text: nothing goes through a number or a map, which would change it.
use super::Out;
use portopus_core::{Error, Result};
use std::ops::Range;

/// A filter keeps every value in memory.
const MAX_NODES: usize = 5_000_000;

pub(super) enum Event {
    /// `true` for an object.
    Begin(bool, usize),
    End(usize),
    Key(Range<usize>),
    Value(Range<usize>),
}

pub(super) struct Invalid {
    pub at: usize,
    /// The text ended before the value.
    pub incomplete: bool,
}

#[derive(PartialEq)]
enum Expect {
    Value,
    /// Or the end of an array.
    First,
    /// Or the end of an object.
    FirstKey,
    Key,
    AfterValue,
}

/// Goes through one or more consecutive values.
pub(super) fn walk(
    text: &str,
    mut event: impl FnMut(Event) -> bool,
) -> std::result::Result<(), Invalid> {
    let bytes = text.as_bytes();
    let mut stack: Vec<bool> = Vec::new();
    let mut expect = Expect::Value;
    let mut at = 0;
    let mut values = 0usize;
    let fail = |at: usize, incomplete| Err(Invalid { at, incomplete });
    loop {
        while bytes.get(at).is_some_and(|b| b" \t\r\n".contains(b)) {
            at += 1;
        }
        let Some(&byte) = bytes.get(at) else {
            return if stack.is_empty() && values > 0 {
                Ok(())
            } else {
                fail(at, true)
            };
        };
        if expect == Expect::AfterValue {
            let Some(&object) = stack.last() else {
                // Another value, as in NDJSON.
                expect = Expect::Value;
                continue;
            };
            match byte {
                b',' => expect = if object { Expect::Key } else { Expect::Value },
                b'}' if object => {
                    stack.pop();
                    if !event(Event::End(at + 1)) {
                        return Ok(());
                    }
                }
                b']' if !object => {
                    stack.pop();
                    if !event(Event::End(at + 1)) {
                        return Ok(());
                    }
                }
                _ => return fail(at, false),
            }
            at += 1;
            continue;
        }
        if matches!(expect, Expect::Key | Expect::FirstKey) {
            if byte == b'}' && expect == Expect::FirstKey {
                stack.pop();
                expect = Expect::AfterValue;
                at += 1;
                if !event(Event::End(at)) {
                    return Ok(());
                }
                continue;
            }
            if byte != b'"' {
                return fail(at, false);
            }
            let end = string(bytes, at)?;
            if !event(Event::Key(at..end)) {
                return Ok(());
            }
            at = end;
            while bytes.get(at).is_some_and(|b| b" \t\r\n".contains(b)) {
                at += 1;
            }
            match bytes.get(at) {
                Some(b':') => at += 1,
                Some(_) => return fail(at, false),
                None => return fail(at, true),
            }
            expect = Expect::Value;
            continue;
        }
        values += 1;
        let end = match byte {
            b'{' | b'[' => {
                let object = byte == b'{';
                stack.push(object);
                if !event(Event::Begin(object, at)) {
                    return Ok(());
                }
                expect = if object {
                    Expect::FirstKey
                } else {
                    Expect::First
                };
                at += 1;
                continue;
            }
            b']' if expect == Expect::First => {
                stack.pop();
                expect = Expect::AfterValue;
                at += 1;
                if !event(Event::End(at)) {
                    return Ok(());
                }
                continue;
            }
            b'"' => string(bytes, at)?,
            b'-' | b'0'..=b'9' => number(bytes, at)?,
            b't' => word(bytes, at, b"true")?,
            b'f' => word(bytes, at, b"false")?,
            b'n' => word(bytes, at, b"null")?,
            _ => return fail(at, false),
        };
        if !event(Event::Value(at..end)) {
            return Ok(());
        }
        at = end;
        expect = Expect::AfterValue;
    }
}

fn word(bytes: &[u8], at: usize, word: &[u8]) -> std::result::Result<usize, Invalid> {
    let rest = &bytes[at..];
    if rest.starts_with(word) {
        return Ok(at + word.len());
    }
    Err(Invalid {
        at,
        incomplete: word.starts_with(rest),
    })
}

fn string(bytes: &[u8], from: usize) -> std::result::Result<usize, Invalid> {
    let mut at = from + 1;
    loop {
        match bytes.get(at) {
            None => {
                return Err(Invalid {
                    at,
                    incomplete: true,
                });
            }
            Some(b'"') => return Ok(at + 1),
            Some(b'\\') => at += 2,
            Some(0..=0x1f) => {
                return Err(Invalid {
                    at,
                    incomplete: false,
                });
            }
            Some(_) => at += 1,
        }
    }
}

fn number(bytes: &[u8], from: usize) -> std::result::Result<usize, Invalid> {
    let digits = |mut at: usize| {
        let start = at;
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        if at == start {
            Err(Invalid {
                at,
                incomplete: at >= bytes.len(),
            })
        } else {
            Ok(at)
        }
    };
    let mut at = from + usize::from(bytes[from] == b'-');
    at = digits(at)?;
    if bytes.get(at) == Some(&b'.') {
        at = digits(at + 1)?;
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(bytes.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        at = digits(at)?;
    }
    Ok(at)
}

/// Also when the end is missing: the text may have been cut.
pub(super) fn looks_like(text: &str) -> bool {
    match walk(text, |_| true) {
        Ok(()) => true,
        Err(e) => e.incomplete,
    }
}

/// `false` if the text is not valid.
pub(super) fn pretty(text: &str, out: &mut Out) -> bool {
    write(text, true, out).is_ok()
}

fn write(text: &str, pretty: bool, out: &mut Out) -> std::result::Result<(), Invalid> {
    // For each open value: whether it already has something inside.
    let mut open: Vec<(bool, bool)> = Vec::new();
    let mut after_key = false;
    let mut any = false;
    walk(text, |event| {
        if let Event::End(_) = event {
            let (object, filled) = open.pop().unwrap_or_default();
            if filled && pretty {
                out.line(open.len());
            }
            out.push(if object { "}" } else { "]" });
            return !out.full();
        }
        if !std::mem::take(&mut after_key) {
            match open.last_mut() {
                Some((_, filled)) => {
                    if std::mem::replace(filled, true) {
                        out.push(",");
                    }
                    if pretty {
                        out.line(open.len());
                    }
                }
                None if std::mem::replace(&mut any, true) => out.push("\n"),
                None => {}
            }
        }
        match event {
            Event::Begin(object, _) => {
                out.push(if object { "{" } else { "[" });
                open.push((object, false));
            }
            Event::Key(range) => {
                out.push(&text[range]);
                out.push(if pretty { ": " } else { ":" });
                after_key = true;
            }
            Event::Value(range) => out.push(&text[range]),
            Event::End(_) => {}
        }
        !out.full()
    })
}

pub(super) enum Kind {
    /// Null, boolean, number or string: read from the text when needed.
    Plain,
    Array(Vec<u32>),
    Object(Vec<(String, u32)>),
}

pub(super) struct Node {
    pub kind: Kind,
    pub range: Range<usize>,
}

/// Values in the order they open; the first is the root.
pub(super) struct Doc<'a> {
    pub text: &'a str,
    pub nodes: Vec<Node>,
}

impl<'a> Doc<'a> {
    pub fn parse(text: &'a str) -> Result<Self> {
        let mut nodes: Vec<Node> = Vec::new();
        let mut open: Vec<u32> = Vec::new();
        let mut key = String::new();
        let mut roots = 0;
        let mut too_large = false;
        let result = walk(text, |event| {
            let node = match event {
                Event::Key(range) => {
                    key = unescape(&text[range]);
                    return true;
                }
                Event::End(end) => {
                    if let Some(node) = open.pop().and_then(|i| nodes.get_mut(i as usize)) {
                        node.range.end = end;
                    }
                    return true;
                }
                Event::Begin(object, at) => Node {
                    kind: if object {
                        Kind::Object(Vec::new())
                    } else {
                        Kind::Array(Vec::new())
                    },
                    range: at..at,
                },
                Event::Value(range) => Node {
                    kind: Kind::Plain,
                    range,
                },
            };
            if nodes.len() >= MAX_NODES {
                too_large = true;
                return false;
            }
            let id = nodes.len() as u32;
            match open.last().and_then(|p| nodes.get_mut(*p as usize)) {
                Some(parent) => match &mut parent.kind {
                    Kind::Array(items) => items.push(id),
                    Kind::Object(items) => {
                        // Of repeated names, the last wins.
                        let name = std::mem::take(&mut key);
                        items.push((name, id));
                    }
                    Kind::Plain => {}
                },
                None => roots += 1,
            }
            if !matches!(node.kind, Kind::Plain) {
                open.push(id);
            }
            nodes.push(node);
            true
        });
        if too_large {
            return Err(Error::invalid("the body is too large to filter"));
        }
        result.map_err(|e| {
            let before = &text.as_bytes()[..e.at.min(text.len())];
            let line = before.iter().filter(|b| **b == b'\n').count() + 1;
            Error::invalid(format!("the body is not valid JSON (line {line})"))
        })?;
        if roots > 1 {
            // Several values, one per line: filtered as an array.
            let mut children = Vec::new();
            let mut end = 0;
            for (i, node) in nodes.iter().enumerate() {
                if node.range.start >= end {
                    children.push(i as u32 + 1);
                    end = node.range.end;
                }
            }
            for node in &mut nodes {
                match &mut node.kind {
                    Kind::Array(items) => items.iter_mut().for_each(|i| *i += 1),
                    Kind::Object(items) => items.iter_mut().for_each(|(_, i)| *i += 1),
                    Kind::Plain => {}
                }
            }
            nodes.insert(
                0,
                Node {
                    kind: Kind::Array(children),
                    range: 0..text.len(),
                },
            );
        }
        for node in &mut nodes {
            if let Kind::Object(items) = &mut node.kind {
                drop_repeated(items);
            }
        }
        Ok(Self { text, nodes })
    }

    pub fn source(&self, node: u32) -> &'a str {
        &self.text[self.nodes[node as usize].range.clone()]
    }

    pub fn write(&self, node: u32, pretty: bool, out: &mut Out) {
        // Part of a valid text.
        let _ = write(self.source(node), pretty, out);
    }
}

fn drop_repeated(items: &mut Vec<(String, u32)>) {
    let mut last = std::collections::HashMap::with_capacity(items.len());
    for (name, id) in items.iter() {
        last.insert(name.clone(), *id);
    }
    if last.len() < items.len() {
        items.retain(|(name, id)| last.get(name) == Some(id));
    }
}

/// A string with its quotes, to its value. A half surrogate pair becomes U+FFFD.
pub(super) fn unescape(raw: &str) -> String {
    let inner = raw.trim_matches('"');
    let inner = raw.get(1..raw.len().saturating_sub(1)).unwrap_or(inner);
    if !inner.contains('\\') {
        return inner.to_owned();
    }
    let mut units: Vec<u16> = Vec::new();
    let mut out = String::with_capacity(inner.len());
    let flush = |units: &mut Vec<u16>, out: &mut String| {
        out.extend(char::decode_utf16(units.drain(..)).map(|c| c.unwrap_or('\u{fffd}')));
    };
    let mut rest = inner;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c != '\\' {
            flush(&mut units, &mut out);
            out.push(c);
            continue;
        }
        let Some(kind) = rest.chars().next() else {
            break;
        };
        rest = &rest[kind.len_utf8()..];
        if kind == 'u' {
            let unit = rest.get(..4).and_then(|h| u16::from_str_radix(h, 16).ok());
            units.push(unit.unwrap_or(0xfffd));
            rest = rest.get(4..).unwrap_or_default();
            continue;
        }
        flush(&mut units, &mut out);
        out.push(match kind {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'b' => '\u{8}',
            'f' => '\u{c}',
            other => other,
        });
    }
    flush(&mut units, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(text: &str) -> Option<String> {
        super::super::pretty_json(text)
    }

    #[test]
    fn keeps_numbers_keys_and_escapes() {
        let text =
            r#" {"z": 1.0, "a":1E400,"a":-0,"é":"\u00e9\/","e":{},"l":[ ],"n":[[],{"x":null}]} "#;
        assert_eq!(
            show(text).unwrap(),
            "{\n  \"z\": 1.0,\n  \"a\": 1E400,\n  \"a\": -0,\n  \"é\": \"\\u00e9\\/\",\n  \"e\": {},\n  \"l\": [],\n  \"n\": [\n    [],\n    {\n      \"x\": null\n    }\n  ]\n}"
        );
        assert_eq!(
            show("{\"a\":1}\n[2]").unwrap(),
            "{\n  \"a\": 1\n}\n[\n  2\n]"
        );
    }

    #[test]
    fn invalid_text() {
        for text in [
            "",
            "{",
            "[1,]",
            "{\"a\"}",
            "{,}",
            "[1 2]",
            "nul",
            "01x",
            "\"a",
            "[1}",
            "{\"a\":1,}",
            "-",
            "1.",
        ] {
            assert!(show(text).is_none(), "{text}");
        }
        assert!(looks_like("{\"a\": [1, tr"));
        assert!(!looks_like("{a: 1}"));
    }

    #[test]
    fn unescapes() {
        assert_eq!(
            unescape(r#""a\n\u00e9\ud83d\ude00\ud800x\"""#),
            "a\né😀\u{fffd}x\""
        );
    }
}
