//! Notes: the saved records and what crosses to the UI.
use crate::model::{Entity, EntityKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

/// Equivalent to an Obsidian vault: links are resolved inside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Notebook {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub sort: f64,
    /// Folder paths are relative to the notebook, with `/`; empty is the root.
    pub daily_folder: String,
    /// Moment-style format, which may contain `/`.
    pub daily_format: String,
    /// Path of the template note, without extension.
    pub daily_template: Option<String>,
    pub templates_folder: String,
    /// `./` is the folder of the note, and `./x` a folder inside it.
    pub attachments_folder: String,
    /// Property name -> `text`, `list`, `number`, `checkbox`, `date`, `datetime` or `tags`.
    pub property_types: BTreeMap<String, String>,
    pub bookmarks: Vec<NoteBookmark>,
}

impl Default for Notebook {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            color: None,
            sort: 0.0,
            daily_folder: String::new(),
            daily_format: "YYYY-MM-DD".into(),
            daily_template: None,
            templates_folder: "Templates".into(),
            attachments_folder: "Attachments".into(),
            property_types: BTreeMap::new(),
            bookmarks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type")]
#[ts(export)]
pub enum NoteBookmark {
    #[serde(rename_all = "camelCase")]
    Note {
        id: String,
        /// `#heading` or `#^block`.
        #[serde(default)]
        subpath: Option<String>,
        #[serde(default)]
        title: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Folder { id: String },
    #[serde(rename_all = "camelCase")]
    Search { query: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct NoteFolder {
    pub id: String,
    pub notebook_id: String,
    /// Missing parents and cycles (concurrent moves) are treated as the root.
    pub parent_id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum NoteFormat {
    #[default]
    Markdown,
    Canvas,
    Base,
}

impl NoteFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Canvas => "canvas",
            Self::Base => "base",
        }
    }
    pub fn from_extension(ext: &str) -> Option<Self> {
        [Self::Markdown, Self::Canvas, Self::Base]
            .into_iter()
            .find(|f| f.extension().eq_ignore_ascii_case(ext))
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Note {
    pub id: String,
    pub notebook_id: String,
    pub folder_id: Option<String>,
    /// Without extension.
    pub name: String,
    pub format: NoteFormat,
    /// Original text, kept byte for byte.
    pub body: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub trashed_at: Option<u64>,
}

/// Never prints the text.
impl std::fmt::Debug for Note {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Note").field("id", &self.id).finish()
    }
}

/// Attachment. The content is stored apart (ADR 0071) and never changes for a `content_id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct NoteFile {
    pub id: String,
    pub notebook_id: String,
    pub folder_id: Option<String>,
    /// With extension.
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// 32 hexadecimal digits, new for each content.
    pub content_id: String,
    pub sha256: String,
    pub created_at: u64,
    pub trashed_at: Option<u64>,
}

macro_rules! entity {
    ($($t:ident),*) => {$(
        impl Entity for $t {
            const KIND: EntityKind = EntityKind::$t;
            fn id(&self) -> &str { &self.id }
        }
    )*};
}
entity!(Notebook, NoteFolder, Note, NoteFile);

/// Records written together, in one transaction.
#[derive(Debug, Clone)]
pub enum NoteRecord {
    Notebook(Notebook),
    Folder(NoteFolder),
    Note(Note),
    File(NoteFile),
}

/// Everything about a note except its text.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteMeta {
    pub id: String,
    pub notebook_id: String,
    pub folder_id: Option<String>,
    pub name: String,
    /// Folders and name, with `/` and without extension.
    pub path: String,
    pub format: NoteFormat,
    pub created_at: u64,
    pub updated_at: u64,
    pub trashed_at: Option<u64>,
    pub size: u64,
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NotesTree {
    pub folders: Vec<NoteFolder>,
    /// Includes the trash (`trashed_at`).
    pub notes: Vec<NoteMeta>,
    pub files: Vec<NoteFile>,
}

#[derive(Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteDoc {
    pub meta: NoteMeta,
    pub body: String,
    /// Identifies the text; hand it back on saving.
    pub revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteSaved {
    pub revision: String,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type")]
#[ts(export)]
pub enum NoteItemRef {
    Note { id: String },
    Folder { id: String },
    File { id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteVersion {
    pub id: String,
    pub at: u64,
    pub size: u64,
}

/// Destination of a link that exists. `subpath` is `#heading` or `#^block`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteTarget {
    pub item: NoteItemRef,
    pub path: String,
    pub subpath: Option<String>,
    /// `false` when the heading or block does not exist.
    pub subpath_found: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteOutgoing {
    /// As written, without the alias.
    pub target: String,
    pub resolved: Option<NoteTarget>,
    pub embed: bool,
    pub count: u32,
}

/// Line of a note that mentions something. `ranges` are UTF-16 offsets in `text`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteMatch {
    /// Starts at 1.
    pub line: u32,
    pub text: String,
    pub ranges: Vec<(u32, u32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteMatches {
    pub note_id: String,
    pub matches: Vec<NoteMatch>,
    /// Counts also what did not fit in `matches`.
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteLinks {
    pub outgoing: Vec<NoteOutgoing>,
    pub backlinks: Vec<NoteMatches>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteHeading {
    pub level: u8,
    pub text: String,
    pub line: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteBlock {
    /// Without the `^`.
    pub id: String,
    pub line: u32,
}

/// What `[[note#` can point to.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteAnchors {
    pub headings: Vec<NoteHeading>,
    pub blocks: Vec<NoteBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteTag {
    /// Without the `#`; nested tags have `/`.
    pub name: String,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteProperty {
    pub name: String,
    /// Same names as `Notebook::property_types`; guessed from the values when not declared.
    pub kind: String,
    pub count: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct NoteGraphOptions {
    /// With it, only what is up to `depth` links away.
    pub center: Option<String>,
    pub depth: u32,
    pub tags: bool,
    pub files: bool,
    pub unresolved: bool,
    pub orphans: bool,
    /// Search query that filters the notes.
    pub query: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum NoteGraphKind {
    Note,
    File,
    Tag,
    Unresolved,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteGraphNode {
    /// Record id, or the text itself for tags and unresolved links.
    pub id: String,
    pub kind: NoteGraphKind,
    pub label: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteGraph {
    pub nodes: Vec<NoteGraphNode>,
    /// Pairs of positions in `nodes`, without repetition.
    pub edges: Vec<(u32, u32)>,
}

/// Payload of `notes:changed`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NotesChanged {
    /// Notebooks whose tree changed (names, folders, tags, trash); reload it.
    pub trees: Vec<String>,
    /// Notes whose text changed.
    pub notes: Vec<String>,
    /// The list of notebooks changed.
    pub notebooks: bool,
}

// Bases

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BaseColumn {
    /// `note.x`, `file.name` or `formula.x`.
    pub id: String,
    pub label: String,
    /// Summary already formatted, if the view has one.
    pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type", content = "value")]
#[ts(export)]
pub enum BaseValue {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    /// ISO 8601, with or without time.
    Date(String),
    /// Link to a note or file, as `[[target|alias]]`.
    Link(String),
    List(Vec<BaseValue>),
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BaseRow {
    pub item: NoteItemRef,
    pub path: String,
    /// One per column.
    pub values: Vec<BaseValue>,
    /// Attachment or link of the card's cover, as written in the property.
    pub cover: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BaseGroup {
    /// `None` when the view does not group.
    pub key: Option<BaseValue>,
    pub rows: Vec<BaseRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BaseViewInfo {
    pub name: String,
    /// `table`, `cards`, `list` or one this version cannot draw.
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BaseResult {
    pub views: Vec<BaseViewInfo>,
    /// Position of the evaluated view in `views`.
    pub view: u32,
    pub columns: Vec<BaseColumn>,
    pub groups: Vec<BaseGroup>,
    pub total: u32,
    /// Things of the file this version does not support or could not understand.
    pub warnings: Vec<String>,
}

// Obsidian

/// Vault registered in the Obsidian installed on this computer.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ObsidianVault {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ObsidianIssueKind {
    /// Not UTF-8; not imported.
    Encoding,
    /// Above the attachment limit; not imported.
    TooLarge,
    /// Symbolic link; not followed.
    Symlink,
    Unreadable,
    /// The name is not valid here and was changed.
    Renamed,
    /// Link with no destination in the vault.
    BrokenLink,
    /// Content of a community plugin, kept as text.
    PluginSyntax,
    /// Setting or bookmark with no equivalent.
    Setting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ObsidianIssue {
    pub kind: ObsidianIssueKind,
    /// Relative to the vault.
    pub path: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ObsidianPreview {
    pub path: String,
    pub name: String,
    /// Has a `.obsidian` folder.
    pub is_vault: bool,
    pub notes: u32,
    pub canvases: u32,
    pub bases: u32,
    pub files: u32,
    pub folders: u32,
    pub bytes: u64,
    /// Compared with the chosen notebook: new, different and equal items.
    pub added: u32,
    pub changed: u32,
    pub unchanged: u32,
    pub issues: Vec<ObsidianIssue>,
    /// Issues that did not fit in the list.
    pub more_issues: u32,
}

/// For items that exist in the notebook with other content.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ObsidianConflict {
    /// Keeps the one in Portopus.
    #[default]
    Skip,
    /// The replaced text stays in the version history.
    Replace,
    /// Imports next to it, under another name.
    KeepBoth,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ObsidianImport {
    pub path: String,
    /// `None` creates a notebook called `name`.
    pub notebook_id: Option<String>,
    pub name: String,
    pub conflict: ObsidianConflict,
    pub attachments: bool,
    /// Daily note, templates, attachments folder, property types and bookmarks.
    pub settings: bool,
}

/// Result of importing or exporting.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ObsidianReport {
    pub notebook_id: String,
    pub notes: u32,
    pub files: u32,
    pub folders: u32,
    pub skipped: u32,
    pub issues: Vec<ObsidianIssue>,
    pub more_issues: u32,
}
