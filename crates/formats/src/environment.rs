//! Files that only have environments: Hoppscotch, Thunder Client, Bruno, `http-client.env.json` and
//! `.env`. Those of Postman and Insomnia are read with their collections.
use crate::assemble::{Assembly, list, text};
use crate::common::{MAX_ITEMS, looks_like_secret, text_of};
use crate::detect::Source;
use crate::{Document, common::unsupported};
use portopus_core::Result;
use portopus_core::api::{ApiFormat, ApiValue, ApiVariable};
use serde_json::{Map, Value};

/// `.env`, `.env.local` and `prod.env`.
pub(crate) fn is_dotenv(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == ".env"
        || (name.starts_with(".env.") && !name.ends_with(".json"))
        || name.ends_with(".env")
}

/// Pasted text without a name: every line has to be an assignment or a comment.
pub(crate) fn looks_like_dotenv(text: &str) -> bool {
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .peekable();
    lines.peek().is_some() && lines.all(|l| assignment(l).is_some())
}

/// `name` in lower case. `None` leaves it to the other formats.
pub(crate) fn of_value(name: &str, value: &Value) -> Option<ApiFormat> {
    if name.ends_with(".env.json") && value.is_object() {
        return Some(ApiFormat::HttpEnvironment);
    }
    if text(value, "client") == "Thunder Client" || text(value, "clientName") == "Thunder Client" {
        // Its collections have requests.
        let environment = !text(value, "environmentName").is_empty()
            || (value.get("requests").is_none() && !rows(value).is_empty());
        return environment.then_some(ApiFormat::ThunderClient);
    }
    if value
        .pointer("/info/type")
        .is_some_and(|t| t == "bruno-environment")
    {
        return Some(ApiFormat::Bruno);
    }
    let first = match value {
        Value::Array(all) => all.first()?,
        one => one,
    };
    // A collection of Hoppscotch may have variables, but also requests.
    if first.get("name").is_none() || first.get("requests").is_some() {
        return None;
    }
    let variables = first.get("variables")?.as_array()?;
    match variables.first() {
        // Without variables, the version is what tells it.
        None => first.get("v").map(|_| ApiFormat::Hoppscotch),
        Some(v) if v.get("key").is_some() => Some(ApiFormat::Hoppscotch),
        Some(v) if v.get("name").is_some() && v.get("value").is_some() => Some(ApiFormat::Bruno),
        Some(_) => None,
    }
}

pub(crate) fn read(source: &Source, format: ApiFormat) -> Result<Vec<Document>> {
    let mut out = Assembly::new(format, "");
    // "staging" for `staging.env`, and the file itself for `.env`.
    let file = source.name.as_str();
    let stem = match file.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() && !file.starts_with('.') => stem,
        _ => file,
    };
    let fallback = if stem.is_empty() { "Environment" } else { stem };
    let null = Value::Null;
    let root = source.value.as_ref().unwrap_or(&null);
    match format {
        ApiFormat::Dotenv => {
            out.environment(fallback, dotenv(&source.text));
        }
        ApiFormat::HttpEnvironment => http(root, &mut out),
        _ => {
            let several = match root {
                Value::Array(all) => all.as_slice(),
                one => match one.get("environments") {
                    Some(Value::Array(all)) => all.as_slice(),
                    _ => std::slice::from_ref(one),
                },
            };
            for e in several.iter().take(MAX_ITEMS) {
                let name = [text(e, "environmentName"), text(e, "name")];
                let name = name.into_iter().find(|n| !n.trim().is_empty());
                let variables = rows(e).iter().filter_map(variable).collect();
                out.environment(name.unwrap_or(fallback), variables);
            }
        }
    }
    if out.environments.is_empty() {
        return Err(unsupported("the file has no environment"));
    }
    Ok(vec![out.finish_environments()])
}

fn rows(environment: &Value) -> &[Value] {
    let named = list(environment, "variables");
    let rows = if named.is_empty() {
        list(environment, "data")
    } else {
        named
    };
    &rows[..rows.len().min(MAX_ITEMS)]
}

fn variable(row: &Value) -> Option<ApiVariable> {
    let key = [text(row, "key"), text(row, "name")];
    let key = key.into_iter().find(|k| !k.is_empty())?;
    // Hoppscotch keeps what is in use apart from what is shared.
    let value = ["value", "currentValue", "initialValue"]
        .iter()
        .filter_map(|k| text_of(row.get(k)?))
        .find(|v| !v.is_empty())
        .unwrap_or_default();
    let is = |k: &str, wanted: bool| row.get(k) == Some(&Value::Bool(wanted));
    Some(ApiVariable {
        key: key.to_owned(),
        secret: is("secret", true) || looks_like_secret(key, &value),
        enabled: !is("enabled", false) && !is("isActive", false),
        value: ApiValue::plain(value),
        ..ApiVariable::default()
    })
}

/// One environment per key; `$shared` is in effect in all of them.
fn http(root: &Value, out: &mut Assembly) {
    let none = Map::new();
    let root = root.as_object().unwrap_or(&none);
    let shared = root.get("$shared").and_then(Value::as_object);
    for (name, own) in root.iter().take(MAX_ITEMS) {
        let Some(own) = own.as_object().filter(|_| name != "$shared") else {
            continue;
        };
        let inherited = shared.into_iter().flatten();
        let all = inherited
            .filter(|(k, _)| !own.contains_key(*k))
            .chain(own.iter());
        let variables = all
            // Settings of the client itself, such as "SSLConfiguration" and "Security".
            .filter(|(_, v)| !v.is_object())
            .take(MAX_ITEMS)
            .map(|(k, v)| plain(k, text_of(v).unwrap_or_default()))
            .collect();
        out.environment(name, variables);
    }
}

fn plain(key: &str, value: String) -> ApiVariable {
    ApiVariable {
        key: key.to_owned(),
        secret: looks_like_secret(key, &value),
        enabled: true,
        value: ApiValue::plain(value),
        ..ApiVariable::default()
    }
}

/// Name and raw text after the `=`.
fn assignment(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split_once('=')?;
    let name = name.trim();
    let name = match name.strip_prefix("export") {
        Some(rest) if rest.starts_with([' ', '\t']) => rest.trim_start(),
        _ => name,
    };
    let valid = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    valid.then_some((name, value))
}

/// The last of a repeated name wins. `${OTHER}` is not replaced.
fn dotenv(text: &str) -> Vec<ApiVariable> {
    let text = text.replace("\r\n", "\n");
    let mut out: Vec<ApiVariable> = Vec::new();
    let mut rest = text.trim_start_matches('\u{feff}');
    while !rest.is_empty() && out.len() < MAX_ITEMS {
        let (line, next) = rest.split_once('\n').unwrap_or((rest, ""));
        let Some((name, raw)) = assignment(line) else {
            rest = next;
            continue;
        };
        // With the lines below, because quotes may span them.
        let from = &rest[line.len() - raw.trim_start().len()..];
        let (value, after) = quoted(from).unwrap_or_else(|| (unquoted(raw).to_owned(), next));
        out.retain(|v| v.key != name);
        out.push(plain(name, value));
        rest = after;
    }
    out
}

/// `#` only starts a comment after a space: passwords have it in the middle.
fn unquoted(raw: &str) -> &str {
    let comment = raw
        .char_indices()
        .find(|&(i, c)| c == '#' && raw[..i].ends_with([' ', '\t']))
        .map_or(raw.len(), |(i, _)| i);
    raw[..comment].trim()
}

/// Value and the lines after it. `None` without quotes, or if they do not close.
fn quoted(text: &str) -> Option<(String, &str)> {
    let quote = text.chars().next().filter(|c| "\"'`".contains(*c))?;
    let mut value = String::new();
    let mut chars = text.char_indices().skip(1);
    while let Some((i, c)) = chars.next() {
        if c == quote {
            let (tail, after) = text[i + 1..]
                .split_once('\n')
                .unwrap_or((&text[i + 1..], ""));
            let tail = tail.trim();
            return (tail.is_empty() || tail.starts_with('#')).then_some((value, after));
        }
        if c != '\\' || quote != '"' {
            value.push(c);
            continue;
        }
        match chars.next()?.1 {
            'n' => value.push('\n'),
            'r' => value.push('\r'),
            't' => value.push('\t'),
            c @ ('"' | '\\' | '$') => value.push(c),
            c => value.extend(['\\', c]),
        }
    }
    None
}
