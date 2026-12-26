//! Insomnia: exports of version 4 (a flat list) and files of version 5 (a tree).
use crate::assemble::{Assembly, list, object, text};
use crate::common::unsupported;
use crate::detect::Source;
use crate::{Document, yaml};
use portopus_core::Result;
use portopus_core::api::ApiFormat;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

mod auth;
mod build;
mod template;

pub fn read(source: &Source) -> Result<Vec<Document>> {
    let parsed;
    let root = match &source.value {
        Some(v) => v,
        None => {
            parsed = yaml::parse(&source.text)?;
            &parsed
        }
    };
    if text(root, "_type") == "export" {
        return flat(root);
    }
    let kind = text(root, "type").split('/').next().unwrap_or_default();
    match kind {
        "collection.insomnia.rest" | "spec.insomnia.rest" => {
            Ok(vec![build::collection(ApiFormat::Insomnia5, root)?])
        }
        "environment.insomnia.rest" => {
            let mut out = Assembly::new(ApiFormat::Insomnia5, "");
            build::environments(
                root.get("environments").unwrap_or(&Value::Null),
                text(root, "name"),
                true,
                &mut out,
            );
            Ok(vec![out.finish_environments()])
        }
        _ => Err(unsupported("this kind of Insomnia file is not supported")),
    }
}

/// Puts the list in the shape of version 5, a tree for each workspace.
fn flat(root: &Value) -> Result<Vec<Document>> {
    let mut children: HashMap<&str, Vec<&Value>> = HashMap::new();
    let mut workspaces = Vec::new();
    for r in list(root, "resources") {
        if text(r, "_type") == "workspace" {
            workspaces.push(r);
        } else {
            children.entry(text(r, "parentId")).or_default().push(r);
        }
    }
    let mut out = Vec::new();
    for w in workspaces {
        let tree = tree(w, &children);
        out.push(build::collection(ApiFormat::Insomnia4, &tree)?);
    }
    if out.is_empty() {
        return Err(unsupported("the Insomnia export has no workspace"));
    }
    Ok(out)
}

fn tree(workspace: &Value, children: &HashMap<&str, Vec<&Value>>) -> Value {
    let id = text(workspace, "_id");
    let mut root = object([
        ("name", text(workspace, "name").into()),
        (
            "meta",
            json!({"description": text(workspace, "description")}),
        ),
        ("collection", items(id, children, 0)),
    ]);
    let own = children.get(id).map(Vec::as_slice).unwrap_or_default();
    let mut others = Vec::new();
    for r in own {
        match text(r, "_type") {
            "environment" => {
                let mut base = r.as_object().cloned().unwrap_or_default();
                let subs: Vec<Value> = sorted(text(r, "_id"), children)
                    .into_iter()
                    .filter(|e| text(e, "_type") == "environment")
                    .cloned()
                    .collect();
                base.insert("subEnvironments".into(), subs.into());
                root.insert("environments".into(), Value::Object(base));
            }
            "cookie_jar" => {
                root.insert("cookieJar".into(), (*r).clone());
            }
            "unit_test_suite" => others.push(text(r, "name")),
            "api_spec" if !text(r, "contents").trim().is_empty() => {
                root.insert("spec".into(), json!({"contents": true}));
            }
            _ => {}
        }
    }
    if !others.is_empty() {
        root.insert(
            "testSuites".into(),
            others.iter().map(|n| json!({"name": n})).collect(),
        );
    }
    Value::Object(root)
}

fn sorted<'a>(id: &str, children: &HashMap<&str, Vec<&'a Value>>) -> Vec<&'a Value> {
    let mut own = children.get(id).cloned().unwrap_or_default();
    let key = |v: &Value| v.get("metaSortKey").and_then(Value::as_f64).unwrap_or(0.0);
    own.sort_by(|a, b| key(a).total_cmp(&key(b)));
    own
}

fn items(id: &str, children: &HashMap<&str, Vec<&Value>>, depth: usize) -> Value {
    // An `_id` that is its own parent never ends.
    if depth > crate::common::MAX_FOLDER_DEPTH || id.is_empty() {
        return Value::Array(Vec::new());
    }
    sorted(id, children)
        .into_iter()
        .filter_map(|r| {
            let kind = text(r, "_type");
            let mut out = r.as_object()?.clone();
            match kind {
                "request_group" => {
                    out.insert(
                        "children".into(),
                        items(text(r, "_id"), children, depth + 1),
                    );
                }
                "request" | "grpc_request" | "websocket_request" | "socketio_request" => {
                    out.insert("kind".into(), kind.into());
                }
                _ => return None,
            }
            // The payload of a WebSocket is a resource of its own.
            if kind == "websocket_request"
                && let Some(p) = children
                    .get(text(r, "_id"))
                    .and_then(|c| c.iter().find(|c| text(c, "_type") == "websocket_payload"))
            {
                out.insert("body".into(), (*p).clone());
            }
            nest(&mut out);
            Some(Value::Object(out))
        })
        .collect()
}

/// Fields that version 5 has in groups.
fn nest(o: &mut Map<String, Value>) {
    let mut take = |name: &str, fields: &[(&str, &str)]| {
        let group: Map<String, Value> = fields
            .iter()
            .filter_map(|(old, new)| Some(((*new).to_owned(), o.get(*old)?.clone())))
            .collect();
        o.insert(name.into(), Value::Object(group));
    };
    take("meta", &[("description", "description")]);
    take(
        "scripts",
        &[
            ("preRequestScript", "preRequest"),
            ("afterResponseScript", "afterResponse"),
        ],
    );
    take(
        "cookies",
        &[
            ("settingSendCookies", "send"),
            ("settingStoreCookies", "store"),
        ],
    );
    take(
        "settings",
        &[
            ("settingEncodeUrl", "encodeUrl"),
            ("settingFollowRedirects", "followRedirects"),
            ("cookies", "cookies"),
        ],
    );
    o.shift_remove("cookies");
}
