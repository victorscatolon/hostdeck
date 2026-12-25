//! Address of a request to a server and a path of OpenAPI.
use crate::Document;
use crate::assemble::object;
use crate::fill::Values;
use hostdeck_core::api::{ApiEnvironment, ApiVariable};
use serde_json::{Map, Value, json};

/// Splits an address after the host, or after the variable that stands for it.
pub(super) fn split(url: &str) -> (String, String) {
    let url = url.trim();
    let start = match url.find("://") {
        // `{{scheme}}://`, but not a variable that comes later.
        Some(at) if !url[..at].contains('/') => at + 3,
        _ => 0,
    };
    let end = url[start..].find('/').map_or(url.len(), |i| start + i);
    let (base, path) = url.split_at(end);
    let base = match start {
        0 if base.is_empty() || base.starts_with("{{") => base.to_owned(),
        0 if ["localhost", "127."].iter().any(|h| base.starts_with(h)) => format!("http://{base}"),
        0 => format!("https://{base}"),
        _ => base.to_owned(),
    };
    (
        base,
        if path.is_empty() {
            "/".into()
        } else {
            path.into()
        },
    )
}

/// Path with `{name}`, and the names in order. A variable becomes a parameter too.
pub(super) fn template(path: &str) -> (String, Vec<String>) {
    let mut names = Vec::new();
    let mut segments = Vec::new();
    for segment in path.split('/') {
        if let Some(name) = segment.strip_prefix(':').filter(|n| !n.is_empty()) {
            names.push(name.replace(['{', '}'], ""));
            segments.push(format!("{{{}}}", name.replace(['{', '}'], "")));
            continue;
        }
        let mut done = String::new();
        let mut rest = segment;
        while let Some((before, after)) = rest.split_once("{{") {
            let Some((name, end)) = after.split_once("}}") else {
                break;
            };
            let name = name.trim().replace(['{', '}'], "");
            done.push_str(&literal(before));
            done.push_str(&format!("{{{name}}}"));
            names.push(name);
            rest = end;
        }
        done.push_str(&literal(rest));
        segments.push(done);
    }
    (segments.join("/"), names)
}
fn literal(text: &str) -> String {
    text.replace('{', "%7B").replace('}', "%7D")
}

/// The path without the names, which do not tell two paths apart.
pub(super) fn shape(path: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in path.chars() {
        match c {
            '{' => {
                inside = true;
                out.push('{');
            }
            '}' => {
                inside = false;
                out.push('}');
            }
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// Server Object of a base, whose own value may have variables.
fn server(url: &str, values: &Values, about: &str) -> Value {
    let mut out = String::new();
    let mut variables = Map::new();
    let mut rest = url;
    while let Some((before, after)) = rest.split_once("{{") {
        let Some((name, end)) = after.split_once("}}") else {
            break;
        };
        let name = name.trim();
        out.push_str(&literal(before));
        out.push_str(&format!("{{{name}}}"));
        let value = values
            .get(name)
            .and_then(|v| values.fill(v))
            .unwrap_or_default();
        variables.insert(name.into(), json!({"default": value}));
        rest = end;
    }
    out.push_str(&literal(rest));
    let out = match out.trim_end_matches('/') {
        "" => "/",
        o => o,
    };
    let mut s = object([("url", out.into())]);
    if !about.is_empty() {
        s.insert("description".into(), about.into());
    }
    if !variables.is_empty() {
        s.insert("variables".into(), Value::Object(variables));
    }
    Value::Object(s)
}

/// Servers of a base: when it is a variable, one per environment that gives it a value.
pub(super) fn servers(base: &str, doc: &Document, values: &Values) -> Vec<Value> {
    let Some(name) = base
        .strip_prefix("{{")
        .and_then(|b| b.strip_suffix("}}"))
        .filter(|n| !n.contains("{{"))
        .map(str::trim)
    else {
        return vec![server(base, values, "")];
    };
    let find = |all: &'_ [ApiVariable]| {
        all.iter()
            .find(|v| v.key == name && v.enabled && !v.secret && !v.value.value.is_empty())
            .map(|v| v.value.value.clone())
    };
    let mut out: Vec<Value> = Vec::new();
    let environments = |e: &ApiEnvironment| Some((find(&e.variables)?, e.name.clone()));
    let own = doc
        .collection
        .as_ref()
        .and_then(|c| find(&c.variables))
        .map(|v| (v, String::new()));
    let all: Vec<(String, String)> = doc.environments.iter().filter_map(environments).collect();
    for (url, about) in own.into_iter().chain(all) {
        let new = server(&url, values, &about);
        match out.iter_mut().find(|s| s.get("url") == new.get("url")) {
            // The value of the collection is usually that of one of them.
            Some(same) if same.get("description").is_none() => *same = new,
            Some(_) => {}
            None => out.push(new),
        }
    }
    if out.is_empty() {
        out.push(server(base, values, ""));
    }
    out
}
