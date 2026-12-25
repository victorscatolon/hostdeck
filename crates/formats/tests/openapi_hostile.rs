//! Broken and malicious input: an error or a partial result, but quickly and without a panic.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hostdeck_core::api::ApiFormat;
use hostdeck_formats::{Document, Input, ReadOptions, WriteOptions, read, schema_check, write};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Generous for a debug build in a busy computer; what is looked for here takes hours.
const LIMIT: Duration = Duration::from_secs(20);

fn read_text(name: &str, text: &str) -> Vec<Document> {
    let start = Instant::now();
    let input = Input::Text {
        name: name.into(),
        text: text.into(),
    };
    let out = read(&input, &ReadOptions::default()).unwrap_or_default();
    assert!(start.elapsed() < LIMIT, "{name}: {:?}", start.elapsed());
    out
}
fn spec(schemas: Value, body: Value) -> String {
    json!({
        "openapi": "3.0.0", "info": {"title": "T", "version": "1"},
        "paths": {"/x": {"post": {
            "requestBody": {"content": {"application/json": {"schema": body}}},
            "responses": {"200": {"description": "ok", "content": {"application/xml": {"schema": body}}}}
        }}},
        "components": {"schemas": schemas}
    })
    .to_string()
}

#[test]
fn exponential_schemas() {
    // Each one uses the next ten times: 10^30 values.
    for key in ["properties", "allOf", "oneOf", "items"] {
        let mut schemas = Map::new();
        for i in 0..30 {
            let next = json!({"$ref": format!("#/components/schemas/S{}", i + 1)});
            let own = match key {
                "properties" => {
                    let all: Map<String, Value> =
                        (0..10).map(|n| (format!("p{n}"), next.clone())).collect();
                    json!({"type": "object", "properties": all})
                }
                "items" => json!({"type": "array", "minItems": 1_000_000_000u64, "items": next}),
                _ => json!({key: vec![next; 10]}),
            };
            schemas.insert(format!("S{i}"), own);
        }
        schemas.insert("S30".into(), json!({"type": "string"}));
        let text = spec(
            Value::Object(schemas),
            json!({"$ref": "#/components/schemas/S0"}),
        );
        let d = read_text(key, &text).remove(0);
        assert_eq!(d.requests.len(), 1, "{key}");
        assert!(d.requests[0].body.raw.len() < 5_000_000, "{key}");
        let start = Instant::now();
        let _ = schema_check::check(&text, "POST /x", 200, "application/json", "{}");
        assert!(start.elapsed() < LIMIT);
    }
}

#[test]
fn cycles_and_dead_ends() {
    let schemas = json!({
        "A": {"$ref": "#/components/schemas/B"}, "B": {"$ref": "#/components/schemas/A"},
        "C": {"allOf": [{"$ref": "#/components/schemas/C"}]},
        "D": {"type": "object", "properties": {"d": {"$ref": "#/components/schemas/D"}, "e": {"$ref": "#/nowhere"}, "a": {"$ref": "#/components/schemas/A"}}}
    });
    for (name, expected) in [("A", ""), ("C", "{}"), ("D", "{\n  \"e\": {}\n}")] {
        let text = spec(
            schemas.clone(),
            json!({"$ref": format!("#/components/schemas/{name}")}),
        );
        let d = read_text(name, &text).remove(0);
        assert_eq!(
            d.requests[0].body.raw.replace("null", ""),
            expected,
            "{name}"
        );
    }
    // A path that is itself, and tags that are their own parents.
    let text = r##"{"openapi":"3.2.0","info":{},"tags":[{"name":"a","parent":"b"},{"name":"b","parent":"a"}],
        "paths":{"/l":{"$ref":"#/paths/~1l"},"/t":{"get":{"tags":["a"]}}}}"##;
    let d = read_text("cycle", text).remove(0);
    assert_eq!((d.requests.len(), d.folders.len()), (1, 2));
}

#[test]
fn large_shared_parts() {
    // One example of 1 MB used by thousands of operations.
    let big = "x".repeat(1 << 20);
    for version in ["openapi", "swagger"] {
        let mut paths = Map::new();
        for i in 0..5000 {
            let body = match version {
                "openapi" => json!({"requestBody": {"$ref": "#/components/requestBodies/B"}}),
                _ => json!({"parameters": [{"$ref": "#/parameters/B"}]}),
            };
            paths.insert(format!("/p{i}"), json!({"post": body}));
        }
        let text = json!({
            version: if version == "openapi" { "3.0.0" } else { "2.0" },
            "paths": paths,
            "components": {"requestBodies": {"B": {"content": {"text/plain": {"example": big}}}}},
            "parameters": {"B": {"in": "body", "name": "b", "schema": {"type": "string", "default": big}}}
        });
        let d = read_text(version, &text.to_string()).remove(0);
        assert_eq!(d.requests.len(), 5000);
        let total: usize = d.requests.iter().map(|r| r.body.raw.len()).sum();
        assert!(total < 200 << 20, "{version}: {total}");
    }
}

#[test]
fn odd_documents() {
    for text in [
        "openapi: 3.0.0",
        "openapi: 3.1.0\npaths: 3",
        "swagger: 2.0\npaths: {/a: [1]}",
        "openapi: 3.0.0\npaths: {/a: {get: null, post: {parameters: {}, responses: [], requestBody: 5, tags: x, security: {}}}}",
        "openapi: 3.0.0\npaths: {'': {get: {}}, 'a b?c=d#e': {get: {}}, '/{a}{b}/{}/{c': {get: {}}, '/{{x}}': {get: {}}}",
        "openapi: 3.0.0\nservers: [1, {url: '{a}{a}', variables: {a: 3}}]\npaths: {}",
        "openapi: 3.0.0\nsecurity: [{x: []}, 4]\npaths: {}",
    ] {
        let docs = read_text("odd", text);
        assert_eq!(docs.len(), 1, "{text}");
        let options = WriteOptions {
            secrets: true,
            examples: true,
        };
        write(&docs[0], ApiFormat::Openapi31, &options).unwrap();
    }
    assert!(read_text("", "openapi: 4.0.0").is_empty());
    assert!(read_text("", "swagger: '1.2'").is_empty());
}

struct Random(u64);
impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

/// Bytes changed, cut, repeated and swapped, and values replaced where the text is JSON.
fn mutate(text: &str, r: &mut Random) -> String {
    let mut b = text.as_bytes().to_vec();
    for _ in 0..=r.below(4) {
        let (i, j) = (r.below(b.len()), r.below(b.len()));
        let (i, j) = (i.min(j), i.max(j));
        match r.below(6) {
            0 => b[i] = b"{}[]:\"'\n\\,&*!|>-# \0"[r.below(19)],
            1 => drop(b.drain(i..j.min(i + 200))),
            2 => {
                let part = b[i..j.min(i + 200)].to_vec();
                b.splice(i..i, part);
            }
            3 => b.truncate(j.max(1)),
            4 => b.swap(i, j),
            _ => {
                let words: [&[u8]; 6] = [
                    b"null",
                    b"{}",
                    b"[]",
                    b"-1e999",
                    b"\"$ref\": \"#/paths\"",
                    "\u{e9}\u{1f600}".as_bytes(),
                ];
                let w = words[r.below(6)].to_vec();
                b.splice(i..i, w);
            }
        }
        if b.is_empty() {
            break;
        }
    }
    String::from_utf8_lossy(&b).into_owned()
}

fn replace_value(v: &mut Value, r: &mut Random) {
    if r.below(5) == 0 {
        let odd = [
            json!(null),
            json!([]),
            json!({}),
            json!("{{x}}"),
            json!(-1),
            json!(true),
            json!([{}]),
            json!({"a": [1]}),
            json!(""),
        ];
        *v = odd[r.below(odd.len())].clone();
        return;
    }
    match v {
        Value::Object(o) if !o.is_empty() => {
            let at = r.below(o.len());
            if let Some(v) = o.values_mut().nth(at) {
                replace_value(v, r);
            }
        }
        Value::Array(a) if !a.is_empty() => {
            let at = r.below(a.len());
            replace_value(&mut a[at], r);
        }
        _ => *v = json!({"$ref": "#"}),
    }
}

/// Every writer of this side of the crate takes whatever a reader gives.
const FORMATS: &[ApiFormat] = &[
    ApiFormat::Openapi31,
    ApiFormat::Har,
    ApiFormat::HttpFile,
    ApiFormat::OpenCollection,
];

#[test]
fn mutations() {
    let mut seeds: Vec<PathBuf> = Vec::new();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests");
    for dir in ["openapi", "insomnia", "opencollection", "har", "httpfile"] {
        let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        seeds.extend(entries.map(|e| e.unwrap().path()).filter(|p| {
            p.is_file()
                && ![
                    "README.md",
                    "openapi-3.1-schema.json",
                    "opencollection.schema.json",
                ]
                .contains(&&*p.file_name().unwrap().to_string_lossy())
        }));
    }
    seeds.sort();
    assert!(seeds.len() > 10);
    let start = Instant::now();
    std::thread::scope(|s| {
        for (n, chunk) in seeds.chunks(seeds.len().div_ceil(6)).enumerate() {
            s.spawn(move || {
                let mut r = Random(0x9e37_79b9_7f4a_7c15 ^ (n as u64 + 1));
                for path in chunk {
                    let name = path.file_name().unwrap().to_string_lossy().into_owned();
                    let text = std::fs::read_to_string(path).unwrap();
                    let value: Option<Value> = hostdeck_formats::yaml::parse(&text)
                        .ok()
                        .filter(Value::is_object);
                    for i in 0..60 {
                        let broken = match &value {
                            Some(v) if i % 2 == 0 => {
                                let mut v = v.clone();
                                (0..=r.below(3)).for_each(|_| replace_value(&mut v, &mut r));
                                v.to_string()
                            }
                            _ => mutate(&text, &mut r),
                        };
                        for d in read_text(&name, &broken) {
                            for f in FORMATS {
                                let _ = write(
                                    &d,
                                    *f,
                                    &WriteOptions {
                                        secrets: false,
                                        examples: true,
                                    },
                                );
                            }
                        }
                    }
                }
            });
        }
    });
    eprintln!("mutations: {:?}", start.elapsed());
}
