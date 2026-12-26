//! JSON-RPC of the Model Context Protocol, only with tools. Speaks the versions with `initialize` (up
//! to 2025-11-25) and the one without sessions (2026-07-28), where each request says its version.
use async_trait::async_trait;
use serde_json::{Map, Value, json};

const MODERN: &str = "2026-07-28";
/// Newest first.
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
const CLIENT_KEY: &str = "io.modelcontextprotocol/clientInfo";
const SERVER_KEY: &str = "io.modelcontextprotocol/serverInfo";
/// The list only changes with the version of the app.
const TTL_MS: u64 = 3_600_000;

const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
pub(crate) const PARSE_ERROR: i64 = -32700;
const HEADER_MISMATCH: i64 = -32020;
const UNSUPPORTED_VERSION: i64 = -32022;

/// Who is calling.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Agent {
    /// Name the program gives itself. Not a proof of anything.
    pub name: String,
    /// Tells two conversations of the same program apart, when it is known.
    pub session: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub text: String,
    pub is_error: bool,
}

#[async_trait]
pub trait Tools: Send + Sync {
    /// Dropping the future cancels the call.
    async fn call(&self, agent: &Agent, tool: &str, arguments: Value) -> Answer;
}

pub(crate) struct Reply {
    pub status: u16,
    pub body: Value,
}

/// Headers that repeat what is in the body. Only over HTTP.
#[derive(Default)]
pub(crate) struct Headers {
    pub version: Option<String>,
    pub method: Option<String>,
    pub name: Option<String>,
}

pub(crate) fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn failure(status: u16, id: &Value, code: i64, message: &str) -> Option<Reply> {
    Some(Reply {
        status,
        body: error(id, code, message),
    })
}

/// Name the program gives itself, when the message has it.
pub(crate) fn client_name(message: &Value) -> Option<String> {
    let params = message.get("params")?;
    let info = params
        .get("clientInfo")
        .or_else(|| params.get("_meta")?.get(CLIENT_KEY))?;
    let name: String = info
        .get("name")?
        .as_str()?
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    (!name.is_empty()).then_some(name)
}

/// `None` for what has no answer: notifications.
pub(crate) async fn answer(
    message: &Value,
    headers: Option<&Headers>,
    agent: &Agent,
    tools: &dyn Tools,
) -> Option<Reply> {
    let null = Value::Null;
    let id = message.get("id").unwrap_or(&null);
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        // An answer to something, which this server never asks.
        if message.get("result").is_some() || message.get("error").is_some() {
            return None;
        }
        return failure(400, id, INVALID_REQUEST, "not a JSON-RPC request");
    };
    // A notification has no answer.
    message.get("id")?;
    let params = message.get("params").unwrap_or(&null);
    let meta = params.get("_meta").unwrap_or(&null);
    let version = meta.get(VERSION_KEY).and_then(Value::as_str);
    let modern = version.is_some() || method == "server/discover";
    if modern {
        let Some(version) = version else {
            return failure(400, id, INVALID_PARAMS, "the protocol version is missing");
        };
        if version != MODERN {
            let mut body = error(id, UNSUPPORTED_VERSION, "Unsupported protocol version");
            body["error"]["data"] = json!({ "supported": supported(), "requested": version });
            return Some(Reply { status: 400, body });
        }
        if !meta.get(CAPABILITIES_KEY).is_some_and(Value::is_object) {
            return failure(
                400,
                id,
                INVALID_PARAMS,
                "the client capabilities are missing",
            );
        }
        if let Some(headers) = headers {
            let name = params.get("name").and_then(Value::as_str);
            let same = headers.version.as_deref() == Some(version)
                && headers.method.as_deref() == Some(method)
                && (method != "tools/call" || headers.name.as_deref() == name);
            if !same {
                return failure(
                    400,
                    id,
                    HEADER_MISMATCH,
                    "the headers do not match the body",
                );
            }
        }
    }
    let mut cached = false;
    let mut result = match method {
        "initialize" if !modern => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = LEGACY
                .into_iter()
                .find(|v| Some(*v) == asked)
                .unwrap_or(LEGACY[0]);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": server_info(),
                "instructions": crate::tools::INSTRUCTIONS,
            })
        }
        "ping" if !modern => json!({}),
        "server/discover" => {
            cached = true;
            json!({
                "supportedVersions": supported(),
                "capabilities": { "tools": {} },
                "instructions": crate::tools::INSTRUCTIONS,
                "_meta": { SERVER_KEY: server_info() },
            })
        }
        "tools/list" => {
            cached = true;
            json!({ "tools": crate::tools::definitions() })
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            if crate::tools::action(name).is_none() {
                return failure(200, id, INVALID_PARAMS, "unknown tool");
            }
            let arguments = match params.get("arguments") {
                None | Some(Value::Null) => Value::Object(Map::new()),
                Some(arguments @ Value::Object(_)) => arguments.clone(),
                Some(_) => {
                    return failure(200, id, INVALID_PARAMS, "the arguments are not an object");
                }
            };
            let answer = tools.call(agent, name, arguments).await;
            json!({
                "content": [{ "type": "text", "text": answer.text }],
                "isError": answer.is_error,
            })
        }
        _ => {
            let status = if modern { 404 } else { 200 };
            return failure(status, id, METHOD_NOT_FOUND, "method not found");
        }
    };
    if modern {
        result["resultType"] = "complete".into();
        if cached {
            result["ttlMs"] = TTL_MS.into();
            result["cacheScope"] = "public".into();
        }
    }
    Some(Reply {
        status: 200,
        body: json!({ "jsonrpc": "2.0", "id": id, "result": result }),
    })
}

fn supported() -> Vec<&'static str> {
    std::iter::once(MODERN).chain(LEGACY).collect()
}

fn server_info() -> Value {
    json!({ "name": "hostdeck", "title": "Hostdeck", "version": env!("CARGO_PKG_VERSION") })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Answers with what it was asked.
    pub struct Echo;

    #[async_trait]
    impl Tools for Echo {
        async fn call(&self, agent: &Agent, tool: &str, arguments: Value) -> Answer {
            Answer {
                text: format!("{}|{tool}|{arguments}", agent.name),
                is_error: arguments.get("fail").is_some(),
            }
        }
    }

    async fn ask(message: Value) -> Option<Value> {
        let agent = Agent {
            name: "test".into(),
            ..Agent::default()
        };
        answer(&message, None, &agent, &Echo).await.map(|r| r.body)
    }

    fn modern(method: &str, extra: Value) -> Value {
        let mut params = extra;
        params["_meta"] =
            json!({ VERSION_KEY: MODERN, CAPABILITIES_KEY: {}, CLIENT_KEY: { "name": "new" } });
        json!({ "jsonrpc": "2.0", "id": "a", "method": method, "params": params })
    }

    #[tokio::test]
    async fn the_versions_with_a_handshake() {
        for (asked, given) in [("2025-06-18", "2025-06-18"), ("1999-01-01", LEGACY[0])] {
            let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": asked, "capabilities": {}, "clientInfo": { "name": "claude-code\n", "version": "1" } } });
            assert_eq!(client_name(&hello).as_deref(), Some("claude-code"));
            let body = ask(hello).await.unwrap();
            assert_eq!(body["result"]["protocolVersion"], given);
            assert_eq!(body["id"], 1);
        }
        let done = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(ask(done).await.is_none());
        let ping = ask(json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" })).await;
        assert_eq!(ping.unwrap()["result"], json!({}));
        let list = ask(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }))
            .await
            .unwrap();
        assert!(list["result"]["tools"].as_array().unwrap().len() > 20);
        assert!(list["result"].get("resultType").is_none());
        let call = json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "list_access" } });
        let call = ask(call).await.unwrap();
        assert_eq!(call["result"]["content"][0]["text"], "test|list_access|{}");
        assert_eq!(call["result"]["isError"], false);
    }

    #[tokio::test]
    async fn the_version_without_sessions() {
        let found = ask(modern("server/discover", json!({}))).await.unwrap();
        assert_eq!(found["result"]["supportedVersions"][0], MODERN);
        for key in ["resultType", "ttlMs", "cacheScope"] {
            assert!(!found["result"][key].is_null(), "{key}");
        }
        assert_eq!(
            client_name(&modern("tools/list", json!({}))).as_deref(),
            Some("new")
        );
        let call = modern(
            "tools/call",
            json!({ "name": "list_access", "arguments": { "fail": 1 } }),
        );
        let call = ask(call).await.unwrap();
        assert_eq!(call["result"]["resultType"], "complete");
        assert_eq!(call["result"]["isError"], true);
        let mut old = modern("tools/list", json!({}));
        old["params"]["_meta"][VERSION_KEY] = "1900-01-01".into();
        let refused = ask(old).await.unwrap();
        assert_eq!(refused["error"]["code"], UNSUPPORTED_VERSION);
        assert_eq!(refused["error"]["data"]["supported"][0], MODERN);
        let bare = json!({ "jsonrpc": "2.0", "id": 1, "method": "server/discover" });
        assert_eq!(ask(bare).await.unwrap()["error"]["code"], INVALID_PARAMS);
    }

    #[tokio::test]
    async fn what_does_not_exist_is_an_error() {
        let unknown = json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/list" });
        assert_eq!(
            ask(unknown).await.unwrap()["error"]["code"],
            METHOD_NOT_FOUND
        );
        let tool =
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "x" } });
        assert_eq!(ask(tool).await.unwrap()["error"]["code"], INVALID_PARAMS);
        assert_eq!(
            ask(json!([1])).await.unwrap()["error"]["code"],
            INVALID_REQUEST
        );
        assert!(
            ask(json!({ "jsonrpc": "2.0", "id": 1, "result": {} }))
                .await
                .is_none()
        );
    }
}
