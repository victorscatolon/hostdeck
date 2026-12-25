//! Schemas from examples, for the formats that ask for one.
use crate::assemble::object;
use serde_json::{Map, Value, json};

const MAX_DEPTH: usize = 40;
/// Items of a list looked at.
const MAX_ITEMS: usize = 200;

/// Schema every value fits in. `None` without values.
pub(super) fn schema(values: &[&Value]) -> Option<Value> {
    build(values, 0)
}

fn build(values: &[&Value], depth: usize) -> Option<Value> {
    if values.is_empty() {
        return None;
    }
    if depth > MAX_DEPTH {
        return Some(json!({}));
    }
    let mut types: Vec<&str> = Vec::new();
    for v in values {
        let t = match v {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        if !types.contains(&t) {
            types.push(t);
        }
    }
    if types.contains(&"number") {
        types.retain(|t| *t != "integer");
    }
    // Null says that it may be missing, not what it is.
    types.sort_by_key(|t| *t == "null");
    let mut out = object([(
        "type",
        match types.as_slice() {
            [one] => json!(one),
            many => json!(many),
        },
    )]);
    let texts: Vec<&str> = values.iter().filter_map(|v| v.as_str()).collect();
    if let Some(f) = format(&texts) {
        out.insert("format".into(), f.into());
    }
    let objects: Vec<&Map<String, Value>> = values.iter().filter_map(|v| v.as_object()).collect();
    if !objects.is_empty() {
        let mut names: Vec<&String> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for o in &objects {
            for k in o.keys() {
                if seen.insert(k) {
                    names.push(k);
                }
            }
        }
        let mut properties = Map::new();
        let mut required = Vec::new();
        for k in names {
            let found: Vec<&Value> = objects.iter().filter_map(|o| o.get(k)).collect();
            if found.len() == objects.len() {
                required.push(Value::String(k.clone()));
            }
            properties.insert(k.clone(), build(&found, depth + 1).unwrap_or_default());
        }
        out.insert("properties".into(), Value::Object(properties));
        if !required.is_empty() {
            out.insert("required".into(), Value::Array(required));
        }
    }
    if types.contains(&"array") {
        let items: Vec<&Value> = values
            .iter()
            .filter_map(|v| v.as_array())
            .flatten()
            .take(MAX_ITEMS)
            .collect();
        out.insert(
            "items".into(),
            build(&items, depth + 1).unwrap_or_else(|| json!({})),
        );
    }
    Some(Value::Object(out))
}

/// Only the formats that cannot be mistaken, and only if every text has it.
fn format(texts: &[&str]) -> Option<&'static str> {
    let all = |f: fn(&str) -> bool| !texts.is_empty() && texts.iter().all(|t| f(t));
    if all(is_uuid) {
        Some("uuid")
    } else if all(is_date) {
        Some("date")
    } else if all(is_date_time) {
        Some("date-time")
    } else if all(is_uri) {
        Some("uri")
    } else {
        None
    }
}

/// `0` stands for any digit.
fn shape(text: &str, pattern: &str) -> bool {
    text.len() == pattern.len()
        && text.bytes().zip(pattern.bytes()).all(|(t, p)| match p {
            b'0' => t.is_ascii_digit(),
            p => t == p,
        })
}
fn is_uuid(t: &str) -> bool {
    t.len() == 36
        && t.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}
fn is_date(t: &str) -> bool {
    shape(t, "0000-00-00") && t[5..7] <= *"12" && t[8..10] <= *"31"
}
fn is_date_time(t: &str) -> bool {
    let zone = |z: &str| z == "Z" || shape(z, "+00:00") || shape(z, "-00:00");
    t.is_ascii()
        && t.len() >= 20
        && is_date(&t[..10])
        && shape(&t[10..19], "T00:00:00")
        && match t[19..].strip_prefix('.') {
            Some(rest) => {
                let end = rest
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(rest.len());
                end > 0 && zone(&rest[end..])
            }
            None => zone(&t[19..]),
        }
}
fn is_uri(t: &str) -> bool {
    (t.starts_with("https://") || t.starts_with("http://"))
        && t.is_ascii()
        && !t.contains([' ', '<', '>', '"', '{', '}', '\\', '^', '`', '|'])
}
