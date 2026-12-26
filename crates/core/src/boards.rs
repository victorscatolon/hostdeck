//! Boards of Jira, Azure DevOps and Trello: saved accounts and the format every connector answers in.
use crate::Error;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum BoardTool {
    #[default]
    Jira,
    AzureDevops,
    Trello,
}

impl BoardTool {
    pub const ALL: [Self; 3] = [Self::Jira, Self::AzureDevops, Self::Trello];
}

/// Access to one site, organization or user. The token is a separate secret.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct BoardAccount {
    pub id: String,
    pub name: String,
    pub tool: BoardTool,
    /// Site of Jira or organization of Azure DevOps. Empty for Trello.
    pub url: String,
    /// E-mail of the Jira account.
    pub username: String,
    pub secret_id: Option<String>,
    /// Trello API key of the user's own. It is public by design; empty uses the one of the app.
    pub api_key: String,
    /// Last valid day of the token, as `YYYY-MM-DD`.
    pub expires_at: Option<String>,
    pub color: Option<String>,
    /// Does not announce what happens in it.
    pub quiet: bool,
    pub sort: f64,
}

/// Board kept at hand, with what was last chosen in it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct BoardLink {
    pub id: String,
    pub account_id: String,
    /// `BoardInfo::id`.
    pub board_id: String,
    pub name: String,
    pub color: Option<String>,
    pub favorite: bool,
    pub sort: f64,
    pub last_sprint_id: Option<String>,
    pub last_project_id: Option<String>,
    pub last_type_id: Option<String>,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FlagKind {
    /// Field of the tool.
    #[default]
    Native,
    /// Label or tag, visible to everyone on the board.
    Label,
}

/// What a tool offers; the UI hides the rest.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct BoardCapabilities {
    pub flag: FlagKind,
    pub sprints: bool,
    pub lanes: bool,
    pub card_types: bool,
    pub priorities: bool,
    pub many_assignees: bool,
    pub checklists: bool,
    pub subtasks: bool,
    /// Key of the app in tools that identify it. Without one, the user needs a key of their own.
    pub app_key: Option<String>,
}

/// Who the token belongs to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct BoardUser {
    pub id: String,
    pub name: String,
    pub avatar_url: Option<String>,
    /// What to write in a comment to call this person. Empty when it is not possible.
    pub mention: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct BoardInfo {
    pub id: String,
    pub name: String,
    /// Project, team or workspace.
    pub place: String,
    pub url: Option<String>,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum StatusCategory {
    #[default]
    ToDo,
    Doing,
    Done,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardStatus {
    pub id: String,
    pub name: String,
    pub category: StatusCategory,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct BoardColumn {
    pub id: String,
    pub name: String,
    /// More than one is common in Jira; none is a column that receives no card.
    pub statuses: Vec<CardStatus>,
    pub min: Option<u32>,
    pub max: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct BoardLane {
    pub id: String,
    pub name: String,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SprintState {
    #[default]
    Active,
    Future,
    Closed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Sprint {
    pub id: String,
    pub name: String,
    pub state: SprintState,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Board {
    pub info: BoardInfo,
    pub columns: Vec<BoardColumn>,
    pub lanes: Vec<BoardLane>,
    /// Active and future, in the order of the tool.
    pub sprints: Vec<Sprint>,
    /// Cards can be reordered by hand.
    pub can_rank: bool,
    /// `CardScope::Board` only has the cards of the active sprints.
    pub active_only: bool,
}

/// Which cards of the board to read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum CardScope {
    #[default]
    Board,
    Sprint {
        sprint_id: String,
    },
    Backlog,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardLabel {
    /// The name itself in tools where labels have no id.
    pub id: String,
    pub name: String,
    /// Colour in the tool, by name or `#rrggbb`.
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct NamedItem {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardSummary {
    pub id: String,
    /// `ABC-123`, or the number of the card.
    pub key: String,
    pub title: String,
    pub url: Option<String>,
    pub card_type: Option<NamedItem>,
    /// `None` when the status is in no column of the board.
    pub column_id: Option<String>,
    pub lane_id: Option<String>,
    pub status: CardStatus,
    pub assignees: Vec<BoardUser>,
    pub labels: Vec<CardLabel>,
    pub priority: Option<NamedItem>,
    /// `YYYY-MM-DD`.
    pub due: Option<String>,
    pub flagged: bool,
    pub sprint_id: Option<String>,
    pub parent: Option<NamedItem>,
    pub updated_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardPage {
    pub cards: Vec<CardSummary>,
    /// There were more cards than the limit.
    pub truncated: bool,
}

/// Text of a card as Markdown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardText {
    pub markdown: String,
    /// `false` when converting it back would lose something: it is shown, but not edited.
    pub editable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardComment {
    pub id: String,
    pub author: BoardUser,
    pub text: CardText,
    pub created_ms: Option<u64>,
    pub edited: bool,
    /// Written by the owner of the token.
    pub mine: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ChecklistItem {
    pub id: String,
    pub name: String,
    pub done: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Checklist {
    pub id: String,
    pub name: String,
    pub items: Vec<ChecklistItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum ChecklistChange {
    Create {
        name: String,
    },
    Add {
        checklist_id: String,
        name: String,
    },
    Check {
        item_id: String,
        done: bool,
    },
    Remove {
        checklist_id: String,
        item_id: String,
    },
}

/// Card that is part of another.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardChild {
    pub id: String,
    pub key: String,
    pub title: String,
    pub status: CardStatus,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardAttachment {
    pub id: String,
    pub name: String,
    /// Empty when the tool does not say.
    pub mime: String,
    pub size: Option<u64>,
    pub created_ms: Option<u64>,
    /// Only for an address someone attached: there is no file in the tool.
    pub link: Option<String>,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CardEventKind {
    Created,
    Status,
    Title,
    Description,
    Assignee,
    Labels,
    Priority,
    Due,
    Sprint,
    Parent,
    Attachment,
    Checklist,
    /// Told by the name of the field in the tool.
    #[default]
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardFieldChange {
    pub kind: CardEventKind,
    /// Name of the field in the tool.
    pub name: String,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardEvent {
    pub id: String,
    pub author: BoardUser,
    pub at_ms: Option<u64>,
    pub changes: Vec<CardFieldChange>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardHistory {
    /// Newest first.
    pub events: Vec<CardEvent>,
    /// There are older ones, which were not read.
    pub more: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Card {
    pub summary: CardSummary,
    pub description: CardText,
    pub reporter: Option<BoardUser>,
    pub created_ms: Option<u64>,
    /// Oldest first.
    pub comments: Vec<CardComment>,
    pub more_comments: bool,
    pub checklists: Vec<Checklist>,
    pub children: Vec<CardChild>,
    pub attachments: Vec<CardAttachment>,
}

/// Card read without its board, such as one of a search.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct FoundCard {
    pub card: CardSummary,
    /// Only in tools where a card is always on one board.
    pub board_id: Option<String>,
    /// Project or board, by name.
    pub place: String,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CardNewsKind {
    #[default]
    Assigned,
    Mentioned,
    Commented,
    Moved,
    /// Told by the app itself, from the date of the card.
    Due,
}

/// Something another person did that matters to the owner of the token.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardNews {
    /// The same every time the same thing is read.
    pub id: String,
    pub kind: CardNewsKind,
    pub card: FoundCard,
    pub author: BoardUser,
    pub at_ms: Option<u64>,
    /// Where the card went, in `Moved`.
    pub status: String,
}

/// What happened to the repository when the work on a card started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type")]
#[ts(export)]
pub enum BranchStart {
    Created,
    /// It already existed, here or in a remote.
    Switched,
    /// The repository was already there.
    Current,
    /// There are changes that were not committed, so nothing was done.
    Dirty {
        files: u32,
    },
}

/// How far the news were read. Given back as it came.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct InboxMark {
    /// Last change seen in each card.
    pub cards: BTreeMap<String, u64>,
    pub at_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct BoardInbox {
    /// Assigned to the owner of the token: the open ones and the ones finished in the last days.
    pub cards: Vec<FoundCard>,
    pub truncated: bool,
    /// Empty the first time.
    pub news: Vec<CardNews>,
    pub mark: InboxMark,
}

/// One edit at a time, so that two people editing different fields do not get in each other's way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum CardChange {
    Title {
        value: String,
    },
    /// `before` is the text the user started from: if it is no longer the one in the tool, nothing is saved.
    Description {
        markdown: String,
        before: String,
    },
    /// Only the difference, to keep what someone else has just added.
    Assignees {
        add: Vec<String>,
        remove: Vec<String>,
    },
    /// `CardLabel::id`.
    Labels {
        add: Vec<String>,
        remove: Vec<String>,
    },
    Priority {
        id: String,
    },
    Due {
        date: Option<String>,
    },
    Flag {
        on: bool,
    },
    /// `None` is the backlog.
    Sprint {
        id: Option<String>,
    },
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CardFieldKind {
    #[default]
    Text,
    LongText,
    Number,
    Date,
    Option,
    Options,
    User,
    /// Cannot be filled in here: the card has to be edited in the tool.
    Unsupported,
}

/// Field the tool requires, or accepts, when creating or moving.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardField {
    pub id: String,
    pub name: String,
    pub kind: CardFieldKind,
    /// Required and without a default value.
    pub required: bool,
    pub options: Vec<NamedItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum CardFieldValue {
    Text {
        value: String,
    },
    Number {
        value: f64,
    },
    /// `YYYY-MM-DD`.
    Date {
        value: String,
    },
    Option {
        id: String,
    },
    Options {
        ids: Vec<String>,
    },
    User {
        id: String,
    },
}

/// Values by `CardField::id`.
pub type CardFieldValues = BTreeMap<String, CardFieldValue>;

/// Step of the workflow of a card.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardTransition {
    pub id: String,
    pub name: String,
    pub to: CardStatus,
    pub fields: Vec<CardField>,
}

/// Where a card is dropped.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardTarget {
    pub column_id: String,
    /// Chosen status, when the column has more than one.
    pub status_id: Option<String>,
    pub lane_id: Option<String>,
    /// Neighbours in the column; at most one is needed.
    pub before_id: Option<String>,
    pub after_id: Option<String>,
}

/// How a card would get to a column. Nothing was changed yet.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct MovePlan {
    pub steps: Vec<CardTransition>,
    /// `false` when the way is not known: `options` has the next steps to choose from.
    pub complete: bool,
    /// Goes through a status of conclusion before the end.
    pub through_done: bool,
    pub options: Vec<CardTransition>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct MoveRequest {
    pub card_id: String,
    pub target: CardTarget,
    pub fields: CardFieldValues,
    /// The user accepted passing through a status of conclusion.
    pub allow_done: bool,
    /// `CardTransition::id` chosen as the next step.
    pub next_id: Option<String>,
}

/// Why a card stopped before the column. It stays where it is and the move can go on from there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
#[ts(export)]
pub enum MoveStop {
    Choose { options: Vec<CardTransition> },
    Fields { transition: CardTransition },
    ConfirmDone { status: CardStatus },
    Failed { error: Error },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct MoveResult {
    /// `None` when the card moved, but could not be read again.
    pub card: Option<CardSummary>,
    /// Steps taken now.
    pub steps: Vec<CardTransition>,
    pub stop: Option<MoveStop>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct NewCard {
    pub project_id: String,
    pub type_id: String,
    pub title: String,
    pub description: String,
    pub assignee_ids: Vec<String>,
    pub label_ids: Vec<String>,
    pub priority_id: Option<String>,
    pub due: Option<String>,
    pub sprint_id: Option<String>,
    pub target: CardTarget,
    pub fields: CardFieldValues,
    pub allow_done: bool,
}

/// The card exists even when it did not get to the sprint or to the column.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CreateResult {
    pub card: CardSummary,
    pub sprint_error: Option<Error>,
    pub stop: Option<MoveStop>,
}

/// What can be created on a board.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CardTypeInfo {
    pub project: NamedItem,
    pub card_type: NamedItem,
}
