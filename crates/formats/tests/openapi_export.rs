#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hostdeck_core::api::*;
use hostdeck_formats::openapi::{self, Current};
use hostdeck_formats::{Document, Input, ReadOptions, WriteOptions, read, write, yaml};
use serde_json::{Value, json};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/openapi")
        .join(name)
}
fn open(name: &str) -> Document {
    read(&Input::Path(fixture(name)), &ReadOptions::default())
        .unwrap()
        .remove(0)
}
fn from_text(text: &str) -> Document {
    let input = Input::Text {
        name: String::new(),
        text: text.into(),
    };
    read(&input, &ReadOptions::default()).unwrap().remove(0)
}
const OPTIONS: WriteOptions = WriteOptions {
    secrets: false,
    examples: true,
};

/// Checks the result against the official schema, and the YAML against the JSON.
fn export(doc: &Document) -> (Value, Vec<ApiConversionNote>) {
    let (files, notes) = write(doc, ApiFormat::Openapi31, &OPTIONS).unwrap();
    assert_eq!(files[0].path, "openapi.yaml");
    let from_yaml = yaml::parse(std::str::from_utf8(&files[0].data).unwrap()).unwrap();
    let (files, _) = openapi::write_as(doc, &OPTIONS, true).unwrap();
    assert_eq!(files[0].path, "openapi.json");
    let value: Value = serde_json::from_slice(&files[0].data).unwrap();
    assert_eq!(from_yaml, value);
    let schema: Value =
        serde_json::from_slice(&std::fs::read(fixture("openapi-3.1-schema.json")).unwrap())
            .unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let problems: Vec<_> = validator
        .iter_errors(&value)
        .map(|e| format!("{}: {:.300}", e.instance_path(), e.to_string()))
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
    (value, notes)
}

fn param(key: &str, value: &str, enabled: bool) -> ApiParam {
    ApiParam {
        key: key.into(),
        value: value.into(),
        enabled,
        description: String::new(),
    }
}
fn variable(key: &str, value: &str) -> ApiVariable {
    ApiVariable {
        key: key.into(),
        value: ApiValue::plain(value),
        enabled: true,
        ..Default::default()
    }
}
fn auth(kind: ApiAuthKind, params: &[(&str, &str)]) -> ApiAuth {
    ApiAuth {
        kind,
        params: params
            .iter()
            .map(|(k, v)| (k.to_string(), ApiValue::plain(*v)))
            .collect(),
        ..Default::default()
    }
}

/// A collection that was never a specification.
fn typed_by_hand() -> Document {
    let folder = |id: &str, parent: Option<&str>, name: &str, sort| ApiFolder {
        id: id.into(),
        parent_id: parent.map(str::to_owned),
        name: name.into(),
        sort,
        ..Default::default()
    };
    let request = |id: &str, method: &str, url: &str| ApiRequest {
        id: id.into(),
        name: format!("Request {id}"),
        sort: 10.0,
        method: method.into(),
        url: url.into(),
        ..Default::default()
    };
    let raw = |text: &str| ApiBody {
        mode: ApiBodyMode::Raw,
        raw: text.into(),
        language: ApiLanguage::Json,
        ..Default::default()
    };
    Document {
        collection: Some(ApiCollection {
            id: "c".into(),
            name: "Mine".into(),
            variables: vec![
                variable("host", "https://api.example/{{stage}}/"),
                variable("stage", "v1"),
                variable("tenant", "acme"),
            ],
            auth: auth(ApiAuthKind::Bearer, &[("token", "SECRETVALUE1")]),
            ..Default::default()
        }),
        folders: vec![
            folder("f1", None, "Shop", 1.0),
            folder("f2", Some("f1"), "Orders", 2.0),
        ],
        requests: vec![
            ApiRequest {
                folder_id: Some("f2".into()),
                query: vec![
                    param("page", "2", true),
                    param("tag", "a", true),
                    param("tag", "b", true),
                    param("api_key", "abcdefgh12345", false),
                    param("since", "{{unknown}}", true),
                ],
                headers: vec![
                    param("X-Tenant", "{{tenant}}", true),
                    param("Accept", "application/json", true),
                ],
                path_vars: vec![param("id", "42", true)],
                ..request("a", "GET", "{{host}}/orders/:id/{{tenant}}")
            },
            ApiRequest {
                body: raw(
                    r#"{"id": {{stage}}, "email": "a@b.c", "password": "hunter2hunter2", "items": [{"n": 1}, {"n": 2.5, "at": "2026-01-02"}]}"#,
                ),
                auth: auth(ApiAuthKind::None, &[]),
                ..request("b", "POST", "{{host}}/orders")
            },
            // The same operation again.
            ApiRequest {
                body: raw(r#"{"id": null, "other": true}"#),
                ..request("c", "POST", "{{host}}/orders")
            },
            ApiRequest {
                body: ApiBody {
                    mode: ApiBodyMode::FormData,
                    form: vec![
                        ApiFormField {
                            key: "f".into(),
                            file: true,
                            enabled: true,
                            content_type: Some("image/png".into()),
                            ..Default::default()
                        },
                        ApiFormField {
                            key: "n".into(),
                            value: "5".into(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
                auth: auth(
                    ApiAuthKind::ApiKey,
                    &[("key", "k"), ("value", "topsecret99"), ("in", "query")],
                ),
                ..request("d", "PUT", "https://other.example:8443/up/:x")
            },
            ApiRequest {
                ..request("e", "PURGE", "{{host}}/cache")
            },
            ApiRequest {
                kind: ApiRequestKind::Grpc,
                ..request("g", "", "{{host}}")
            },
            ApiRequest {
                path_vars: vec![param("orderId", "9", true)],
                auth: auth(ApiAuthKind::AwsV4, &[]),
                headers: vec![param("Cookie", "s=1; t=2", true)],
                ..request("h", "DELETE", "{{host}}/orders/:orderId/{{tenant}}")
            },
        ],
        examples: vec![
            ApiExample {
                id: "x".into(),
                request_id: "a".into(),
                name: "Found".into(),
                status: 200,
                status_text: "OK".into(),
                headers: vec![
                    param("Content-Type", "application/json", true),
                    param("X-Rate", "10", true),
                ],
                body: r#"{"id": 42, "ok": true}"#.into(),
                language: ApiLanguage::Json,
                sort: 1.0,
                ..Default::default()
            },
            ApiExample {
                id: "y".into(),
                request_id: "a".into(),
                name: "Not there".into(),
                status: 404,
                body: "gone".into(),
                sort: 2.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

#[test]
fn a_collection_becomes_a_specification() {
    let (v, notes) = export(&typed_by_hand());
    assert_eq!(v["info"], json!({"title": "Mine", "version": "1.0.0"}));
    assert_eq!(
        v["servers"],
        json!([{"url": "https://api.example/{stage}", "variables": {"stage": {"default": "v1"}}}])
    );
    assert_eq!(v["security"], json!([{"bearerAuth": []}]));
    assert_eq!(v["tags"], json!([{"name": "Shop / Orders"}]));
    let get = &v["paths"]["/orders/{id}/{tenant}"]["get"];
    assert_eq!(get["tags"], json!(["Shop / Orders"]));
    assert_eq!(get["summary"], "Request a");
    assert_eq!(
        get["parameters"],
        json!([
            {"name": "id", "in": "path", "required": true, "schema": {"type": "integer"}, "example": 42},
            {"name": "tenant", "in": "path", "required": true, "schema": {"type": "string"}, "example": "acme"},
            {"name": "page", "in": "query", "required": true, "schema": {"type": "integer"}, "example": 2},
            {"name": "tag", "in": "query", "required": true, "schema": {"type": "array", "items": {"type": "string"}}, "example": ["a", "b"]},
            {"name": "api_key", "in": "query", "schema": {"type": "string"}},
            {"name": "since", "in": "query", "required": true, "schema": {"type": "string"}},
            {"name": "X-Tenant", "in": "header", "required": true, "schema": {"type": "string"}, "example": "acme"},
        ])
    );
    assert_eq!(
        get["responses"],
        json!({
            "200": {
                "description": "Found",
                "headers": {"X-Rate": {"schema": {"type": "integer"}, "example": 10}},
                "content": {"application/json": {
                    "schema": {"type": "object", "properties": {"id": {"type": "integer"}, "ok": {"type": "boolean"}}, "required": ["id", "ok"]},
                    "example": {"id": 42, "ok": true}
                }}
            },
            "404": {"description": "Not there", "content": {"text/plain": {"schema": {"type": "string"}, "example": "gone"}}}
        })
    );
    let post = &v["paths"]["/orders"]["post"];
    assert_eq!(post["security"], json!([]));
    let media = &post["requestBody"]["content"]["application/json"];
    assert_eq!(
        media["schema"],
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "null"},
                "email": {"type": "string"},
                "password": {"type": "string"},
                "items": {"type": "array", "items": {
                    "type": "object",
                    "properties": {"n": {"type": "number"}, "at": {"type": "string", "format": "date"}},
                    "required": ["n"]
                }},
                "other": {"type": "boolean"}
            },
            "required": ["id"]
        })
    );
    assert_eq!(media["examples"]["request_b"]["value"]["password"], "");
    assert_eq!(
        media["examples"]["request_c"]["value"],
        json!({"id": null, "other": true})
    );
    let put = &v["paths"]["/up/{x}"]["put"];
    assert_eq!(
        put["servers"],
        json!([{"url": "https://other.example:8443"}])
    );
    assert_eq!(put["security"], json!([{"apiKeyAuth": []}]));
    assert_eq!(
        put["requestBody"]["content"]["multipart/form-data"],
        json!({
            "schema": {"type": "object", "properties": {
                "f": {"type": "string", "contentMediaType": "application/octet-stream"},
                "n": {"type": "integer"}
            }, "required": ["f"]},
            "example": {"n": 5},
            "encoding": {"f": {"contentType": "image/png"}}
        })
    );
    // The names of the path that came first.
    let delete = &v["paths"]["/orders/{id}/{tenant}"]["delete"];
    assert_eq!(delete["parameters"][0]["name"], "id");
    assert_eq!(delete["parameters"][2]["in"], "cookie");
    assert_eq!(
        v["components"]["securitySchemes"],
        json!({"bearerAuth": {"type": "http", "scheme": "bearer"}, "apiKeyAuth": {"type": "apiKey", "in": "query", "name": "k"}})
    );
    let has = |c: ApiNoteCode, d: &str| notes.iter().any(|n| n.code == c && n.detail.contains(d));
    assert!(has(ApiNoteCode::UnsupportedRequest, "PURGE"));
    assert!(has(ApiNoteCode::UnsupportedRequest, "gRPC"));
    assert!(has(ApiNoteCode::DuplicateName, "POST /orders"));
    assert!(has(ApiNoteCode::UnsupportedAuth, "awsv4"));
    assert!(has(ApiNoteCode::SecretLeftOut, "api_key"));
    assert!(has(
        ApiNoteCode::InferredSchema,
        "GET /orders/{id}/{tenant}"
    ));
    let text = v.to_string();
    for secret in ["SECRETVALUE1", "abcdefgh12345", "hunter2", "topsecret99"] {
        assert!(!text.contains(secret), "{secret}");
    }
}

/// Without edits, what comes out describes the same requests, for every version.
#[test]
fn specifications_survive() {
    for name in [
        "shop.yaml",
        "modern.yaml",
        "petstore.yaml",
        "petstore-expanded.yaml",
        "uspto.yaml",
        "link-example.yaml",
        "api-with-examples.yaml",
        "callback-example.yaml",
        "webhook-example.yaml",
        "uber.json",
        "swagger-petstore-expanded.yaml",
    ] {
        let first = open(name);
        let (value, notes) = export(&first);
        let second = from_text(&value.to_string());
        for r in &first.requests {
            let key = openapi::operation_key(r).unwrap();
            if ["QUERY ", "COPY ", "GET /items"]
                .iter()
                .any(|k| key.starts_with(k))
            {
                continue; // Only in 3.2.
            }
            let other = second
                .requests
                .iter()
                .find(|o| openapi::operation_key(o) == Some(key));
            let other = other.unwrap_or_else(|| panic!("{name} {key}"));
            let plain = |r: &ApiRequest| ApiRequest {
                id: String::new(),
                collection_id: String::new(),
                folder_id: None,
                sort: 0.0,
                ..r.clone()
            };
            assert_eq!(plain(r), plain(other), "{name} {key}");
        }
        assert!(
            !notes.iter().any(|n| n.code == ApiNoteCode::InferredSchema),
            "{name}: {notes:?}"
        );
    }
    // References are kept, not copied.
    let (v, _) = export(&open("shop.yaml"));
    let schema =
        &v["paths"]["/orders"]["post"]["requestBody"]["content"]["application/json"]["schema"];
    assert_eq!(*schema, json!({"$ref": "#/components/schemas/Order"}));
    assert_eq!(
        v["components"]["schemas"]["Order"]["properties"]["note"]["type"],
        json!(["string", "null"])
    );
    assert_eq!(
        v["components"]["schemas"]["Order"]["properties"]["total"]["exclusiveMinimum"],
        0
    );
    assert_eq!(v["info"]["version"], "2.4.0");
    let (v, _) = export(&open("swagger-petstore-expanded.yaml"));
    assert!(v["components"]["schemas"]["Pet"].is_object());
    assert!(v.get("definitions").is_none());
}

#[test]
fn edits_go_into_the_specification() {
    let mut d = open("shop.yaml");
    let id = |d: &Document, k: &str| d.spec.as_ref().unwrap().operations[k].clone();
    let list = id(&d, "GET /orders");
    let create = id(&d, "POST /orders");
    for r in &mut d.requests {
        if r.id == list {
            r.name = "All orders".into();
            r.query.iter_mut().find(|q| q.key == "limit").unwrap().value = "50".into();
            r.query.retain(|q| q.key != "status");
            r.query.push(param("mine", "true", true));
        }
        if r.id == create {
            r.body.raw = r#"{"id": 7}"#.into();
            r.auth = auth(ApiAuthKind::None, &[]);
        }
    }
    d.examples.push(ApiExample {
        id: "n".into(),
        request_id: create,
        name: "Mine".into(),
        status: 201,
        headers: vec![param("Content-Type", "application/json", true)],
        body: r#"{"id": 3}"#.into(),
        sort: 1e6,
        ..Default::default()
    });
    let (v, _) = export(&d);
    let get = &v["paths"]["/orders"]["get"];
    assert_eq!(
        (get["summary"].as_str(), get["operationId"].as_str()),
        (Some("All orders"), Some("listOrders"))
    );
    let names: Vec<_> = get["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "limit", "ids", "tags", "sort", "filter", "X-Tenant", "session", "Accept", "mine"
        ]
    );
    assert_eq!(get["parameters"][0]["example"], 50);
    assert_eq!(
        get["parameters"][0]["schema"],
        json!({"type": "integer", "default": 20})
    );
    let post = &v["paths"]["/orders"]["post"];
    assert_eq!(post["security"], json!([]));
    let media = &post["requestBody"]["content"]["application/json"];
    assert_eq!(
        *media,
        json!({"schema": {"$ref": "#/components/schemas/Order"}, "example": {"id": 7}})
    );
    let examples = &post["responses"]["201"]["content"]["application/json"]["examples"];
    assert_eq!(
        examples["mine"],
        json!({"summary": "Mine", "value": {"id": 3}})
    );
    assert_eq!(examples["small"]["value"]["id"], 1);
}

const OLD: &str = r##"
openapi: 3.0.0
info: {title: T, version: "1"}
servers: [{url: "https://a.example"}]
components: {securitySchemes: {k: {type: http, scheme: bearer}, b: {type: http, scheme: basic}}}
security: [{k: []}]
paths:
  /a:
    get:
      tags: [one]
      summary: List
      parameters:
        - {name: limit, in: query, schema: {type: integer, default: 10}}
        - {name: gone, in: query, schema: {type: string, default: g}}
        - {name: edited, in: query, schema: {type: string, default: e}}
      responses: {}
    post:
      summary: Create
      requestBody: {content: {application/json: {example: {a: 1}}}}
      responses: {}
  /b/{id}:
    get: {operationId: getB, summary: Get B, parameters: [{name: id, in: path, required: true, example: 1}], responses: {}}
  /c:
    delete: {summary: Clean, responses: {}}
    put: {summary: Kept, responses: {}}
  /same:
    get: {summary: Same, responses: {}}
"##;
const NEW: &str = r##"
openapi: 3.0.0
info: {title: T, version: "2"}
servers: [{url: "https://b.example"}]
components: {securitySchemes: {k: {type: http, scheme: bearer}, b: {type: http, scheme: basic}}}
security: [{k: []}]
paths:
  /a:
    get:
      tags: [two]
      summary: List all
      parameters:
        - {name: limit, in: query, schema: {type: integer, default: 20}}
        - {name: fresh, in: query, required: true, schema: {type: string, default: f}}
        - {name: edited, in: query, schema: {type: string, default: e2}}
      responses: {}
    post:
      summary: Create
      security: [{b: []}]
      requestBody: {content: {application/json: {example: {a: 2}}}}
      responses: {}
  /b2/{key}:
    get: {operationId: getB, summary: Get B, parameters: [{name: key, in: path, required: true, example: 1}], responses: {}}
  /new:
    post: {tags: [three], summary: Brand new, responses: {"200": {description: ok}}}
  /same:
    get: {summary: Same, responses: {}}
"##;

/// The collection as the user has it: with other ids, and with edits.
fn edited(old: &mut Document) -> Document {
    let mut now = old.clone();
    let spec = &now.spec.clone().unwrap().operations;
    let mut at = |k: &str| {
        let id = &spec[k];
        now.requests.iter_mut().position(|r| r.id == *id).unwrap()
    };
    let (list, create, get, kept) = (at("GET /a"), at("POST /a"), at("GET /b/{id}"), at("PUT /c"));
    now.requests[list]
        .query
        .iter_mut()
        .find(|q| q.key == "edited")
        .unwrap()
        .value = "mine".into();
    now.requests[list].query.push(param("extra", "x", true));
    now.requests[list].scripts.test = "pm.test('x')".into();
    now.requests[create].body.raw = "{\"a\": 99}".into();
    now.requests[get].path_vars[0].value = "77".into();
    now.requests[kept].scripts.pre_request = "// mine".into();
    // As the service does: the saved text read again, with the saved record.
    let saved = now.spec.clone();
    *old = from_text(OLD);
    old.spec = saved;
    now
}

#[test]
fn what_changed() {
    let mut old = from_text(OLD);
    let now = edited(&mut old);
    let new = from_text(NEW);
    let changes = openapi::diff(&old, &new, &now.requests);
    let seen: Vec<_> = changes
        .iter()
        .map(|c| {
            (
                c.operation.as_str(),
                c.kind,
                c.fields.join(" "),
                c.edited.join(" "),
            )
        })
        .collect();
    use ApiSpecChangeKind::*;
    let s = String::from;
    assert_eq!(
        seen,
        [
            (
                "GET /a",
                Changed,
                s("name query.edited query.fresh query.gone query.limit folder"),
                s("query.edited")
            ),
            ("POST /a", Changed, s("auth body"), s("body")),
            ("GET /b2/{key}", Changed, s("url"), s("")),
            ("POST /new", Added, s(""), s("")),
            ("DELETE /c", Removed, s(""), s("")),
            ("PUT /c", Removed, s(""), s("scripts")),
        ]
    );
    assert!(openapi::diff(&old, &old, &now.requests).is_empty());
}

fn apply(force: bool) -> (Document, openapi::SpecUpdate) {
    let mut old = from_text(OLD);
    let now = edited(&mut old);
    let new = from_text(NEW);
    let choices: Vec<_> = openapi::diff(&old, &new, &now.requests)
        .into_iter()
        .map(|c| ApiSpecChoice {
            operation: c.operation,
            force,
        })
        .collect();
    let current = Current {
        collection: now.collection.as_ref().unwrap(),
        folders: &now.folders,
        requests: &now.requests,
    };
    let update = openapi::apply(&old, &new, current, &choices);
    (now, update)
}
fn rows(rows: &[ApiParam]) -> Vec<String> {
    rows.iter()
        .map(|p| format!("{}{}={}", if p.enabled { "" } else { "~" }, p.key, p.value))
        .collect()
}

#[test]
fn applying_keeps_the_edits() {
    let (now, u) = apply(false);
    let id = |k: &str| now.spec.as_ref().unwrap().operations[k].clone();
    let get = |k: &str| u.updated.iter().find(|r| r.id == id(k)).unwrap();
    let list = get("GET /a");
    assert_eq!(list.name, "List all");
    assert_eq!(
        rows(&list.query),
        ["~limit=20", "fresh=f", "~edited=mine", "extra=x"]
    );
    assert_eq!(list.scripts.test, "pm.test('x')");
    let create = get("POST /a");
    assert_eq!(create.body.raw, "{\"a\": 99}");
    assert_eq!(create.auth.kind, ApiAuthKind::Basic);
    let moved = get("GET /b/{id}");
    assert_eq!(
        (moved.url.as_str(), rows(&moved.path_vars)),
        ("{{baseUrl}}/b2/:key", vec!["key=77".to_owned()])
    );
    assert_eq!(openapi::operation_key(moved), Some("GET /b2/{key}"));
    assert_eq!(u.updated.len(), 3);
    // `PUT /c` has a script of the user.
    assert_eq!(u.removed, [id("DELETE /c")]);
    assert_eq!(u.added.len(), 1);
    let names: Vec<_> = u.folders.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["two", "three"]);
    assert_eq!(list.folder_id.as_ref(), Some(&u.folders[0].id));
    assert_eq!(u.added[0].folder_id.as_ref(), Some(&u.folders[1].id));
    assert_eq!(u.examples.len(), 1);
    assert_eq!(u.examples[0].request_id, u.added[0].id);
    let c = u.collection.unwrap();
    assert_eq!(c.id, now.collection.as_ref().unwrap().id);
    assert_eq!(c.variables[0].value.value, "https://b.example");
    assert!(c.variables.iter().any(|v| v.key == "bPassword" && v.secret));
    let keys: Vec<_> = u.spec.operations.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "GET /a",
            "GET /b2/{key}",
            "GET /same",
            "POST /a",
            "POST /new"
        ]
    );
    assert_eq!(u.spec.operations["GET /a"], id("GET /a"));
    assert_eq!(u.spec.operations["POST /new"], u.added[0].id);
    assert_eq!((u.spec.text.as_str(), &u.spec.id), (NEW, &c.id));
}

#[test]
fn forcing_takes_the_specification() {
    let (now, u) = apply(true);
    let id = |k: &str| now.spec.as_ref().unwrap().operations[k].clone();
    let list = u.updated.iter().find(|r| r.id == id("GET /a")).unwrap();
    assert_eq!(
        rows(&list.query),
        ["~limit=20", "fresh=f", "~edited=e2", "extra=x"]
    );
    assert_eq!(list.scripts.test, "pm.test('x')");
    let create = u.updated.iter().find(|r| r.id == id("POST /a")).unwrap();
    assert_eq!(create.body.raw, "{\n  \"a\": 2\n}");
    assert_eq!(u.removed.len(), 2);
}

#[test]
fn only_what_was_chosen() {
    let mut old = from_text(OLD);
    let now = edited(&mut old);
    let new = from_text(NEW);
    let current = Current {
        collection: now.collection.as_ref().unwrap(),
        folders: &now.folders,
        requests: &now.requests,
    };
    let u = openapi::apply(&old, &new, current, &[]);
    assert!(
        u.updated.is_empty() && u.added.is_empty() && u.removed.is_empty() && u.folders.is_empty()
    );
}
