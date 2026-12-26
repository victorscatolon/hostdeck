use crate::events::Emit;
use crate::state::lock;
use async_trait::async_trait;
use hostdeck_core::ssh::{AuthPrompt, ConnectionInfo, HostKeyDecision, HostKeyInfo, SshDelegate};
use hostdeck_core::{Error, Result, Secret, new_id};
use hostdeck_store::Store;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::sync::oneshot;

/// Takes to the UI the decisions only the user can make and waits for the answer.
pub struct Delegate {
    emit: Emit,
    store: Store,
    keys: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    prompts: Mutex<HashMap<String, oneshot::Sender<Option<Vec<Secret>>>>>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<T> {
    request_id: String,
    #[serde(flatten)]
    body: T,
}
#[derive(Clone, Serialize)]
struct KeyBody {
    info: HostKeyInfo,
}
#[derive(Clone, Serialize)]
struct PromptBody {
    prompt: AuthPrompt,
}

impl Delegate {
    pub fn new(emit: Emit, store: Store) -> Self {
        Self {
            emit,
            store,
            keys: Mutex::default(),
            prompts: Mutex::default(),
        }
    }

    fn send<T: Serialize + Clone>(&self, event: &str, request_id: String, body: T) -> Result<()> {
        let request = serde_json::to_value(Request { request_id, body })?;
        (self.emit)(event, request)
    }

    pub fn connection_changed(&self, info: ConnectionInfo) {
        let sent = serde_json::to_value(info)
            .map_err(Error::from)
            .and_then(|info| (self.emit)("ssh:connection", info));
        if let Err(e) = sent {
            tracing::warn!("could not send a connection event: {e}");
        }
    }

    pub fn answer_key(&self, id: &str, accept: bool) {
        if let Some(tx) = lock(&self.keys).remove(id) {
            let _ = tx.send(accept);
        }
    }

    pub fn answer_prompt(&self, id: &str, answers: Option<Vec<Secret>>) {
        if let Some(tx) = lock(&self.prompts).remove(id) {
            let _ = tx.send(answers);
        }
    }

    pub async fn ask(&self, prompt: AuthPrompt) -> Result<Vec<Secret>> {
        let (tx, rx) = oneshot::channel();
        let id = new_id();
        lock(&self.prompts).insert(id.clone(), tx);
        self.send("ssh:auth-prompt", id, PromptBody { prompt })?;
        rx.await.ok().flatten().ok_or_else(Error::cancelled)
    }
}

#[async_trait]
impl SshDelegate for Delegate {
    async fn known_keys(&self, address: &str, port: u16) -> Result<Vec<String>> {
        self.store.known_host_keys(address, port).await
    }

    async fn confirm_new_key(&self, info: HostKeyInfo) -> Result<HostKeyDecision> {
        let (tx, rx) = oneshot::channel();
        let id = new_id();
        lock(&self.keys).insert(id.clone(), tx);
        self.send("ssh:host-key", id, KeyBody { info })?;
        Ok(match rx.await {
            Ok(true) => HostKeyDecision::Accept,
            _ => HostKeyDecision::Reject,
        })
    }

    async fn remember_key(&self, info: HostKeyInfo) -> Result<()> {
        self.store.remember_host_key(&info).await
    }

    async fn answer_prompts(&self, prompt: AuthPrompt) -> Result<Vec<Secret>> {
        self.ask(prompt).await
    }
}
