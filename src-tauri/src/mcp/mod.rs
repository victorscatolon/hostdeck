//! What the AI agents can do in the app. The protocol is in `crates/mcp`; here are the permissions, the
//! approval of the user, the log and the tools.
mod access;
mod apis;
mod boards;
mod call;
mod dashboards;
mod databases;
mod hosts;
mod notes;
mod sources;
#[cfg(test)]
mod tests;
mod vault;

use crate::boards::Boards;
use crate::events::Emit;
use crate::observe::Observe;
use crate::state::{Connector, lock};
use async_trait::async_trait;
use call::Call;
use databases::Databases;
use hostdeck_api::Api;
use hostdeck_core::mcp::*;
use hostdeck_core::{Error, ErrorCode, Result};
use hostdeck_mcp::{Agent, Answer, Endpoint, Server, Tokens, Tools, new_token};
use hostdeck_notes::Notes;
use hostdeck_observe::agent::AgentTools;
use hostdeck_store::Store;
use hostdeck_transfer::{Files, TransferManager};
use hosts::Shells;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sources::Sources;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const CONFIG: &str = "mcp";
const TOKEN: &str = "mcp-token";
const MAX_LOG: usize = 500;

/// What the tools use of the app.
pub struct Parts {
    pub store: Store,
    pub notes: Notes,
    pub api: Api,
    pub connector: Arc<Connector>,
    pub observe: Arc<Observe>,
    pub boards: Arc<Boards>,
    pub files: Files,
    pub transfers: TransferManager,
    pub dir: PathBuf,
    pub emit: Emit,
}

struct Pending {
    request: McpRequest,
    answer: oneshot::Sender<McpAnswer>,
}

struct Inner {
    parts: Parts,
    server: tokio::sync::Mutex<Option<Server>>,
    /// Port in use.
    port: Mutex<Option<u16>>,
    /// Keeps two changes to the configuration from losing one another.
    config_turn: tokio::sync::Mutex<()>,
    log: Mutex<VecDeque<McpActivity>>,
    pending: Mutex<HashMap<String, Pending>>,
    /// Agent and item the user allowed until the server stops.
    remembered: Mutex<HashSet<(String, McpArea, String)>>,
    /// Cancelled when the vault locks, and then replaced.
    unlocked: Mutex<CancellationToken>,
    shells: Shells,
    databases: Databases,
    observe_tools: AgentTools<Sources>,
}

/// Cloning is cheap.
#[derive(Clone)]
pub struct Mcp(Arc<Inner>);

impl Mcp {
    pub fn new(parts: Parts) -> Self {
        let sources = Sources {
            store: parts.store.clone(),
            observe: parts.observe.clone(),
        };
        Self(Arc::new(Inner {
            parts,
            server: tokio::sync::Mutex::default(),
            port: Mutex::default(),
            config_turn: tokio::sync::Mutex::default(),
            log: Mutex::default(),
            pending: Mutex::default(),
            remembered: Mutex::default(),
            unlocked: Mutex::default(),
            shells: Shells::default(),
            databases: Databases::default(),
            observe_tools: AgentTools::new(sources),
        }))
    }

    pub async fn config(&self) -> Result<McpConfig> {
        self.0.config().await
    }

    pub async fn set_config(&self, config: McpConfig) -> Result<()> {
        let _turn = self.0.config_turn.lock().await;
        self.0.parts.store.state_set(CONFIG, &config).await
    }

    pub async fn status(&self) -> Result<McpStatus> {
        let port = *lock(&self.0.port);
        let mut args = vec![hostdeck_mcp::ARGUMENT.to_owned()];
        // Otherwise the process would look for the app in the usual folder.
        if std::env::var_os(crate::DATA_DIR).is_some() {
            args.push(self.0.parts.dir.to_string_lossy().into_owned());
        }
        Ok(McpStatus {
            running: port.is_some(),
            port: match port {
                Some(port) => port,
                None => self.config().await?.port,
            },
            program: program()?,
            args,
            pending: self.0.pending(),
        })
    }

    /// Token of the HTTP address, created the first time.
    pub async fn token(&self) -> Result<String> {
        if let Some(token) = self.0.parts.store.state_get(TOKEN).await? {
            return Ok(token);
        }
        let token = new_token()?;
        self.0.parts.store.state_set(TOKEN, &token).await?;
        Ok(token)
    }

    /// Whoever had the old one stops getting in.
    pub async fn reset_token(&self) -> Result<String> {
        self.0.parts.store.state_remove(TOKEN).await?;
        let token = self.token().await?;
        if lock(&self.0.port).is_some() {
            self.stop().await;
            self.start().await?;
        }
        Ok(token)
    }

    pub async fn start(&self) -> Result<()> {
        let mut server = self.0.server.lock().await;
        if server.is_some() {
            return Ok(());
        }
        let config = self.config().await?;
        let tokens = Tokens {
            user: self.token().await?,
            bridge: new_token()?,
        };
        let endpoint_token = tokens.bridge.clone();
        let started = Server::start(config.port, tokens, Arc::new(self.clone())).await?;
        let endpoint = Endpoint {
            port: started.port(),
            token: endpoint_token,
        };
        endpoint.write(&self.0.parts.dir)?;
        *lock(&self.0.port) = Some(started.port());
        *server = Some(started);
        drop(server);
        self.0.announce();
        Ok(())
    }

    pub async fn stop(&self) {
        let Some(server) = self.0.server.lock().await.take() else {
            return;
        };
        Endpoint::remove(&self.0.parts.dir);
        *lock(&self.0.port) = None;
        drop(server);
        lock(&self.0.remembered).clear();
        self.0.close_all().await;
        self.0.announce();
    }

    /// The vault opened.
    pub async fn unlocked(&self) -> Result<()> {
        if self.config().await?.auto_start {
            self.start().await?;
        }
        Ok(())
    }

    /// The server stays on, answering that the vault is locked.
    pub async fn locked(&self) {
        let before = std::mem::take(&mut *lock(&self.0.unlocked));
        before.cancel();
        self.0.close_all().await;
    }

    pub async fn keeps_unlocked(&self) -> bool {
        lock(&self.0.port).is_some() && self.config().await.is_ok_and(|c| c.keep_unlocked)
    }

    pub async fn close_idle(&self) {
        self.0.shells.close_idle();
        self.0.databases.close_idle().await;
    }

    /// Newest first.
    pub fn activity(&self) -> Vec<McpActivity> {
        lock(&self.0.log).iter().rev().cloned().collect()
    }

    pub fn clear_activity(&self) {
        use McpOutcome as O;
        lock(&self.0.log).retain(|a| matches!(a.outcome, O::Running | O::Waiting));
    }

    pub fn answer(&self, id: &str, answer: McpAnswer) {
        if let Some(pending) = lock(&self.0.pending).remove(id) {
            let _ = pending.answer.send(answer);
        }
    }
}

impl Inner {
    async fn config(&self) -> Result<McpConfig> {
        let saved = self.parts.store.state_get(CONFIG).await?;
        Ok(saved.unwrap_or_default())
    }

    fn pending(&self) -> Vec<McpRequest> {
        let mut all: Vec<_> = lock(&self.pending)
            .values()
            .map(|p| p.request.clone())
            .collect();
        // The ids are in order of time.
        all.sort_by(|a, b| a.id.cmp(&b.id));
        all
    }

    fn emit(&self, event: &str, payload: impl serde::Serialize) {
        let sent = serde_json::to_value(payload)
            .map_err(Error::from)
            .and_then(|payload| (self.parts.emit)(event, payload));
        if let Err(e) = sent {
            tracing::warn!("event {event} was not delivered: {e}");
        }
    }

    /// Started, stopped, or the list of what waits for the user changed. The UI asks for the rest.
    fn announce(&self) {
        self.emit("mcp:changed", ());
    }

    async fn close_all(&self) {
        self.shells.close_all();
        self.databases.close_all().await;
    }

    async fn run(&self, call: &Call<'_>, tool: &str, a: Value) -> Result<String> {
        let config = self.config().await?;
        match tool {
            "list_access" => self.list_access(&config).await,
            "run_command" => self.run_command(call, &config, parse(a)?).await,
            "list_files" => self.list_files(call, &config, parse(a)?).await,
            "search_files" => self.search_files(call, &config, parse(a)?).await,
            "read_file" => self.read_file(call, &config, parse(a)?).await,
            "write_file" => self.write_file(call, &config, parse(a)?).await,
            "edit_file" => self.edit_file(call, &config, parse(a)?).await,
            "create_folder" => self.create_folder(call, &config, parse(a)?).await,
            "rename_file" => self.rename_file(call, &config, parse(a)?).await,
            "delete_file" => self.delete_file(call, &config, parse(a)?).await,
            "upload_file" => self.upload_file(call, &config, parse(a)?).await,
            "download_file" => self.download_file(call, &config, parse(a)?).await,
            "browse_database" => self.browse_database(call, &config, parse(a)?).await,
            "describe_table" => self.describe_table(call, &config, parse(a)?).await,
            "query_database" => {
                self.run_sql(call, &config, parse(a)?, McpAccess::Read)
                    .await
            }
            "execute_sql" => {
                self.run_sql(call, &config, parse(a)?, McpAccess::Write)
                    .await
            }
            "read_credential" => self.read_credential(call, &config, parse(a)?).await,
            "list_notes" => self.list_notes(call, &config, parse(a)?).await,
            "search_notes" => self.search_notes(call, &config, parse(a)?).await,
            "read_note" => self.read_note(call, &config, parse(a)?).await,
            "write_note" => self.write_note(call, &config, parse(a)?).await,
            "list_api_requests" => self.list_api_requests(call, &config, parse(a)?).await,
            "read_api_request" => self.read_api_request(call, &config, parse(a)?).await,
            "send_api_request" => self.send_api_request(call, &config, parse(a)?).await,
            "read_dashboard" => self.read_dashboard(call, &config, parse(a)?).await,
            "save_dashboard" => self.save_dashboard(call, &config, parse(a)?).await,
            "delete_widget" => self.delete_widget(call, &config, parse(a)?).await,
            "delete_dashboard" => self.delete_dashboard(call, &config, parse(a)?).await,
            "read_board" | "read_card" => self.read_board_tool(call, &config, tool, a).await,
            "create_card" | "move_card" | "edit_card" | "comment_card" => {
                self.change_board_tool(call, &config, tool, a).await
            }
            _ => self.query_sources(call, tool, a).await,
        }
    }
}

#[async_trait]
impl Tools for Mcp {
    async fn call(&self, agent: &Agent, tool: &str, arguments: Value) -> Answer {
        let call = Call::begin(&self.0, agent, tool, &arguments);
        let unlocked = lock(&self.0.unlocked).clone();
        let result = tokio::select! {
            biased;
            () = unlocked.cancelled() => Err(Error::new(ErrorCode::VaultLocked, "the vault was locked")),
            result = self.0.run(&call, tool, arguments) => result,
        };
        let result = result.map_err(|e| match e.code {
            ErrorCode::VaultLocked => Error::new(
                e.code,
                "Hostdeck is locked. Ask the user to unlock it and try again",
            ),
            _ => e,
        });
        call.finish(&result);
        match result {
            Ok(text) => Answer {
                text,
                is_error: false,
            },
            Err(e) => Answer {
                text: match &e.detail {
                    Some(detail) => format!("{} ({detail})", e.message),
                    None => e.message,
                },
                is_error: true,
            },
        }
    }
}

fn parse<T: DeserializeOwned>(arguments: Value) -> Result<T> {
    serde_json::from_value(arguments).map_err(|e| Error::invalid(format!("invalid arguments: {e}")))
}

fn text(value: &impl serde::Serialize) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

/// Up to `limit` characters, with a note when something was left out.
fn cut(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((at, _)) => format!("{}… [cut]", &text[..at]),
        None => text.to_owned(),
    }
}

/// What the agents start. An AppImage runs from a folder that changes each time.
fn program() -> Result<String> {
    let path = match std::env::var_os("APPIMAGE") {
        Some(path) => path.into(),
        None => std::env::current_exe()?,
    };
    Ok(path.to_string_lossy().into_owned())
}
