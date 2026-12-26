//! Collections of the API client.
use super::access::find;
use super::call::Call;
use super::{Inner, cut, text};
use hostdeck_api::Events;
use hostdeck_core::api::*;
use hostdeck_core::mcp::*;
use hostdeck_core::model::Environment;
use hostdeck_core::{Error, Result};
use hostdeck_observe::agent::mask;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio_util::sync::CancellationToken;

const MAX_LISTED: usize = 500;
const MAX_BODY: usize = 100_000;

#[derive(Deserialize)]
pub struct List {
    collection: String,
    #[serde(default)]
    text: String,
}
#[derive(Deserialize)]
pub struct Read {
    collection: String,
    request: String,
}
#[derive(Deserialize)]
pub struct Send {
    collection: String,
    request: String,
    environment: Option<String>,
}

fn method(m: &str) -> &str {
    if m.is_empty() { "GET" } else { m }
}

/// Folders from the root, by id of the innermost one.
fn places(folders: &[ApiFolder]) -> HashMap<&str, String> {
    let by_id: HashMap<&str, &ApiFolder> = folders.iter().map(|f| (f.id.as_str(), f)).collect();
    let place = |folder: &ApiFolder| {
        let mut names = vec![folder.name.as_str()];
        let mut parent = folder.parent_id.as_deref();
        // As many steps as there are folders, in case they form a loop.
        for _ in folders {
            let Some(up) = parent.and_then(|id| by_id.get(id)) else {
                break;
            };
            names.push(&up.name);
            parent = up.parent_id.as_deref();
        }
        names.reverse();
        names.join(" / ")
    };
    folders.iter().map(|f| (f.id.as_str(), place(f))).collect()
}

/// Names of the parameters whose usual content is a secret, such as `Authorization`.
fn params(list: &[ApiParam]) -> Vec<Value> {
    list.iter()
        .map(|p| {
            // The name goes along because it is what tells a secret apart.
            let line = mask(&format!("{}={}", p.key, p.value));
            let value = line.strip_prefix(&format!("{}=", p.key)).unwrap_or("***");
            // A variable is only its name.
            let value = if p.value.contains("{{") { &p.value } else { value };
            json!({ "name": p.key, "value": value, "enabled": p.enabled, "description": p.description })
        })
        .collect()
}

impl Inner {
    pub async fn list_api_requests(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: List,
    ) -> Result<String> {
        let collection = self
            .collection(call, config, &a.collection, McpAccess::Read)
            .await?;
        call.detail(&a.text);
        let tree = self.parts.api.tree(&collection.id).await?;
        let places = places(&tree.folders);
        let wanted = a.text.to_lowercase();
        let found: Vec<_> = tree
            .requests
            .iter()
            .filter(|r| {
                r.name.to_lowercase().contains(&wanted) || r.url.to_lowercase().contains(&wanted)
            })
            .collect();
        let requests: Vec<_> = found
            .iter()
            .take(MAX_LISTED)
            .map(|r| {
                json!({
                    "id": r.id, "name": r.name, "kind": r.kind, "method": method(&r.method), "url": mask(&r.url),
                    "folder": r.folder_id.as_deref().and_then(|f| places.get(f)),
                })
            })
            .collect();
        let environments: Vec<_> = self
            .parts
            .api
            .environments(Some(&collection.id))
            .await?
            .iter()
            .filter(|e| !e.global)
            .map(|e| json!({ "id": e.id, "name": e.name, "environment": e.environment }))
            .collect();
        text(&json!({
            "description": collection.description, "total": found.len(), "requests": requests,
            "environments": environments,
        }))
    }

    async fn api_request(&self, collection_id: &str, wanted: &str) -> Result<ApiRequest> {
        let tree = self.parts.api.tree(collection_id).await?;
        let found = find(&tree.requests, wanted, |r| &r.id, |r| &r.name)?;
        let id = &found
            .ok_or_else(|| Error::not_found(format!("request {wanted}")))?
            .id;
        Ok(self.parts.api.request(collection_id, id).await?.request)
    }

    pub async fn read_api_request(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Read,
    ) -> Result<String> {
        let collection = self
            .collection(call, config, &a.collection, McpAccess::Read)
            .await?;
        let r = self.api_request(&collection.id, &a.request).await?;
        call.detail(&format!("{} · {} {}", r.name, method(&r.method), r.url));
        let body = match r.body.mode {
            ApiBodyMode::None => Value::Null,
            ApiBodyMode::Raw => mask(&r.body.raw).into(),
            ApiBodyMode::UrlEncoded => params(&r.body.url_encoded).into(),
            ApiBodyMode::FormData => r
                .body
                .form
                .iter()
                .map(|f| json!({ "name": f.key, "file": f.file, "enabled": f.enabled, "description": f.description }))
                .collect(),
            ApiBodyMode::File => "a local file".into(),
            ApiBodyMode::Graphql => {
                json!({ "query": r.body.graphql_query, "variables": mask(&r.body.graphql_variables) })
            }
        };
        text(&json!({
            "id": r.id, "name": r.name, "description": r.description, "kind": r.kind,
            "method": method(&r.method), "url": mask(&r.url), "query": params(&r.query),
            "pathVariables": params(&r.path_vars), "headers": params(&r.headers),
            "bodyMode": r.body.mode, "body": body, "authentication": r.auth.kind,
            "preRequestScript": mask(&r.scripts.pre_request), "testScript": mask(&r.scripts.test),
            "grpc": (r.kind == ApiRequestKind::Grpc).then(|| json!({ "service": r.grpc.service, "method": r.grpc.method })),
        }))
    }

    pub async fn send_api_request(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Send,
    ) -> Result<String> {
        let api = &self.parts.api;
        let collection = self
            .collection(call, config, &a.collection, McpAccess::Write)
            .await?;
        let request = self.api_request(&collection.id, &a.request).await?;
        if request.kind != ApiRequestKind::Http {
            return Err(Error::new(
                hostdeck_core::ErrorCode::Unsupported,
                "only HTTP requests can be sent by agents",
            ));
        }
        let mut environments = api.environments(Some(&collection.id)).await?;
        environments.retain(|e| !e.global);
        let selected = api.local(&collection.id).await?.environment_id;
        let environment = match a.environment.as_deref().filter(|e| !e.is_empty()) {
            Some(wanted) => Some(
                find(&environments, wanted, |e| &e.id, |e| &e.name)?
                    .ok_or_else(|| Error::not_found(format!("environment {wanted}")))?,
            ),
            None => environments
                .iter()
                .find(|e| Some(&e.id) == selected.as_ref()),
        };
        let production = collection.environment == Environment::Production
            || environment.is_some_and(|e| e.environment == Environment::Production);
        call.about(McpArea::Apis, &collection.name, production);
        let mut detail = format!(
            "{} · {} {}",
            request.name,
            method(&request.method),
            request.url
        );
        if let Some(e) = environment {
            detail = format!("{detail}\n{}", e.name);
        }
        call.detail(&detail);
        call.approve(config, McpArea::Apis, &collection.id, &detail, false)
            .await?;
        let sending = ApiCall {
            request,
            environment_id: environment.map(|e| e.id.clone()),
            host_id: None,
        };
        // Dropping the call drops the request with it.
        let cancel = CancellationToken::new();
        let events = Events::new(|_| {});
        let result = api.send(sending, &events, &cancel).await?;
        let mut out = json!({
            "sent": { "method": result.sent.method, "url": result.sent.url },
            "failure": result.failure, "tests": result.tests, "scriptErrors": result.script_errors,
        });
        if result.scripts_blocked {
            out["warning"] =
                "the scripts of this collection did not run: the user has not allowed them".into();
        }
        if !result.unresolved.is_empty() {
            out["variablesWithoutValue"] = json!(result.unresolved);
        }
        if let Some(response) = result.response {
            let headers: Vec<_> = response
                .headers
                .iter()
                .map(|h| match h.name.eq_ignore_ascii_case("set-cookie") {
                    true => format!("{}: ***", h.name),
                    false => format!("{}: {}", h.name, h.value),
                })
                .collect();
            let body = match &response.text {
                Some(text) => cut(text, MAX_BODY),
                None => format!("[{} bytes that are not text]", response.size),
            };
            out["response"] = json!({
                "status": response.status, "statusText": response.status_text, "headers": headers,
                "contentType": response.content_type, "size": response.size, "body": body,
                "bodyCut": response.text_truncated || response.truncated,
            });
            api.response_close(&response.id);
        }
        text(&out)
    }
}
