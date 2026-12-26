//! Scripts of the API client, compatible with those of Postman.
//!
//! They run in another process: the app's own executable, started with [`ARGUMENT`]. It receives the
//! script and what it can see, and asks for everything else through [`Bridge`].
mod child;
pub mod dynamic;
mod host;
mod protocol;

pub use child::child_main;
pub use host::{Limits, ScriptHost, Session};

use async_trait::async_trait;
use portopus_core::api::{
    ApiCookie, ApiHeader, ApiLog, ApiScope, ApiScriptError, ApiScriptStage, ApiTest,
};
use portopus_core::{Result, Secret};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// First argument that makes the executable a script process. Must be checked before anything else
/// in `main`, single instance included.
pub const ARGUMENT: &str = "--script-host";

/// Request as scripts see and change it. Variables are not replaced yet.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScriptRequest {
    pub id: String,
    pub name: String,
    pub method: String,
    /// With the query.
    pub url: String,
    /// Disabled ones are left out by whoever fills it.
    pub headers: Vec<ApiHeader>,
    pub body: ScriptBody,
    /// Postman format: `{"type": "bearer", "bearer": [{"key": "token", "value": "…"}]}`.
    pub auth: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "mode")]
pub enum ScriptBody {
    #[default]
    None,
    Raw {
        raw: String,
        language: String,
    },
    Urlencoded {
        urlencoded: Vec<ApiHeader>,
    },
    Formdata {
        formdata: Vec<ApiHeader>,
    },
    Graphql {
        query: String,
        variables: String,
    },
    /// Binary file, or a form with files: visible, but changes to it are ignored.
    File,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScriptResponse {
    pub code: u16,
    pub status: String,
    pub headers: Vec<ApiHeader>,
    /// Base64 in the protocol between the processes.
    #[serde(skip)]
    pub body: Vec<u8>,
    pub response_time: f64,
    pub response_size: u64,
    pub cookies: Vec<ApiCookie>,
}

/// `value` is `None` in a secret: it is only asked for when the script reads it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScriptVariable {
    pub key: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScriptInfo {
    pub event_name: String,
    pub request_name: String,
    pub request_id: String,
    /// From 0.
    pub iteration: u32,
    pub iteration_count: u32,
    /// Collection, folders and request, for `pm.execution.location`.
    pub location: Vec<String>,
    pub environment_name: String,
}

/// One script: the caller runs the one of the collection, then of each folder, then of the request.
#[derive(Debug, Clone, Default)]
pub struct ScriptRun {
    pub stage: ApiScriptStage,
    pub origin: String,
    pub source: String,
    pub request: ScriptRequest,
    pub response: Option<ScriptResponse>,
    /// `Environment`, `Collection` (with the folders already merged), `Global` and `Local`.
    pub variables: Vec<(ApiScope, Vec<ScriptVariable>)>,
    pub data: Map<String, Value>,
    pub info: ScriptInfo,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VariableChange {
    pub scope: ApiScope,
    pub key: String,
    /// `None` removes it.
    pub value: Option<Secret>,
}

#[derive(Debug, Clone, Default)]
pub struct ScriptOutcome {
    /// With the changes of a pre-request script.
    pub request: ScriptRequest,
    pub changes: Vec<VariableChange>,
    pub tests: Vec<ApiTest>,
    /// `console` and the requests made by the script.
    pub logs: Vec<ApiLog>,
    pub error: Option<ApiScriptError>,
    /// `pm.execution.setNextRequest`: `Some(None)` ends the run.
    pub next_request: Option<Option<String>>,
    /// `pm.execution.skipRequest`.
    pub skip: bool,
    /// HTML of `pm.visualizer.set`, with the template already filled.
    pub visualizer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "op")]
pub enum CookieOp {
    List { url: String },
    Set { url: String, cookie: Box<ApiCookie> },
    Unset { url: String, name: String },
    Clear { url: String },
}

/// What a script can ask of the core.
#[async_trait]
pub trait Bridge: Send + Sync {
    /// Value of a variable that came without one.
    async fn secret(&self, scope: ApiScope, key: &str) -> Result<Option<Secret>>;
    /// `pm.sendRequest`. The variables of the request are replaced by the core.
    async fn send(&self, request: ScriptRequest) -> Result<ScriptResponse>;
    async fn cookies(&self, op: CookieOp) -> Result<Vec<ApiCookie>>;
    /// `pm.vault.get`: a saved key, by name.
    async fn vault(&self, name: &str) -> Result<Option<Secret>>;
    /// `pm.execution.runRequest`.
    async fn run_request(&self, id: &str, variables: Map<String, Value>) -> Result<ScriptResponse>;
    /// A variable changed. It comes before any request the script makes after it.
    fn changed(&self, _change: &VariableChange) {}
}

fn time_message(ms: u64) -> String {
    format!(
        "the script took longer than allowed ({} s)",
        ms as f64 / 1000.0
    )
}
