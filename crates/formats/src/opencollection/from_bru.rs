//! Blocks of `.bru` to the objects of OpenCollection.
use super::bru::{File, Pair, items, value};
use serde_json::{Map, Value, json};

const METHODS: [&str; 9] = [
    "get", "post", "put", "delete", "patch", "options", "head", "connect", "trace",
];

fn row(p: &Pair) -> Value {
    let mut out = json!({"name": p.name, "value": p.value});
    if !p.enabled {
        out["disabled"] = true.into();
    }
    if !p.description.is_empty() {
        out["description"] = p.description.as_str().into();
    }
    out
}
fn rows(pairs: &[Pair]) -> Value {
    pairs.iter().map(row).collect()
}
fn put(map: &mut Map<String, Value>, key: &str, value: Value) {
    let empty = match &value {
        Value::Null => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        Value::String(s) => s.is_empty(),
        _ => false,
    };
    if !empty {
        map.insert(key.into(), value);
    }
}

/// The value and what is inside its `@contentType(...)`.
fn media(value: &str) -> (&str, Option<&str>) {
    let found = value
        .rsplit_once("@contentType(")
        .and_then(|(v, m)| Some((v.trim_end(), m.trim_end().strip_suffix(')')?)));
    match found {
        Some((v, m)) => (v, Some(m).filter(|m| !m.is_empty())),
        None => (value, None),
    }
}
fn file(value: &str) -> Option<&str> {
    value.strip_prefix("@file(")?.strip_suffix(')')
}

/// Scalars of a text, as `seq: 1` is a number.
fn typed(text: &str) -> Value {
    match text {
        "true" => true.into(),
        "false" => false.into(),
        t => t.parse::<i64>().map_or_else(|_| t.into(), Value::from),
    }
}

/// `None` if there is no request in the file.
pub fn request(f: &File, name: &str) -> Option<Value> {
    let meta = f.pairs("meta");
    let mut info = Map::new();
    let named = match value(&meta, "name") {
        "" => name,
        n => n,
    };
    info.insert("name".into(), named.into());
    put(&mut info, "seq", typed(value(&meta, "seq")));
    if let Some(tags) = meta.iter().find(|p| p.name == "tags") {
        put(&mut info, "tags", tags.list.clone().into());
    }
    let mut out = Map::new();
    if value(&meta, "type") == "app" {
        info.insert("type".into(), "app".into());
        out.insert("info".into(), info.into());
        return Some(out.into());
    }

    let method = f.tags().find(|t| METHODS.contains(t));
    let (tag, kind) = match method {
        Some(m) => (m, "http"),
        None if f.block("http").is_some() => ("http", "http"),
        None if f.block("grpc").is_some() => ("grpc", "grpc"),
        None if f.block("ws").is_some() => ("ws", "websocket"),
        None => return None,
    };
    let own = f.pairs(tag);
    let mut body_mode = value(&own, "body");
    let kind = match (kind, value(&meta, "type")) {
        ("http", "graphql") => "graphql",
        _ => kind,
    };
    if kind == "graphql" {
        body_mode = "graphql";
    }
    let mut details = Map::new();
    match kind {
        "grpc" => {
            for k in ["method", "methodType"] {
                put(&mut details, k, value(&own, k).into());
            }
            put(
                &mut details,
                "protoFilePath",
                value(&own, "protoPath").into(),
            );
            put(&mut details, "metadata", rows(&f.pairs("metadata")));
            put(
                &mut details,
                "message",
                messages(f, "body:grpc", |c, _| c.into()),
            );
        }
        "websocket" => {
            put(&mut details, "headers", rows(&f.pairs("headers")));
            let message = |c: &str, kind: &str| json!({"type": if kind.is_empty() { "text" } else { kind }, "data": c});
            put(&mut details, "message", messages(f, "body:ws", message));
        }
        _ => {
            let method = match tag {
                "http" => value(&own, "method").to_owned(),
                m => m.to_ascii_uppercase(),
            };
            details.insert("method".into(), method.into());
            put(&mut details, "headers", rows(&f.pairs("headers")));
            put(&mut details, "params", params(f));
            put(&mut details, "body", body(f, body_mode));
        }
    }
    details.insert("url".into(), value(&own, "url").into());
    put(&mut details, "auth", auth(f, value(&own, "auth")));

    info.insert("type".into(), kind.into());
    out.insert("info".into(), info.into());
    out.insert(kind.into(), details.into());
    let mut runtime = Map::new();
    behaviour(f, &mut runtime);
    let assertions = f.pairs("assert").into_iter().map(|p| {
        // `eq 200`; without a known word, it is `eq`.
        let (operator, expected) = p.value.split_once(' ').unwrap_or((&p.value, ""));
        let word = operator.chars().all(|c| c.is_ascii_alphabetic());
        let (operator, expected) = match word && !operator.is_empty() {
            true => (operator, expected),
            false => ("eq", p.value.as_str()),
        };
        let mut a = json!({"expression": p.name, "operator": operator, "value": expected});
        if !p.enabled {
            a["disabled"] = true.into();
        }
        a
    });
    put(&mut runtime, "assertions", assertions.collect());
    put(&mut out, "runtime", runtime.into());
    let settings = f.pairs("settings").into_iter().map(|p| {
        let v = match p.list.is_empty() {
            true => typed(&p.value),
            false => p.list.into(),
        };
        (p.name, v)
    });
    put(&mut out, "settings", Value::Object(settings.collect()));
    let examples = f.inner("example").iter().map(example).collect();
    put(&mut out, "examples", examples);
    put(&mut out, "docs", f.text("docs").unwrap_or_default().into());
    Some(out.into())
}

/// One message is only its content; several have names, and one is chosen.
fn messages(f: &File, tag: &str, make: impl Fn(&str, &str) -> Value) -> Value {
    let all: Vec<Vec<Pair>> = f.all(tag).map(super::bru::pairs).collect();
    match all.as_slice() {
        [] => Value::Null,
        [one] => make(value(one, "content"), value(one, "type")),
        many => many
            .iter()
            .map(|m| {
                json!({
                    "title": value(m, "name"),
                    "selected": value(m, "selected") == "true",
                    "message": make(value(m, "content"), value(m, "type")),
                })
            })
            .collect(),
    }
}

fn params(f: &File) -> Value {
    let of = |tag: &str, kind: &str| -> Vec<Value> {
        let all = f.pairs(tag);
        all.iter()
            .map(|p| {
                let mut v = row(p);
                v["type"] = kind.into();
                v
            })
            .collect()
    };
    let mut out = of("params:query", "query");
    // The name it had before.
    out.extend(of("query", "query"));
    out.extend(of("params:path", "path"));
    out.into()
}

fn body(f: &File, mode: &str) -> Value {
    let raw = |kind: &str, tag: &str| {
        let text = f.text(tag).or_else(|| match kind {
            "json" => f.text("body"),
            _ => None,
        });
        json!({"type": kind, "data": text.unwrap_or_default()})
    };
    match mode {
        "json" => raw("json", "body:json"),
        "text" => raw("text", "body:text"),
        "xml" => raw("xml", "body:xml"),
        "sparql" => raw("sparql", "body:sparql"),
        "form-urlencoded" | "formUrlEncoded" => {
            json!({"type": "form-urlencoded", "data": rows(&f.pairs("body:form-urlencoded"))})
        }
        "multipart-form" | "multipartForm" => {
            let fields = f.pairs("body:multipart-form").into_iter().map(|p| {
                let (content, media) = media(&p.value);
                let mut v = row(&p);
                match file(content) {
                    Some(paths) => {
                        v["type"] = "file".into();
                        let paths = paths.split('|').filter(|p| !p.is_empty());
                        v["value"] = paths.collect();
                    }
                    None => {
                        v["type"] = "text".into();
                        v["value"] = content.into();
                    }
                }
                if let Some(m) = media {
                    v["contentType"] = m.into();
                }
                v
            });
            json!({"type": "multipart-form", "data": fields.collect::<Value>()})
        }
        "file" => {
            let files = f.pairs("body:file").into_iter().map(|p| {
                let (content, media) = media(&p.value);
                json!({
                    "filePath": file(content).unwrap_or_default(),
                    "contentType": media.unwrap_or_default(),
                    "selected": p.enabled,
                })
            });
            json!({"type": "file", "data": files.collect::<Value>()})
        }
        "graphql" => json!({
            "query": f.text("body:graphql").unwrap_or_default(),
            "variables": f.text("body:graphql:vars").unwrap_or_default(),
        }),
        _ => Value::Null,
    }
}

fn auth(f: &File, mode: &str) -> Value {
    if matches!(mode, "" | "none") {
        return Value::Null;
    }
    if mode == "inherit" {
        return "inherit".into();
    }
    let own = f.pairs(&format!("auth:{mode}"));
    let get = |k: &str| value(&own, k);
    let mut out = Map::new();
    out.insert("type".into(), mode.into());
    let mut same = |names: &[(&str, &str)]| {
        for (from, to) in names {
            put(&mut out, to, get(from).into());
        }
    };
    match mode {
        "oauth1" => {
            same(&[
                ("consumer_key", "consumerKey"),
                ("consumer_secret", "consumerSecret"),
                ("access_token", "accessToken"),
                ("token_secret", "accessTokenSecret"),
                ("callback_url", "callbackUrl"),
                ("verifier", "verifier"),
                ("signature_method", "signatureMethod"),
                ("timestamp", "timestamp"),
                ("nonce", "nonce"),
                ("version", "version"),
                ("realm", "realm"),
                ("placement", "placement"),
            ]);
            put(&mut out, "includeBodyHash", typed(get("include_body_hash")));
            let key = get("private_key");
            let key = match file(key) {
                Some(path) => json!({"type": "file", "value": path}),
                None if key.is_empty() => Value::Null,
                None => json!({"type": "text", "value": key}),
            };
            put(&mut out, "privateKey", key);
        }
        "oauth2" => {
            let grant = get("grant_type");
            same(&[
                ("access_token_url", "accessTokenUrl"),
                ("refresh_token_url", "refreshTokenUrl"),
                ("authorization_url", "authorizationUrl"),
                ("callback_url", "callbackUrl"),
                ("scope", "scope"),
                ("state", "state"),
            ]);
            let flow = match grant {
                "password" => "resource_owner_password_credentials",
                g => g,
            };
            put(&mut out, "flow", flow.into());
            let place = match get("credentials_placement") {
                "basic_auth_header" => "basic_auth_header",
                _ => "body",
            };
            let credentials = json!({
                "clientId": get("client_id"),
                "clientSecret": get("client_secret"),
                "placement": place,
            });
            out.insert("credentials".into(), credentials);
            if grant == "password" {
                let owner = json!({"username": get("username"), "password": get("password")});
                out.insert("resourceOwner".into(), owner);
            }
            let pkce = json!({"disabled": get("pkce") != "true"});
            out.insert("pkce".into(), pkce);
            let place = match get("token_placement") {
                "url" | "query" => json!({"query": get("token_query_key")}),
                _ => json!({"header": get("token_header_prefix")}),
            };
            let mut token = json!({"placement": place});
            if !get("token_source").is_empty() {
                token["source"] = get("token_source").into();
            }
            out.insert("tokenConfig".into(), token);
            if f.tags()
                .any(|t| t.starts_with("auth:oauth2:additional_params"))
            {
                // The names, to say what is lost.
                out.insert(
                    "additionalParameters".into(),
                    json!({"accessTokenRequest": [{}]}),
                );
            }
        }
        "apikey" => {
            same(&[("key", "key"), ("value", "value")]);
            let place = match get("placement") {
                "queryparams" | "query" => "query",
                _ => "header",
            };
            put(&mut out, "placement", place.into());
        }
        _ => {
            for p in &own {
                put(&mut out, &p.name, p.value.as_str().into());
            }
        }
    }
    out.into()
}

/// Scripts and variables, which requests, folders and collections have.
fn behaviour(f: &File, out: &mut Map<String, Value>) {
    put(out, "variables", rows(&f.pairs("vars:pre-request")));
    let actions = f.pairs("vars:post-response").into_iter().map(|p| {
        let mut a = json!({
            "type": "set-variable",
            "phase": "after-response",
            "selector": {"expression": p.value, "method": "jsonq"},
            "variable": {"name": p.name, "scope": if p.local { "request" } else { "runtime" }},
        });
        if !p.enabled {
            a["disabled"] = true.into();
        }
        a
    });
    put(out, "actions", actions.collect());
    let scripts = [
        ("script:pre-request", "before-request"),
        ("script:post-response", "after-response"),
        ("tests", "tests"),
        ("script:hooks", "hooks"),
        ("script:grpc:before-call-start", "grpc:before-call-start"),
        (
            "script:grpc:before-message-send",
            "grpc:before-message-send",
        ),
        (
            "script:grpc:after-message-receive",
            "grpc:after-message-receive",
        ),
        ("script:grpc:after-call-end", "grpc:after-call-end"),
    ];
    let scripts = scripts.iter().filter_map(|(tag, kind)| {
        let code = f.text(tag).filter(|t| !t.trim().is_empty())?;
        Some(json!({"type": kind, "code": code}))
    });
    put(out, "scripts", scripts.collect());
}

/// `collection.bru` and `folder.bru`.
pub fn defaults(f: &File) -> Value {
    let meta = f.pairs("meta");
    let mut info = Map::new();
    put(&mut info, "name", value(&meta, "name").into());
    put(&mut info, "seq", typed(value(&meta, "seq")));
    let mut request = Map::new();
    put(&mut request, "headers", rows(&f.pairs("headers")));
    put(
        &mut request,
        "auth",
        auth(f, value(&f.pairs("auth"), "mode")),
    );
    behaviour(f, &mut request);
    json!({"info": info, "request": request, "docs": f.text("docs").unwrap_or_default()})
}

pub fn environment(f: &File, name: &str) -> Value {
    let mut variables: Vec<Value> = f.pairs("vars").iter().map(row).collect();
    for v in f.block("vars:secret").map(items).unwrap_or_default() {
        let (name, disabled) = match v.strip_prefix('~') {
            Some(n) => (n, true),
            None => (v.as_str(), false),
        };
        variables.push(json!({"secret": true, "name": name, "disabled": disabled}));
    }
    let mut out = json!({"name": name, "variables": variables});
    let extends = match value(&f.pairs, "extends") {
        "" => f.block("extends").map(items).unwrap_or_default(),
        one => vec![one.to_owned()],
    };
    if !extends.is_empty() {
        out["extends"] = extends.into();
    }
    if !value(&f.pairs, "color").is_empty() {
        out["color"] = value(&f.pairs, "color").into();
    }
    if f.tags().any(|t| t.starts_with("vars:externalsecrets")) {
        out["externalSecrets"] = json!({});
    }
    out
}

fn example(f: &File) -> Value {
    let mut out = json!({
        "name": value(&f.pairs, "name"),
        "description": value(&f.pairs, "description"),
    });
    if let Some(r) = f.inner("request").first() {
        let mut request = Map::new();
        put(&mut request, "url", value(&r.pairs, "url").into());
        let method = value(&r.pairs, "method").to_ascii_uppercase();
        put(&mut request, "method", method.into());
        put(&mut request, "headers", rows(&r.pairs("headers")));
        put(&mut request, "params", params(r));
        put(&mut request, "body", body(r, value(&r.pairs, "mode")));
        out["request"] = request.into();
    }
    if let Some(r) = f.inner("response").first() {
        let mut response = Map::new();
        put(&mut response, "headers", rows(&r.pairs("headers")));
        let status = r.pairs("status");
        put(&mut response, "status", typed(value(&status, "code")));
        put(&mut response, "statusText", value(&status, "text").into());
        let body = r.pairs("body");
        if !body.is_empty() {
            let kind = value(&body, "type");
            let data = value(&body, "content");
            response.insert("body".into(), json!({"type": kind, "data": data}));
        }
        out["response"] = response.into();
    }
    out
}
