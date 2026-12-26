//! Finds the item a tool names among those the user allowed.
use super::call::Call;
use super::{Inner, text};
use crate::resolve::is_production;
use portopus_core::api::ApiCollection;
use portopus_core::boards::{BoardAccount, BoardLink};
use portopus_core::mcp::*;
use portopus_core::model::{Credential, DbConnection, Entity, Environment, Host};
use portopus_core::notes::Notebook;
use portopus_core::observe::{Dashboard, SourceRef};
use portopus_core::{Error, Result};
use serde_json::{Value, json};

pub trait Named {
    fn name(&self) -> &str;
}
macro_rules! named {
    ($($t:ty),*) => {$(impl Named for $t { fn name(&self) -> &str { &self.name } })*};
}
named!(
    Host,
    DbConnection,
    Credential,
    Notebook,
    ApiCollection,
    Dashboard,
    BoardLink
);

/// By id, or by a name only one of them has. `None` in the error of what is not there, so that the
/// agent does not learn that something it cannot use exists.
pub fn find<'a, T>(
    items: &'a [T],
    wanted: &str,
    id: impl Fn(&T) -> &str,
    name: impl Fn(&T) -> &str,
) -> Result<Option<&'a T>> {
    let wanted = wanted.trim();
    if let Some(found) = items.iter().find(|i| id(i) == wanted) {
        return Ok(Some(found));
    }
    let lower = wanted.to_lowercase();
    let mut same = items.iter().filter(|i| name(i).to_lowercase() == lower);
    match (same.next(), same.next()) {
        (Some(_), Some(_)) => Err(Error::invalid(format!(
            "more than one item is called {wanted}: use the id"
        ))),
        (found, _) => Ok(found),
    }
}

impl Inner {
    fn choose<T: Entity + Named>(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        area: McpArea,
        mut items: Vec<T>,
        wanted: &str,
        need: McpAccess,
    ) -> Result<T> {
        items.retain(|i| config.access(area, i.id()).is_some());
        let Some(found) = find(&items, wanted, T::id, T::name)? else {
            let names: Vec<_> = items.iter().map(T::name).collect();
            return Err(call.denied(format!(
                "{wanted:?} does not exist or was not allowed by the user. Allowed here: {}",
                if names.is_empty() {
                    "nothing".to_owned()
                } else {
                    names.join(", ")
                }
            )));
        };
        let id = found.id().to_owned();
        call.about(area, found.name(), false);
        if config.access(area, &id) < Some(need) {
            return Err(call.denied(format!(
                "{} is read-only for agents. The user can change that in Portopus, on the AI agents page",
                found.name()
            )));
        }
        items
            .into_iter()
            .find(|i| i.id() == id)
            .ok_or_else(|| Error::not_found(wanted))
    }

    pub async fn host(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        wanted: &str,
        need: McpAccess,
    ) -> Result<Host> {
        let all = self.parts.store.list().await?;
        let host: Host = self.choose(call, config, McpArea::Hosts, all, wanted, need)?;
        let production = host.environment == Environment::Production;
        call.about(McpArea::Hosts, &host.name, production);
        Ok(host)
    }

    pub async fn connection(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        wanted: &str,
        need: McpAccess,
    ) -> Result<(DbConnection, bool)> {
        let all = self.parts.store.list().await?;
        let db: DbConnection = self.choose(call, config, McpArea::Databases, all, wanted, need)?;
        let production = is_production(&self.parts.store, &db).await?;
        call.about(McpArea::Databases, &db.name, production);
        Ok((db, production))
    }

    pub async fn credential(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        wanted: &str,
    ) -> Result<Credential> {
        let all = self.parts.store.list().await?;
        let area = McpArea::Credentials;
        self.choose(call, config, area, all, wanted, McpAccess::Read)
    }

    pub async fn notebook(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        wanted: &str,
        need: McpAccess,
    ) -> Result<Notebook> {
        let all = self.parts.notes.notebooks().await?;
        self.choose(call, config, McpArea::Notes, all, wanted, need)
    }

    pub async fn collection(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        wanted: &str,
        need: McpAccess,
    ) -> Result<ApiCollection> {
        let all = self.parts.api.collections().await?;
        let found = self.choose(call, config, McpArea::Apis, all, wanted, need)?;
        let production = found.environment == Environment::Production;
        call.about(McpArea::Apis, &found.name, production);
        Ok(found)
    }

    pub async fn dashboard(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        wanted: &str,
        need: McpAccess,
    ) -> Result<Dashboard> {
        let all = self.parts.store.list().await?;
        self.choose(call, config, McpArea::Dashboards, all, wanted, need)
    }

    pub async fn board_link(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        wanted: &str,
        need: McpAccess,
    ) -> Result<BoardLink> {
        let all = self.parts.store.list().await?;
        self.choose(call, config, McpArea::Boards, all, wanted, need)
    }

    pub async fn list_access(&self, config: &McpConfig) -> Result<String> {
        let store = &self.parts.store;
        let access = |area, id: &str| config.access(area, id);
        let mut out = json!({
            "canCreateDashboards": config.new_dashboards,
            "localFolder": config.local_folder,
        });
        let mut hosts = Vec::new();
        for h in store.list::<Host>().await? {
            if let Some(a) = access(McpArea::Hosts, &h.id) {
                hosts.push(json!({
                    "name": h.name, "id": h.id, "access": a, "production": h.environment == Environment::Production,
                    "protocol": h.protocol, "address": h.address, "system": h.os, "tags": h.tags,
                }));
            }
        }
        let mut databases = Vec::new();
        for d in store.list::<DbConnection>().await? {
            if let Some(a) = access(McpArea::Databases, &d.id) {
                let a = if d.read_only { McpAccess::Read } else { a };
                databases.push(json!({
                    "name": d.name, "id": d.id, "access": a, "production": is_production(store, &d).await?,
                    "kind": d.driver, "database": d.database, "tags": d.tags,
                }));
            }
        }
        let mut credentials = Vec::new();
        for c in store.list::<Credential>().await? {
            if let Some(a) = access(McpArea::Credentials, &c.id) {
                credentials.push(json!({
                    "name": c.name, "id": c.id, "access": a, "kind": c.kind, "username": c.username,
                    "url": c.url, "tags": c.tags,
                }));
            }
        }
        let simple = |area, id: &str, name: &str| {
            access(area, id).map(|a| json!({ "name": name, "id": id, "access": a }))
        };
        let notebooks: Vec<Value> = self
            .parts
            .notes
            .notebooks()
            .await?
            .iter()
            .filter_map(|n| simple(McpArea::Notes, &n.id, &n.name))
            .collect();
        let apis: Vec<Value> = self
            .parts
            .api
            .collections()
            .await?
            .iter()
            .filter_map(|c| {
                let mut item = simple(McpArea::Apis, &c.id, &c.name)?;
                item["production"] = (c.environment == Environment::Production).into();
                Some(item)
            })
            .collect();
        let dashboards: Vec<Value> = store
            .list::<Dashboard>()
            .await?
            .iter()
            .filter_map(|d| simple(McpArea::Dashboards, &d.id, &d.name))
            .collect();
        let accounts = store.list::<BoardAccount>().await?;
        let boards: Vec<Value> = store
            .list::<BoardLink>()
            .await?
            .iter()
            .filter_map(|b| {
                let mut item = simple(McpArea::Boards, &b.id, &b.name)?;
                let account = accounts.iter().find(|a| a.id == b.account_id)?;
                item["tool"] = json!(account.tool);
                item["account"] = json!(account.name);
                Some(item)
            })
            .collect();
        let sources: Vec<Value> = self
            .observe_tools
            .allowed()
            .await?
            .iter()
            .filter_map(|s| match &s.source {
                SourceRef::Source { source_id } => Some(json!({
                    "name": s.name, "id": source_id, "access": McpAccess::Read, "production": s.production,
                    "signals": s.capabilities.signals, "languages": s.capabilities.languages,
                })),
                // Already listed above.
                _ => None,
            })
            .collect();
        for (area, items) in [
            ("hosts", hosts),
            ("databases", databases),
            ("credentials", credentials),
            ("notebooks", notebooks),
            ("apiCollections", apis),
            ("dashboards", dashboards),
            ("boards", boards),
            ("sources", sources),
        ] {
            out[area] = items.into();
        }
        text(&out)
    }
}
