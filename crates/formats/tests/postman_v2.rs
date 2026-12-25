//! Reading a collection and writing it back gives the same JSON.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hostdeck_core::api::{ApiAuthKind, ApiFormat};
use hostdeck_formats::{Document, Input, ReadOptions, WriteOptions, read, write};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn paths(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).unwrap();
    let mut out: Vec<_> = entries.map(|e| e.unwrap().path()).collect();
    out.retain(|p| p.extension().is_some_and(|e| e == "json"));
    out.sort();
    out
}

/// First difference, with its path.
fn difference(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            if x.keys().ne(y.keys()) {
                let keys =
                    |m: &serde_json::Map<String, Value>| m.keys().cloned().collect::<Vec<_>>();
                return Some(format!("{at}: keys {:?} != {:?}", keys(x), keys(y)));
            }
            x.iter()
                .find_map(|(k, v)| difference(v, &y[k], &format!("{at}/{k}")))
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{at}: {} items != {}", x.len(), y.len()));
            }
            let mut pairs = x.iter().zip(y).enumerate();
            pairs.find_map(|(i, (v, w))| difference(v, w, &format!("{at}/{i}")))
        }
        _ if a == b => None,
        // Secrets in places our records do not have: left out on purpose.
        (Value::String(_), Value::String(blank))
            if at.contains("originalRequest")
                || at.contains("certificate")
                || at.contains("/data/") =>
        {
            let blanked = blank.is_empty() || blank.contains("=") || blank.contains("\"\"");
            (!blanked).then(|| format!("{at}: {a:.200} != {b:.200}"))
        }
        _ => Some(format!("{at}: {a:.200} != {b:.200}")),
    }
}

fn round_trip(path: &Path) -> Option<String> {
    let original: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let docs = match read(&Input::Path(path.into()), &ReadOptions::default()) {
        Ok(docs) => docs,
        Err(e) => return Some(e.message),
    };
    // As the records are kept: to JSON and back.
    let options = WriteOptions {
        secrets: true,
        examples: true,
    };
    let (files, _) = write(&docs[0], docs[0].format, &options).unwrap();
    let written: Value = serde_json::from_slice(&files[0].data).unwrap();
    let original = original.get("collection").unwrap_or(&original);
    difference(original, &written, "")
}

#[test]
fn collections_come_back_equal() {
    for path in paths(&fixtures().join("postman2")) {
        assert_eq!(round_trip(&path), None, "{}", path.display());
    }
}

/// Collections outside the repository: `HOSTDECK_COLLECTIONS=folder cargo test -- --ignored`.
#[test]
#[ignore = "needs a folder of collections"]
fn many_collections_come_back_equal() {
    let folder = std::env::var("HOSTDECK_COLLECTIONS").unwrap();
    let mut wrong = 0;
    for path in paths(Path::new(&folder)) {
        if let Some(difference) = round_trip(&path) {
            wrong += 1;
            println!("{}: {difference}", path.file_name().unwrap().display());
        }
    }
    assert_eq!(wrong, 0);
}

fn document(value: Value) -> Document {
    let input = Input::Text {
        name: String::new(),
        text: value.to_string(),
    };
    read(&input, &ReadOptions::default()).unwrap().remove(0)
}

fn collection(item: Value) -> Value {
    let schema = "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";
    json!({"info": {"name": "C", "schema": schema}, "item": item})
}

#[test]
fn authentication_goes_down_the_tree() {
    let auth = |user: &str| json!({"type": "basic", "basic": [{"key": "username", "value": user}, {"key": "password", "value": "p"}]});
    let mut value = collection(json!([
        {"name": "F", "auth": auth("ana"), "item": [
            {"name": "inherits", "request": {"method": "GET", "url": "https://x/a"}},
            {"name": "null", "request": {"method": "GET", "url": "https://x/b", "auth": null}},
            {"name": "none", "request": {"method": "GET", "url": "https://x/c", "auth": {"type": "noauth"}}},
        ]},
        {"name": "G", "item": []},
    ]));
    value["auth"] = auth("root");
    let doc = document(value);
    let kinds: Vec<_> = doc.requests.iter().map(|r| r.auth.kind).collect();
    use ApiAuthKind::{Basic, Inherit, None};
    assert_eq!(kinds, [Inherit, Inherit, None]);
    assert_eq!(doc.folders[0].auth.kind, Basic);
    assert_eq!(doc.folders[0].auth.params["username"].value, "ana");
    assert_eq!(doc.folders[1].auth.kind, Inherit);
    let root = &doc.collection.unwrap().auth;
    assert_eq!(
        (root.kind, root.params["username"].value.as_str()),
        (Basic, "root")
    );
}

#[test]
fn scripts_and_variables() {
    let events = json!([
        {"listen": "prerequest", "script": {"exec": ["a();", "b();"]}},
        {"listen": "test", "script": {"exec": "c();"}},
    ]);
    let mut value = collection(json!([
        {"name": "F", "event": events, "variable": [{"key": "v", "value": "1"}], "item": [
            {"name": "R", "event": events, "request": "https://x"},
        ]},
    ]));
    value["event"] = events.clone();
    let doc = document(value);
    let root = doc.collection.as_ref().unwrap();
    for scripts in [
        &root.scripts,
        &doc.folders[0].scripts,
        &doc.requests[0].scripts,
    ] {
        assert_eq!(
            (scripts.pre_request.as_str(), scripts.test.as_str()),
            ("a();\nb();", "c();")
        );
    }
    assert_eq!(doc.folders[0].variables[0].key, "v");
}

#[test]
fn environments_and_globals() {
    for (scope, format) in [
        ("environment", ApiFormat::PostmanEnvironment),
        ("globals", ApiFormat::PostmanGlobals),
    ] {
        let value = json!({
            "id": "1", "name": "Dev",
            "values": [
                {"key": "base", "value": "https://x", "enabled": true, "type": "default"},
                {"key": "off", "value": "1", "enabled": false},
                {"key": "pass", "value": "hunter2", "enabled": true, "type": "secret"},
            ],
            "_postman_variable_scope": scope,
        });
        let doc = document(value);
        assert_eq!(doc.format, format);
        let e = &doc.environments[0];
        assert_eq!(e.global, scope == "globals");
        let seen: Vec<_> = e
            .variables
            .iter()
            .map(|v| (v.key.as_str(), v.value.value.as_str(), v.enabled, v.secret))
            .collect();
        assert_eq!(
            seen,
            [
                ("base", "https://x", true, false),
                ("off", "1", false, false),
                ("pass", "hunter2", true, true)
            ]
        );
        for secrets in [false, true] {
            let options = WriteOptions {
                secrets,
                examples: true,
            };
            let (files, notes) = write(&doc, format, &options).unwrap();
            let text = String::from_utf8(files[0].data.clone()).unwrap();
            assert_eq!(text.contains("hunter2"), secrets);
            assert_eq!(notes.is_empty(), secrets);
            let back: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(back["_postman_variable_scope"], scope);
            assert_eq!(back["values"][2]["type"], "secret");
        }
    }
}
