//! Schemas of OpenAPI 3.0 in the form of 3.1, which is plain JSON Schema.
use serde_json::{Map, Value, json};

/// Places whose keys are names, not keywords.
const NAMES: [&str; 6] = [
    "properties",
    "patternProperties",
    "$defs",
    "definitions",
    "schemas",
    "dependentSchemas",
];
/// Data: what looks like a keyword inside is not one.
const DATA: [&str; 7] = [
    "example", "examples", "default", "enum", "const", "value", "mapping",
];

/// Applies to every schema found in `value`.
pub(crate) fn modernise(value: &mut Value) {
    walk(value, false, 0);
}

fn walk(value: &mut Value, names: bool, depth: usize) {
    if depth > 512 {
        return;
    }
    match value {
        Value::Object(o) => {
            for (key, v) in o.iter_mut() {
                if names {
                    walk(v, false, depth + 1);
                } else if !DATA.contains(&key.as_str()) {
                    walk(v, NAMES.contains(&key.as_str()), depth + 1);
                }
            }
            if !names {
                keywords(o);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| walk(v, false, depth + 1)),
        _ => {}
    }
}

fn keywords(o: &mut Map<String, Value>) {
    for (exclusive, limit) in [
        ("exclusiveMinimum", "minimum"),
        ("exclusiveMaximum", "maximum"),
    ] {
        match o.get(exclusive) {
            Some(Value::Bool(true)) => {
                o.shift_remove(exclusive);
                if let Some(n) = o.shift_remove(limit) {
                    o.insert(exclusive.into(), n);
                }
            }
            Some(Value::Bool(false)) => {
                o.shift_remove(exclusive);
            }
            _ => {}
        }
    }
    match o.get("nullable") {
        Some(Value::Bool(true)) => {
            o.shift_remove("nullable");
            nullable(o);
        }
        Some(Value::Bool(false)) => {
            o.shift_remove("nullable");
        }
        _ => {}
    }
}

fn nullable(o: &mut Map<String, Value>) {
    if let Some(Value::Array(options)) = o.get_mut("enum")
        && !options.contains(&Value::Null)
    {
        options.push(Value::Null);
    }
    let combined = ["$ref", "allOf", "oneOf", "anyOf"]
        .iter()
        .any(|k| o.contains_key(*k));
    if !combined {
        if let Some(t) = o.get_mut("type")
            && t.is_string()
        {
            *t = json!([t.clone(), "null"]);
        }
        return;
    }
    // Without `type`, the letter of 3.0 gives `nullable` no effect, but nobody means that.
    let inner = std::mem::take(o);
    o.insert(
        "anyOf".into(),
        json!([Value::Object(inner), {"type": "null"}]),
    );
}

/// Takes out what only exists in 3.2, or writes it as 3.1 does.
pub(super) fn downgrade(root: &mut Value) {
    if let Value::Object(o) = root {
        o.shift_remove("$self");
        for tag in o
            .get_mut("tags")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object_mut)
        {
            for k in ["summary", "parent", "kind"] {
                tag.shift_remove(k);
            }
        }
        if let Some(Value::Object(c)) = o.get_mut("components") {
            c.shift_remove("mediaTypes");
        }
    }
    older(root, false, 0);
}

fn older(value: &mut Value, names: bool, depth: usize) {
    if depth > 512 {
        return;
    }
    let o = match value {
        Value::Object(o) => o,
        Value::Array(a) => {
            a.retain(|p| p.get("in").and_then(Value::as_str) != Some("querystring"));
            return a.iter_mut().for_each(|v| older(v, false, depth + 1));
        }
        _ => return,
    };
    if !names {
        o.shift_remove("additionalOperations");
        o.shift_remove("prefixEncoding");
        o.shift_remove("itemEncoding");
        o.shift_remove("oauth2MetadataUrl");
        // A stream is described as the list of what it carries.
        if let Some(item) = o.shift_remove("itemSchema") {
            o.entry("schema")
                .or_insert_with(|| json!({"type": "array", "items": item}));
        }
        for k in ["dataValue", "serializedValue"] {
            if let Some(v) = o.shift_remove(k) {
                o.entry("value").or_insert(v);
            }
        }
        // Operations and flows, not properties with these names.
        if o.get("query").is_some_and(|q| q.get("responses").is_some()) {
            o.shift_remove("query");
        }
        if let Some(Value::Object(flows)) = o.get_mut("flows") {
            flows.shift_remove("deviceAuthorization");
        }
        let is =
            |o: &Map<String, Value>, k: &str, v: &str| o.get(k).and_then(Value::as_str) == Some(v);
        if is(o, "in", "cookie") && is(o, "style", "cookie") {
            o.insert("style".into(), "form".into());
        }
        if ["http", "apiKey", "oauth2", "openIdConnect", "mutualTLS"]
            .iter()
            .any(|t| is(o, "type", t))
        {
            o.shift_remove("deprecated");
        }
        for server in o
            .get_mut("servers")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object_mut)
        {
            server.shift_remove("name");
        }
    }
    for (key, v) in o.iter_mut() {
        if names {
            older(v, false, depth + 1);
        } else if key == "responses" {
            for r in v.as_object_mut().into_iter().flat_map(|r| r.values_mut()) {
                if let Value::Object(r) = r {
                    let about = r.shift_remove("summary");
                    if !r.contains_key("$ref") {
                        r.entry("description")
                            .or_insert_with(|| about.unwrap_or_else(|| "".into()));
                    }
                }
                older(r, false, depth + 1);
            }
        } else if key == "examples" {
            v.as_object_mut()
                .into_iter()
                .flat_map(|e| e.values_mut())
                .for_each(|e| older(e, false, depth + 1));
        } else if !DATA.contains(&key.as_str()) {
            older(v, NAMES.contains(&key.as_str()), depth + 1);
        }
    }
}
