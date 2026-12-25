//! The scripts of `parity/scripts/`, compared with what Newman did with them. `dev/newman-parity.mjs` writes
//! `parity/expected.json`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use async_trait::async_trait;
use common::{header, host, limits, variable};
use hostdeck_core::api::*;
use hostdeck_core::{Error, Result, Secret};
use hostdeck_script::*;
use serde_json::{Map, Value, json};
use std::path::Path;
use tokio_util::sync::CancellationToken;

/// Differences we accept, by script: the message of ours and the one of Newman, each being a part of the text.
const MESSAGES: &[(&str, &str, &str)] = &[
    // The engine words its errors in another way.
    (
        "syntax-error",
        "SyntaxError: unexpected token",
        "SyntaxError: Unexpected token",
    ),
    (
        "pre-request-error",
        "TypeError: cannot read property 'x' of null",
        "TypeError: Cannot read properties of null (reading 'x')",
    ),
    // Newman loses the text.
    ("throw-text", "only text", "[object Object]"),
];

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}
fn response(e: &Value) -> ScriptResponse {
    let headers: Vec<_> = e["headers"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| header(k, v.as_str().unwrap()))
        .collect();
    let body = text(&e["body"]).into_bytes();
    ScriptResponse {
        code: u16::try_from(e["status"].as_u64().unwrap()).unwrap(),
        status: text(&e["reason"]),
        headers,
        response_time: 5.0,
        response_size: body.len() as u64,
        cookies: vec![],
        body,
    }
}

/// Gives the answers the server gave to Newman, if the requests are the same.
struct Replay(Vec<Value>);
#[async_trait]
impl Bridge for Replay {
    async fn secret(&self, _: ApiScope, _: &str) -> Result<Option<Secret>> {
        Ok(None)
    }
    async fn send(&self, request: ScriptRequest) -> Result<ScriptResponse> {
        let found = self.0.iter().find(|e| {
            let seen: Value = serde_json::from_str(e["body"].as_str().unwrap()).unwrap();
            same(&request, &seen)
        });
        found
            .map(response)
            .ok_or_else(|| Error::invalid(format!("Newman did not send {request:?}")))
    }
    async fn cookies(&self, _: CookieOp) -> Result<Vec<ApiCookie>> {
        Ok(vec![common::cookie("session", "xyz")])
    }
    async fn vault(&self, _: &str) -> Result<Option<Secret>> {
        Ok(None)
    }
    async fn run_request(&self, _: &str, _: Map<String, Value>) -> Result<ScriptResponse> {
        Err(Error::invalid("not here"))
    }
}
/// `seen` is what the server received.
fn same(request: &ScriptRequest, seen: &Value) -> bool {
    let body = match &request.body {
        ScriptBody::Raw { raw, .. } => raw.clone(),
        ScriptBody::Urlencoded { urlencoded } => {
            let pairs = urlencoded
                .iter()
                .map(|p| format!("{}={}", p.name, p.value.replace(' ', "%20")));
            pairs.collect::<Vec<_>>().join("&")
        }
        _ => String::new(),
    };
    let custom = request
        .headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case("x-foo"))
        .map(|h| h.value.as_str());
    request.method == seen["method"]
        && request.url.ends_with(seen["path"].as_str().unwrap())
        && custom == seen["foo"].as_str()
        && body == seen["body"]
}

type Scope = Map<String, Value>;
fn list(scope: &Scope) -> Vec<ScriptVariable> {
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
    scope
        .iter()
        .map(|(k, v)| variable(k, Some(&text(v))))
        .collect()
}
fn apply(scopes: &mut [(ApiScope, Scope)], changes: &[VariableChange]) {
    for c in changes {
        let scope = &mut scopes.iter_mut().find(|(s, _)| *s == c.scope).unwrap().1;
        match &c.value {
            Some(v) => scope.insert(c.key.clone(), v.expose().into()),
            None => scope.remove(&c.key),
        };
    }
}
/// The app only keeps texts.
fn as_text(scope: &Value) -> Value {
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
    scope
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), Value::from(text(v))))
        .collect::<Map<_, _>>()
        .into()
}

async fn compare(name: &str, source: &str, initial: &Value, expected: &Value) -> Vec<String> {
    let (pre, test) = match source.split_once("// ---- test ----\n") {
        Some((pre, test)) => (pre.trim_start_matches("// ---- pre-request ----\n"), test),
        None => ("", source),
    };
    let object = |v: &Value| v.as_object().unwrap().clone();
    let mut scopes = vec![
        (ApiScope::Environment, object(&initial["environment"])),
        (ApiScope::Collection, object(&initial["collection"])),
        (ApiScope::Global, object(&initial["globals"])),
        (ApiScope::Local, Map::new()),
    ];
    let bridge = Replay(expected["sent"].as_array().unwrap().clone());
    let cancel = CancellationToken::new();
    let mut session = host().session();
    let mut request = ScriptRequest {
        id: "main".into(),
        name: "main".into(),
        method: "POST".into(),
        url: "http://127.0.0.1:48123/echo?x=1".into(),
        headers: vec![header("Content-Type", "application/json")],
        body: ScriptBody::Raw {
            raw: r#"{"hello":"world"}"#.into(),
            language: "json".into(),
        },
        auth: Value::Null,
    };
    let (mut tests, mut logs, mut errors, mut next) = (vec![], vec![], vec![], None);
    let main = &expected["main"];
    for (stage, source) in [
        (ApiScriptStage::PreRequest, pre),
        (ApiScriptStage::Test, test),
    ] {
        let run = ScriptRun {
            stage,
            origin: "main".into(),
            source: source.into(),
            request: request.clone(),
            response: (stage == ApiScriptStage::Test).then(|| response(main)),
            variables: scopes.iter().map(|(s, v)| (*s, list(v))).collect(),
            data: Map::new(),
            info: ScriptInfo {
                request_name: "main".into(),
                request_id: "main".into(),
                iteration_count: 1,
                environment_name: "Local".into(),
                ..ScriptInfo::default()
            },
        };
        let out = session.run(&run, &bridge, &limits(), &cancel).await;
        apply(&mut scopes, &out.changes);
        request = out.request;
        next = out.next_request.or(next);
        errors.extend(out.error.map(|e| e.message));
        logs.extend(
            out.logs
                .iter()
                .filter(|l| l.request.is_none())
                .map(|l| json!([l.level, l.text])),
        );
        for t in &out.tests {
            let mut test = json!({ "name": t.name, "status": t.status });
            if let Some(m) = &t.message {
                test["message"] = m.as_str().into();
            }
            tests.push(test);
        }
    }
    let ran = match next {
        None => json!(["main", "second", "third"]),
        Some(None) => json!(["main"]),
        Some(Some(name)) => json!(["main", name]),
    };
    let mut wrong = Vec::new();
    let mut check = |what: &str, ours: Value, theirs: Value| {
        let accepted = MESSAGES.iter().any(|(n, a, b)| {
            *n == name
                && what == "errors"
                && ours.to_string().contains(a)
                && theirs.to_string().contains(b)
        });
        if ours != theirs && !accepted {
            wrong.push(format!(
                "{name}, {what}:\n    ours   {ours}\n    Newman {theirs}"
            ));
        }
    };
    let seen: Value = serde_json::from_str(main["body"].as_str().unwrap()).unwrap();
    check(
        "request",
        same(&request, &seen["request"]).into(),
        true.into(),
    );
    check("tests", tests.into(), expected["tests"].clone());
    check("errors", errors.into(), expected["errors"].clone());
    check("order", ran, expected["ran"].clone());
    // Newer versions warn of the older API; we do not.
    let theirs = expected["logs"].as_array().unwrap().iter();
    let theirs: Vec<_> = theirs
        .filter(|l| !l[1].as_str().unwrap().contains(" is deprecated. "))
        .cloned()
        .collect();
    check("console", logs.into(), theirs.into());
    for (scope, key) in [(0, "environment"), (1, "collection"), (2, "globals")] {
        check(
            key,
            as_text(&Value::Object(scopes[scope].1.clone())),
            as_text(&expected[key]),
        );
    }
    wrong
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scripts_do_the_same_as_in_newman() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity");
    let expected: Value =
        serde_json::from_slice(&std::fs::read(dir.join("expected.json")).unwrap()).unwrap();
    let results = expected["results"].as_object().unwrap();
    assert!(results.len() >= 50);
    assert_eq!(
        results.len(),
        std::fs::read_dir(dir.join("scripts")).unwrap().count()
    );
    let mut wrong = Vec::new();
    let names: Vec<_> = results.iter().collect();
    for some in names.chunks(6) {
        let all = some.iter().map(|(name, result)| {
            let source = std::fs::read_to_string(dir.join(format!("scripts/{name}.js")))
                .unwrap()
                .replace("\r\n", "\n");
            let initial = &expected["initial"];
            async move { compare(name, &source, initial, result).await }
        });
        wrong.extend(futures::future::join_all(all).await.concat());
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
