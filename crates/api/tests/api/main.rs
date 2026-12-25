#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod code;
mod files;
mod links;
mod records;
mod runs;
mod scripts;
mod send;
mod server;
mod ssh;
mod streams;
mod tokens;

use async_trait::async_trait;
use hostdeck_api::{Api, ApiHosts, ApiOptions};
use hostdeck_core::api::*;
use hostdeck_core::ssh::SshChannels;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_http::{HostDialer, Quiet};
use hostdeck_store::Store;
use hostdeck_vault::KdfParams;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

pub const POLL: Duration = Duration::from_millis(40);

pub struct NoHosts;
struct Refuses;
#[async_trait]
impl HostDialer for Refuses {
    async fn channels(&self, _: &CancellationToken) -> Result<Arc<dyn SshChannels>> {
        Err(Error::new(ErrorCode::Network, "there are no hosts here"))
    }
}
impl ApiHosts for NoHosts {
    fn dialer(&self, _: &str) -> Arc<dyn HostDialer> {
        Arc::new(Refuses)
    }
}

pub struct Deck {
    pub dir: TempDir,
    pub store: Store,
    pub api: Api,
    /// Collection "Shop".
    pub id: String,
}

pub fn options() -> ApiOptions {
    ApiOptions {
        script_program: PathBuf::from(env!("CARGO_BIN_EXE_hostdeck-api-script-host")),
        hosts: Arc::new(NoHosts),
        link_poll: POLL,
    }
}

pub async fn deck() -> Deck {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
    let api = Api::start(store.clone(), options()).unwrap();
    store
        .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    let id = api
        .collection_save(ApiCollection {
            name: "Shop".into(),
            // Those of the computer that runs the tests do not matter.
            proxy: "direct".into(),
            ..ApiCollection::default()
        })
        .await
        .unwrap()
        .id;
    Deck {
        dir,
        store,
        api,
        id,
    }
}

pub fn param(key: &str, value: &str) -> ApiParam {
    ApiParam {
        key: key.into(),
        value: value.into(),
        enabled: true,
        ..ApiParam::default()
    }
}
pub fn var(key: &str, value: &str) -> ApiVariable {
    ApiVariable {
        key: key.into(),
        value: ApiValue::plain(value),
        enabled: true,
        ..ApiVariable::default()
    }
}
pub fn secret_var(key: &str, value: &str) -> ApiVariable {
    ApiVariable {
        secret: true,
        ..var(key, value)
    }
}
pub fn auth(kind: ApiAuthKind, params: &[(&str, &str)]) -> ApiAuth {
    ApiAuth {
        kind,
        params: params
            .iter()
            .map(|(k, v)| ((*k).to_owned(), ApiValue::plain(*v)))
            .collect(),
        ..ApiAuth::default()
    }
}
pub fn bearer(token: &str) -> ApiAuth {
    auth(ApiAuthKind::Bearer, &[("token", token)])
}

impl Deck {
    pub async fn unlock(&self) {
        self.store.unlock(Secret::new("master")).await.unwrap();
    }
    /// As a person would: the service has time to hear about the lock.
    pub async fn lock_and_unlock(&self) {
        self.store.lock();
        tokio::time::sleep(Duration::from_millis(100)).await;
        self.unlock().await;
    }
    pub fn new_request(&self, name: &str, url: &str) -> ApiRequest {
        ApiRequest {
            collection_id: self.id.clone(),
            name: name.into(),
            url: url.into(),
            ..ApiRequest::default()
        }
    }
    pub async fn add(&self, name: &str, url: &str) -> ApiRequest {
        self.save(self.new_request(name, url)).await
    }
    pub async fn save(&self, request: ApiRequest) -> ApiRequest {
        self.api.request_save(request, None).await.unwrap().request
    }
    pub async fn folder(&self, name: &str, parent: Option<&str>) -> ApiFolder {
        self.api
            .folder_save(ApiFolder {
                collection_id: self.id.clone(),
                parent_id: parent.map(str::to_owned),
                name: name.into(),
                ..ApiFolder::default()
            })
            .await
            .unwrap()
    }
    pub async fn collection(&self) -> ApiCollection {
        let all = self.api.collections().await.unwrap();
        all.into_iter().find(|c| c.id == self.id).unwrap()
    }
    pub async fn environment(&self, name: &str, variables: Vec<ApiVariable>) -> ApiEnvironment {
        self.api
            .environment_save(ApiEnvironment {
                name: name.into(),
                collection_id: Some(self.id.clone()),
                variables,
                ..ApiEnvironment::default()
            })
            .await
            .unwrap()
    }
    pub async fn send(&self, request: &ApiRequest) -> ApiResult {
        self.send_in(request, None).await
    }
    pub async fn send_in(&self, request: &ApiRequest, environment: Option<&str>) -> ApiResult {
        self.api
            .send(
                call(request, environment),
                &Quiet,
                &CancellationToken::new(),
            )
            .await
            .unwrap()
    }
    pub async fn secret(&self, id: &str) -> Option<String> {
        let found = self.store.secret_get(id).await.ok();
        found.map(|s| s.expose().to_owned())
    }
    /// Id of a secret that exists, of a value that came back without its text.
    pub async fn kept(&self, value: &ApiValue) -> String {
        assert_eq!(value.value, "", "a secret left the core");
        let id = value.secret_id.clone().expect("the value was not kept");
        assert!(self.secret(&id).await.is_some());
        id
    }
    /// "Folder/", "  Request" and so on, in the order of the tree.
    pub async fn outline(&self) -> Vec<String> {
        let tree = self.api.tree(&self.id).await.unwrap();
        fn add(tree: &ApiTree, parent: Option<&str>, depth: usize, out: &mut Vec<String>) {
            let folders = tree
                .folders
                .iter()
                .map(|f| (f.sort, f.parent_id.as_deref(), Some(f), None));
            let requests = tree
                .requests
                .iter()
                .map(|r| (r.sort, r.folder_id.as_deref(), None, Some(r)));
            let mut all: Vec<_> = folders.chain(requests).filter(|n| n.1 == parent).collect();
            all.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, _, folder, request) in all {
                let pad = "  ".repeat(depth);
                if let Some(f) = folder {
                    out.push(format!("{pad}{}/", f.name));
                    add(tree, Some(&f.id), depth + 1, out);
                } else if let Some(r) = request {
                    out.push(format!("{pad}{}", r.name));
                }
            }
        }
        let mut out = Vec::new();
        add(&tree, None, 0, &mut out);
        out
    }
}

pub fn call(request: &ApiRequest, environment: Option<&str>) -> ApiCall {
    ApiCall {
        request: request.clone(),
        environment_id: environment.map(str::to_owned),
        host_id: None,
    }
}

pub fn body(result: &ApiResult) -> String {
    let failure = result.failure.as_ref().and_then(|f| f.error.as_ref());
    result
        .response
        .as_ref()
        .unwrap_or_else(|| panic!("no response: {failure:?} {:?}", result.script_errors))
        .text
        .clone()
        .unwrap_or_default()
}

pub fn code<T: std::fmt::Debug>(result: Result<T>) -> ErrorCode {
    result.unwrap_err().code
}

/// Waits for something that happens on its own.
pub async fn until<F: Future<Output = bool>>(what: &str, f: impl Fn() -> F) {
    for _ in 0..400 {
        if f().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("did not happen: {what}");
}
