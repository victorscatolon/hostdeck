//! Observability: the sources, the hosts and the SQL databases the user allowed, only for reading.
use super::access::find;
use super::call::Call;
use super::{CONFIG, Inner, text};
use crate::observe::Observe;
use crate::resolve::is_production;
use crate::state::now_ms;
use async_trait::async_trait;
use portopus_core::mcp::{McpAccess, McpArea, McpConfig};
use portopus_core::model::{DbConnection, DbDriver, Environment, Host};
use portopus_core::observe::*;
use portopus_core::{Error, Result};
use portopus_observe::agent::{AgentBackend, AgentPermissions, AgentSource};
use portopus_observe::source::{capabilities, database_capabilities, host_capabilities};
use portopus_store::Store;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub struct Sources {
    pub store: Store,
    pub observe: Arc<Observe>,
}

pub fn id_of(source: &SourceRef) -> &str {
    match source {
        SourceRef::Source { source_id } => source_id,
        SourceRef::Host { host_id } => host_id,
        SourceRef::Database { connection_id } => connection_id,
    }
}

pub fn area_of(source: &SourceRef) -> McpArea {
    match source {
        SourceRef::Source { .. } => McpArea::Sources,
        SourceRef::Host { .. } => McpArea::Hosts,
        SourceRef::Database { .. } => McpArea::Databases,
    }
}

#[async_trait]
impl AgentBackend for Sources {
    /// Production was already chosen item by item, with its mark on the screen.
    async fn permissions(&self) -> Result<AgentPermissions> {
        let config: McpConfig = self.store.state_get(CONFIG).await?.unwrap_or_default();
        let ids = |area| {
            let granted = config.grants.get(&area).cloned().unwrap_or_default();
            granted.into_keys()
        };
        let allowed: BTreeSet<SourceRef> = ids(McpArea::Sources)
            .map(|source_id| SourceRef::Source { source_id })
            .chain(ids(McpArea::Hosts).map(|host_id| SourceRef::Host { host_id }))
            .chain(ids(McpArea::Databases).map(|id| SourceRef::Database { connection_id: id }))
            .collect();
        Ok(AgentPermissions {
            enabled: true,
            production: allowed.clone(),
            allowed,
        })
    }

    async fn sources(&self) -> Result<Vec<AgentSource>> {
        let mut out = Vec::new();
        for s in self.store.list::<ObserveSource>().await? {
            out.push(AgentSource {
                source: SourceRef::Source { source_id: s.id },
                name: s.name,
                production: s.environment == Environment::Production,
                capabilities: capabilities(s.kind),
            });
        }
        for h in self.store.list::<Host>().await? {
            if h.protocol.is_ssh() {
                out.push(AgentSource {
                    source: SourceRef::Host { host_id: h.id },
                    name: h.name,
                    production: h.environment == Environment::Production,
                    capabilities: host_capabilities(),
                });
            }
        }
        for d in self.store.list::<DbConnection>().await? {
            if !matches!(d.driver, DbDriver::Mongodb | DbDriver::Redis) {
                out.push(AgentSource {
                    production: is_production(&self.store, &d).await?,
                    source: SourceRef::Database {
                        connection_id: d.id,
                    },
                    name: d.name,
                    capabilities: database_capabilities(),
                });
            }
        }
        Ok(out)
    }

    async fn query(&self, request: QueryRequest) -> Result<QueryResult> {
        let cancel = CancellationToken::new();
        let result = self.observe.query(request, true, &cancel).await?;
        Ok((*result).clone())
    }

    async fn error(&self, source: &SourceRef, id: &str, range: TimeRange) -> Result<ErrorDetail> {
        let cancel = CancellationToken::new();
        let ready = self.observe.source(source, true, &cancel).await?;
        ready.error(id, range).await
    }

    async fn trace(&self, source: &SourceRef, id: &str, range: TimeRange) -> Result<Trace> {
        let cancel = CancellationToken::new();
        let ready = self.observe.source(source, true, &cancel).await?;
        ready.trace(id, range).await
    }

    async fn search(&self, text: &str) -> Result<SearchResult> {
        self.observe.search(text).await
    }

    async fn catalog(
        &self,
        source: &SourceRef,
        request: CatalogRequest,
    ) -> Result<Vec<CatalogItem>> {
        if let SourceRef::Database { connection_id } = source {
            return self.observe.database_catalog(connection_id, &request).await;
        }
        let cancel = CancellationToken::new();
        let ready = self.observe.source(source, true, &cancel).await?;
        ready.catalog(&request).await
    }

    fn now_ms(&self) -> u64 {
        now_ms()
    }
}

/// What was asked, without the braces of JSON: `service: api · minutes: 30`.
fn describe(arguments: &Value) -> String {
    let Some(map) = arguments.as_object() else {
        return String::new();
    };
    if let Some(expression) = map.get("expression").and_then(Value::as_str) {
        return expression.to_owned();
    }
    let parts = map.iter().filter(|(k, _)| *k != "source").map(|(k, v)| {
        let value = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
        format!("{k}: {value}")
    });
    parts.collect::<Vec<_>>().join(" · ")
}

impl Inner {
    /// Among those the user allowed.
    pub async fn source(&self, call: &Call<'_>, wanted: &str) -> Result<AgentSource> {
        let allowed = self.observe_tools.allowed().await?;
        let Some(found) = find(&allowed, wanted, |s| id_of(&s.source), |s| &s.name)? else {
            let names: Vec<_> = allowed.iter().map(|s| s.name.as_str()).collect();
            return Err(call.denied(format!(
                "{wanted:?} does not exist, does not answer queries or was not allowed by the user. Allowed here: {}",
                names.join(", ")
            )));
        };
        Ok(found.clone())
    }

    /// The tools of `portopus_observe::agent`, which check the permission again.
    pub async fn query_sources(
        &self,
        call: &Call<'_>,
        tool: &str,
        mut arguments: Value,
    ) -> Result<String> {
        call.detail(&describe(&arguments));
        if tool == "search_resources" {
            let areas = [McpArea::Sources, McpArea::Hosts];
            let config = self.config().await?;
            if areas
                .iter()
                .all(|a| config.grants.get(a).is_none_or(|g| g.is_empty()))
            {
                return Err(call.denied("the user has not allowed any source"));
            }
        } else {
            let wanted = arguments["source"]
                .as_str()
                .ok_or_else(|| Error::invalid("the source is missing"))?;
            let source = self.source(call, wanted).await?;
            call.about(area_of(&source.source), &source.name, source.production);
            arguments["source"] = serde_json::to_value(&source.source)?;
        }
        text(&self.observe_tools.call(tool, arguments).await?)
    }

    /// Whether a source was allowed, for the widgets of a dashboard.
    pub fn may_read(config: &McpConfig, source: &SourceRef) -> bool {
        config.access(area_of(source), id_of(source)) >= Some(McpAccess::Read)
    }
}
