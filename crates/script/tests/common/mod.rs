//! A bridge that answers from memory, and shortcuts to run a script in a real process.
#![allow(dead_code)]
use async_trait::async_trait;
use portopus_core::api::*;
use portopus_core::{Error, Result, Secret};
use portopus_script::*;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct FakeBridge {
    pub secrets: HashMap<(ApiScope, String), String>,
    pub vault: HashMap<String, String>,
    pub jar: Mutex<Vec<ApiCookie>>,
    pub sent: Mutex<Vec<ScriptRequest>>,
    pub asked: Mutex<Vec<String>>,
    pub delay: Duration,
    /// Cancelled a moment after the script asks for the vault.
    pub cancel: Option<CancellationToken>,
}

#[async_trait]
impl Bridge for FakeBridge {
    async fn secret(&self, scope: ApiScope, key: &str) -> Result<Option<Secret>> {
        self.asked.lock().unwrap().push(key.to_owned());
        tokio::time::sleep(self.delay).await;
        Ok(self.secrets.get(&(scope, key.to_owned())).map(Secret::new))
    }
    /// Answers with what it received; addresses with `fail` are refused.
    async fn send(&self, request: ScriptRequest) -> Result<ScriptResponse> {
        self.sent.lock().unwrap().push(request.clone());
        tokio::time::sleep(self.delay).await;
        if request.url.contains("fail") {
            return Err(Error::new(
                portopus_core::ErrorCode::Network,
                "connection refused",
            ));
        }
        Ok(json_response(200, &serde_json::to_value(&request).unwrap()))
    }
    async fn cookies(&self, op: CookieOp) -> Result<Vec<ApiCookie>> {
        let mut jar = self.jar.lock().unwrap();
        match op {
            CookieOp::List { url } => {
                assert!(url.starts_with("http"), "{url}");
                return Ok(jar.clone());
            }
            CookieOp::Set { cookie, .. } => {
                jar.retain(|c| c.name != cookie.name);
                jar.push(*cookie);
            }
            CookieOp::Unset { name, .. } => jar.retain(|c| c.name != name),
            CookieOp::Clear { .. } => jar.clear(),
        }
        Ok(Vec::new())
    }
    async fn vault(&self, name: &str) -> Result<Option<Secret>> {
        if let Some(cancel) = self.cancel.clone() {
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(300)).await;
                cancel.cancel();
            });
        }
        Ok(self.vault.get(name).map(Secret::new))
    }
    async fn run_request(&self, id: &str, variables: Map<String, Value>) -> Result<ScriptResponse> {
        if id == "missing" {
            return Err(Error::not_found("request"));
        }
        Ok(json_response(
            201,
            &serde_json::json!({ "id": id, "variables": variables }),
        ))
    }
}

pub fn header(name: &str, value: &str) -> ApiHeader {
    ApiHeader {
        name: name.into(),
        value: value.into(),
    }
}
pub fn cookie(name: &str, value: &str) -> ApiCookie {
    ApiCookie {
        name: name.into(),
        value: value.into(),
        domain: "api.test".into(),
        path: "/".into(),
        ..ApiCookie::default()
    }
}
pub fn json_response(code: u16, body: &Value) -> ScriptResponse {
    let body = body.to_string().into_bytes();
    ScriptResponse {
        code,
        status: if code == 200 { "OK" } else { "" }.into(),
        headers: vec![
            header("Content-Type", "application/json; charset=utf-8"),
            header("X-Id", "abc"),
        ],
        response_time: 12.5,
        response_size: body.len() as u64,
        cookies: vec![cookie("session", "s1")],
        body,
    }
}
pub fn variable(key: &str, value: Option<&str>) -> ScriptVariable {
    ScriptVariable {
        key: key.into(),
        value: value.map(str::to_owned),
    }
}

pub fn pre(source: &str) -> ScriptRun {
    ScriptRun {
        stage: ApiScriptStage::PreRequest,
        origin: "Get user".into(),
        source: source.into(),
        request: ScriptRequest {
            id: "r1".into(),
            name: "Get user".into(),
            method: "GET".into(),
            url: "https://api.test/users/1?full=true".into(),
            headers: vec![header("Accept", "application/json")],
            ..ScriptRequest::default()
        },
        variables: vec![
            (
                ApiScope::Environment,
                vec![variable("host", Some("api.test")), variable("token", None)],
            ),
            (
                ApiScope::Collection,
                vec![
                    variable("host", Some("collection")),
                    variable("version", Some("2")),
                ],
            ),
            (ApiScope::Global, vec![variable("who", Some("global"))]),
            (ApiScope::Local, vec![]),
        ],
        info: ScriptInfo {
            request_name: "Get user".into(),
            request_id: "r1".into(),
            iteration: 1,
            iteration_count: 3,
            location: vec!["Shop".into(), "Users".into(), "Get user".into()],
            environment_name: "Staging".into(),
            ..ScriptInfo::default()
        },
        ..ScriptRun::default()
    }
}
pub fn post(source: &str) -> ScriptRun {
    let body = serde_json::json!({ "id": 1, "name": "Ana", "tags": ["a", "b"], "address": { "city": "Porto" } });
    ScriptRun {
        stage: ApiScriptStage::Test,
        response: Some(json_response(200, &body)),
        ..pre(source)
    }
}

pub fn host() -> ScriptHost {
    ScriptHost::new(env!("CARGO_BIN_EXE_portopus-script-host").into())
}
pub fn limits() -> Limits {
    Limits {
        time: Duration::from_secs(20),
        ..Limits::default()
    }
}
pub async fn run_with(run: &ScriptRun, bridge: &FakeBridge) -> ScriptOutcome {
    host()
        .session()
        .run(run, bridge, &limits(), &CancellationToken::new())
        .await
}
pub async fn run(run: ScriptRun) -> ScriptOutcome {
    run_with(&run, &FakeBridge::default()).await
}

/// `name: status message`, one per line.
pub fn tests(outcome: &ScriptOutcome) -> Vec<String> {
    let line = |t: &ApiTest| match (&t.status, &t.message) {
        (ApiTestStatus::Passed, _) => format!("{}: ok", t.name),
        (ApiTestStatus::Skipped, _) => format!("{}: skipped", t.name),
        (ApiTestStatus::Failed, m) => format!("{}: {}", t.name, m.as_deref().unwrap_or("?")),
    };
    outcome.tests.iter().map(line).collect()
}
/// Fails unless the script ended without errors and with at least one test, all of them passed.
pub fn passed(outcome: &ScriptOutcome) {
    assert!(
        outcome.error.is_none(),
        "{:?}\n{:?}",
        outcome.error,
        outcome.logs
    );
    assert!(!outcome.tests.is_empty());
    let failed: Vec<_> = tests(outcome)
        .into_iter()
        .filter(|t| !t.ends_with(": ok"))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}
pub fn logs(outcome: &ScriptOutcome) -> Vec<String> {
    outcome
        .logs
        .iter()
        .filter(|l| l.request.is_none())
        .map(|l| l.text.clone())
        .collect()
}
