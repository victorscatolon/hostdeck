//! A call in progress: its line in the log and the approval of the user.
use super::{Inner, MAX_LOG, Pending, cut};
use crate::state::{lock, now_ms};
use portopus_core::mcp::*;
use portopus_core::{Error, ErrorCode, Result, new_id};
use portopus_mcp::{Agent, tools};
use portopus_observe::agent::mask;
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

const ANSWER_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_DETAIL: usize = 4000;
/// What the user reads before allowing. More than this nobody reads, and the size is said.
const MAX_REQUEST: usize = 20_000;

pub struct Call<'a> {
    inner: &'a Inner,
    agent: &'a Agent,
    item: Mutex<McpActivity>,
    started: Instant,
}

impl<'a> Call<'a> {
    pub fn begin(inner: &'a Inner, agent: &'a Agent, tool: &str, arguments: &Value) -> Self {
        let detail = match arguments.as_object() {
            Some(map) if map.is_empty() => String::new(),
            _ => mask(&cut(&arguments.to_string(), MAX_DETAIL)),
        };
        let item = McpActivity {
            id: new_id(),
            at: now_ms(),
            client: agent.name.clone(),
            tool: tool.to_owned(),
            action: tools::action(tool).unwrap_or_default(),
            detail,
            ..McpActivity::default()
        };
        {
            let mut log = lock(&inner.log);
            if log.len() >= MAX_LOG {
                log.pop_front();
            }
            log.push_back(item.clone());
        }
        inner.emit("mcp:activity", &item);
        Self {
            inner,
            agent,
            item: Mutex::new(item),
            started: Instant::now(),
        }
    }

    /// Tells conversations apart, for what stays open between calls.
    pub fn agent_key(&self) -> String {
        match self.agent.session.as_str() {
            "" => self.agent.name.clone(),
            session => session.to_owned(),
        }
    }

    fn update(&self, change: impl FnOnce(&mut McpActivity)) {
        let now = {
            let mut item = lock(&self.item);
            change(&mut item);
            item.clone()
        };
        let mut log = lock(&self.inner.log);
        if let Some(line) = log.iter_mut().rev().find(|l| l.id == now.id) {
            line.clone_from(&now);
        }
        drop(log);
        self.inner.emit("mcp:activity", &now);
    }

    pub fn about(&self, area: McpArea, target: &str, production: bool) {
        self.update(|i| {
            i.area = Some(area);
            i.target = target.to_owned();
            i.production = production;
        });
    }

    pub fn detail(&self, detail: &str) {
        let detail = mask(&cut(detail, MAX_DETAIL));
        self.update(|i| i.detail = detail);
    }

    /// Marks the call as not allowed, unlike an error of the server.
    pub fn deny(&self, error: Error) -> Error {
        lock(&self.item).outcome = McpOutcome::Denied;
        error
    }

    pub fn denied(&self, message: impl Into<String>) -> Error {
        self.deny(Error::new(ErrorCode::PermissionDenied, message))
    }

    pub fn finish(&self, result: &Result<String>) {
        let elapsed = self.started.elapsed().as_millis() as u64;
        self.update(|i| {
            i.elapsed_ms = elapsed;
            match result {
                Ok(_) => i.outcome = McpOutcome::Done,
                Err(e) => {
                    if i.outcome != McpOutcome::Denied {
                        i.outcome = McpOutcome::Failed;
                    }
                    i.error = Some(mask(&cut(&e.message, 500)));
                }
            }
        });
    }

    /// Waits for the user when the settings ask for it. `destructive` always does.
    pub async fn approve(
        &self,
        config: &McpConfig,
        area: McpArea,
        id: &str,
        detail: &str,
        destructive: bool,
    ) -> Result<()> {
        let item = lock(&self.item).clone();
        let key = (self.agent_key(), area, id.to_owned());
        let asks = match config.approval {
            McpApproval::Always => true,
            McpApproval::Production => item.production,
            McpApproval::Destructive => false,
        };
        if !destructive && (!asks || lock(&self.inner.remembered).contains(&key)) {
            return Ok(());
        }
        let request = McpRequest {
            id: new_id(),
            client: item.client,
            tool: item.tool,
            action: item.action,
            area,
            target: item.target,
            production: item.production,
            detail: match detail.chars().count() {
                n if n > MAX_REQUEST => format!("{} ({n})", cut(detail, MAX_REQUEST)),
                _ => detail.to_owned(),
            },
            destructive,
        };
        let (answer, answered) = oneshot::channel();
        let _waiting = Waiting::new(self.inner, Pending { request, answer });
        self.update(|i| i.outcome = McpOutcome::Waiting);
        let answer = tokio::time::timeout(ANSWER_TIMEOUT, answered).await;
        self.update(|i| i.outcome = McpOutcome::Running);
        match answer {
            Ok(Ok(McpAnswer::Allow)) => Ok(()),
            Ok(Ok(McpAnswer::AllowItem)) => {
                // Nothing is remembered about what destroys, nor about what has no item yet.
                if !destructive && !id.is_empty() {
                    lock(&self.inner.remembered).insert(key);
                }
                Ok(())
            }
            Ok(_) => Err(self.denied(
                "the user did not allow this change. Do not try it again in another way; ask the user what to do",
            )),
            Err(_) => Err(self.denied(
                "the user did not answer in the Portopus window in 5 minutes. Ask before trying again",
            )),
        }
    }
}

/// The agent gave up, or the server stopped.
impl Drop for Call<'_> {
    fn drop(&mut self) {
        let outcome = lock(&self.item).outcome;
        if matches!(outcome, McpOutcome::Running | McpOutcome::Waiting) {
            let elapsed = self.started.elapsed().as_millis() as u64;
            self.update(|i| {
                i.outcome = McpOutcome::Cancelled;
                i.elapsed_ms = elapsed;
            });
        }
    }
}

/// Takes the question off the screen however the wait ends.
struct Waiting<'a> {
    inner: &'a Inner,
    id: String,
}

impl<'a> Waiting<'a> {
    fn new(inner: &'a Inner, pending: Pending) -> Self {
        let id = pending.request.id.clone();
        lock(&inner.pending).insert(id.clone(), pending);
        inner.announce();
        Self { inner, id }
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        lock(&self.inner.pending).remove(&self.id);
        self.inner.announce();
    }
}
