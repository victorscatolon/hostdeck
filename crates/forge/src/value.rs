//! Reads the JSON of the services, where a field may be missing in an older version.
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}

/// `None` also for an empty text.
pub fn some_text(v: &Value, key: &str) -> Option<String> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

pub fn flag(v: &Value, key: &str) -> bool {
    v[key].as_bool().unwrap_or(false)
}

pub fn count(v: &Value, key: &str) -> u32 {
    v[key]
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .unwrap_or_default()
}

pub fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v[key].as_array().into_iter().flatten()
}

/// A number or a text with a number, as text.
pub fn id(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Milliseconds of a date in RFC 3339.
pub fn time(v: &Value, key: &str) -> Option<i64> {
    let date = OffsetDateTime::parse(v[key].as_str()?, &Rfc3339).ok()?;
    i64::try_from(date.unix_timestamp_nanos() / 1_000_000).ok()
}
