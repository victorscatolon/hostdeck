//! Importing hosts, databases and credentials from other programs.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ImportSource {
    Winscp,
    Dbeaver,
    /// A `.env` file: one credential per variable.
    Dotenv,
    /// JSON export, plain or protected by a password.
    Bitwarden,
    /// `.1pux` export.
    Onepassword,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ImportPassword {
    #[default]
    None,
    Saved,
    /// Protected by a master password of the source program.
    Unreadable,
}

/// What the UI shows before importing. Secrets never come here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportEntry {
    pub id: String,
    pub name: String,
    pub folder: Option<String>,
    /// Condensed address, such as `user@host:22`, or the SQLite file. For a credential, the user and
    /// the site, if any.
    pub target: String,
    /// SSH servers along the way, from the nearest to the farthest.
    pub via: Vec<String>,
    pub password: ImportPassword,
    /// Protocol, driver or kind of item Hostdeck does not support; the entry cannot be imported.
    pub unsupported: Option<String>,
    /// Options present in the source with no equivalent here.
    pub ignored: Vec<String>,
    /// There is already an entry with the same destination, or a credential with the same name and
    /// user in the same project.
    pub exists: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportPreview {
    /// File or folder the entries came from.
    pub path: String,
    pub entries: Vec<ImportEntry>,
    /// The file has the secrets in plain text, and should not be left around.
    pub plain_text: bool,
}

/// How many records were created, counting jump and tunnel hosts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportSummary {
    pub hosts: u32,
    pub databases: u32,
    pub credentials: u32,
}
