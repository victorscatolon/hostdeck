//! MCP server: what the user allowed to the agents and what crosses to the UI.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

pub const DEFAULT_PORT: u16 = 47_613;

/// What the user chooses item by item. The ids are those of the records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum McpArea {
    Hosts,
    Databases,
    /// Credentials of the vault, with their values.
    Credentials,
    /// Notebooks.
    Notes,
    /// Collections of requests.
    Apis,
    Dashboards,
    /// Saved boards.
    Boards,
    /// Observability sources, which are never written to.
    Sources,
}

impl McpArea {
    pub const ALL: [Self; 8] = [
        Self::Hosts,
        Self::Databases,
        Self::Credentials,
        Self::Notes,
        Self::Apis,
        Self::Dashboards,
        Self::Boards,
        Self::Sources,
    ];

    /// The values of the vault and the observability tools are only read.
    pub fn writable(self) -> bool {
        !matches!(self, Self::Credentials | Self::Sources)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum McpAccess {
    Read,
    Write,
}

/// When a change waits for the user. What destroys data always does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum McpApproval {
    #[default]
    Always,
    Production,
    Destructive,
}

/// Stays on this device. Empty, the default, allows nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct McpConfig {
    pub port: u16,
    pub grants: BTreeMap<McpArea, BTreeMap<String, McpAccess>>,
    /// Agents may create dashboards; those they create can be changed by them.
    pub new_dashboards: bool,
    pub approval: McpApproval,
    /// The only folder of this computer that uploads read and downloads write. `None` turns both off.
    pub local_folder: Option<String>,
    /// Starts the server when the vault opens.
    pub auto_start: bool,
    /// The vault does not lock by inactivity while the server is on.
    pub keep_unlocked: bool,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            grants: BTreeMap::new(),
            new_dashboards: false,
            approval: McpApproval::default(),
            local_folder: None,
            auto_start: false,
            keep_unlocked: false,
        }
    }
}

impl McpConfig {
    pub fn access(&self, area: McpArea, id: &str) -> Option<McpAccess> {
        let access = *self.grants.get(&area)?.get(id)?;
        Some(if area.writable() {
            access
        } else {
            McpAccess::Read
        })
    }
}

/// What a tool does; picks the icon of the log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum McpAction {
    #[default]
    Read,
    Write,
    Delete,
    Search,
    /// Reads a database or a source in its language.
    Query,
    /// Changes a database.
    Execute,
    Command,
    FileRead,
    FileWrite,
    Transfer,
    /// The value of a credential.
    Secret,
    /// Sends a saved request.
    Send,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum McpOutcome {
    #[default]
    Running,
    /// Waiting for the user to allow it.
    Waiting,
    Done,
    /// Not allowed by the permissions or by the user.
    Denied,
    Failed,
    /// The agent gave up.
    Cancelled,
}

/// A line of the log. Has what was asked, never what was answered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct McpActivity {
    pub id: String,
    pub at: u64,
    /// Name the program gives itself, such as "claude-code".
    pub client: String,
    pub tool: String,
    pub action: McpAction,
    pub area: Option<McpArea>,
    /// Name of the item.
    pub target: String,
    pub production: bool,
    /// Command, SQL, path... with the usual shapes of a secret hidden.
    pub detail: String,
    pub outcome: McpOutcome,
    pub error: Option<String>,
    pub elapsed_ms: u64,
}

/// A change that waits for the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct McpRequest {
    pub id: String,
    pub client: String,
    pub tool: String,
    pub action: McpAction,
    pub area: McpArea,
    pub target: String,
    pub production: bool,
    /// Everything that will be done, as it will be done.
    pub detail: String,
    /// Destroys data: asked every time, whatever the settings.
    pub destructive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum McpAnswer {
    Allow,
    /// Also the next changes of the same agent to the same item, until the server stops.
    AllowItem,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct McpStatus {
    pub running: bool,
    /// The one in use, or the one of the configuration.
    pub port: u16,
    /// Program the agents start: this one.
    pub program: String,
    pub args: Vec<String>,
    pub pending: Vec<McpRequest>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_allowed_by_default() {
        let config: McpConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(config, McpConfig::default());
        for area in McpArea::ALL {
            assert_eq!(config.access(area, "x"), None);
        }
        assert_eq!(config.approval, McpApproval::Always);
    }

    #[test]
    fn what_is_only_read_cannot_be_written() {
        let all = |a| (a, BTreeMap::from([("x".to_owned(), McpAccess::Write)]));
        let config = McpConfig {
            grants: McpArea::ALL.map(all).into(),
            ..McpConfig::default()
        };
        for area in McpArea::ALL {
            let wanted = if area.writable() {
                McpAccess::Write
            } else {
                McpAccess::Read
            };
            assert_eq!(config.access(area, "x"), Some(wanted));
        }
        assert_eq!(config.access(McpArea::Hosts, "y"), None);
    }
}
