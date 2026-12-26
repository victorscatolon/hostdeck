use crate::connectors::azure::Azure;
use crate::connectors::jira::Jira;
use crate::connectors::trello::{self, Trello};
use async_trait::async_trait;
use portopus_core::boards::*;
use portopus_core::{Error, ErrorCode, Result, Secret};
use std::sync::Arc;

/// A saved account with its token in hand.
#[derive(Clone)]
pub struct AccountConfig {
    pub account: BoardAccount,
    pub token: Secret,
    /// Name of the label that marks a blocked card, when it has to be created in the tool.
    pub blocked_label: String,
}

/// Files go whole through the memory.
pub const MAX_FILE: usize = 50 * 1024 * 1024;

pub struct NewFile<'a> {
    pub name: &'a str,
    pub mime: &'a str,
    pub bytes: &'a [u8],
}

/// What happened in a card, newest first in both lists or not: whoever reads it goes by the dates.
#[derive(Debug, Default)]
pub struct Activity {
    pub events: Vec<CardEvent>,
    pub comments: Vec<CardComment>,
}

/// Cards found, with the newest change first.
#[derive(Debug, Default)]
pub struct Found {
    pub cards: Vec<FoundCard>,
    pub truncated: bool,
}

/// What a tool answers about a card that is not there, or whose id is not one.
pub(crate) fn there(result: Result<bool>) -> Result<bool> {
    match result {
        Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::InvalidInput) => Ok(false),
        other => other,
    }
}

fn unsupported() -> Error {
    Error::new(ErrorCode::Unsupported, "this tool does not have it")
}

pub fn connect(config: AccountConfig) -> Result<Arc<dyn BoardProvider>> {
    match config.account.tool {
        BoardTool::Jira => Ok(Arc::new(Jira::new(&config)?)),
        BoardTool::Trello => Ok(Arc::new(Trello::new(&config)?)),
        BoardTool::AzureDevops => Ok(Arc::new(Azure::new(&config)?)),
    }
}

/// What a connector does. Dropping a future cancels the request, but not what the server already
/// received: a write without an answer is checked by reading, never repeated.
#[async_trait]
pub trait BoardProvider: Send + Sync {
    /// Checks the address and the token.
    async fn me(&self) -> Result<BoardUser>;

    /// The same as `me`, without asking again.
    async fn owner(&self) -> Result<BoardUser>;

    async fn boards(&self) -> Result<Vec<BoardInfo>>;

    async fn board(&self, board_id: &str) -> Result<Board>;

    async fn cards(&self, board_id: &str, scope: &CardScope) -> Result<CardPage>;

    async fn card(&self, board_id: &str, card_id: &str) -> Result<Card>;

    /// How the card would get to the column, without moving it.
    async fn plan(&self, board_id: &str, request: &MoveRequest) -> Result<MovePlan>;

    /// An error means that nothing changed. What happens after the first step is in the result.
    async fn move_card(&self, board_id: &str, request: &MoveRequest) -> Result<MoveResult>;

    /// Only what is in `change` is sent, so that it does not undo what someone else has just changed.
    async fn edit(&self, board_id: &str, card_id: &str, change: &CardChange)
    -> Result<CardSummary>;

    async fn comment(&self, card_id: &str, markdown: &str) -> Result<CardComment>;

    /// Checklists of the card after the change.
    async fn checklist(&self, _card_id: &str, _change: &ChecklistChange) -> Result<Vec<Checklist>> {
        Err(unsupported())
    }

    async fn add_child(&self, _board_id: &str, _card_id: &str, _title: &str) -> Result<CardChild> {
        Err(unsupported())
    }

    async fn history(&self, board_id: &str, card_id: &str) -> Result<CardHistory>;

    async fn attach(
        &self,
        board_id: &str,
        card_id: &str,
        file: NewFile<'_>,
    ) -> Result<CardAttachment>;

    /// The file, which is an error when it is larger than `MAX_FILE`.
    async fn attachment(
        &self,
        board_id: &str,
        card_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>>;

    /// Assigned to the owner of the token: the open ones and the ones finished in the last days.
    async fn mine(&self) -> Result<Found>;

    /// By the key, if `text` is one, or by the words of the title.
    async fn find(&self, text: &str) -> Result<Vec<FoundCard>>;

    /// Changed since yesterday, where the owner of the token may have been mentioned.
    async fn mentions(&self) -> Result<Vec<FoundCard>>;

    async fn activity(&self, card: &FoundCard) -> Result<Activity>;

    /// Whether the card is on the board. What cannot be found is not.
    async fn holds(&self, board_id: &str, card_id: &str) -> Result<bool>;

    /// A board where the card can be read, one of `preferred` if possible.
    async fn locate(&self, card_id: &str, preferred: &[String]) -> Result<String>;

    async fn card_types(&self, board_id: &str) -> Result<Vec<CardTypeInfo>>;

    /// Fields beyond the ones of `NewCard`.
    async fn new_card_fields(&self, project_id: &str, type_id: &str) -> Result<Vec<CardField>>;

    /// Refuses, before anything is sent, values that creating or moving a card of this type would refuse.
    async fn accepts(
        &self,
        _board_id: &str,
        _card_type: &str,
        _values: &CardFieldValues,
    ) -> Result<()> {
        Ok(())
    }

    /// An error means that the card was not created, except for `Timeout` and `Network`: the answer may
    /// have been lost after it was, so the user has to look before trying again.
    async fn create(&self, board_id: &str, card: &NewCard) -> Result<CreateResult>;

    /// People who can receive a card of the board.
    async fn people(&self, board_id: &str, text: &str) -> Result<Vec<BoardUser>>;

    async fn labels(&self, board_id: &str, text: &str) -> Result<Vec<CardLabel>>;

    async fn priorities(&self, board_id: &str) -> Result<Vec<NamedItem>>;
}

pub fn capabilities(tool: BoardTool) -> BoardCapabilities {
    let label = BoardCapabilities {
        flag: FlagKind::Label,
        ..BoardCapabilities::default()
    };
    match tool {
        BoardTool::Jira => BoardCapabilities {
            flag: FlagKind::Native,
            sprints: true,
            lanes: false,
            card_types: true,
            priorities: true,
            subtasks: true,
            ..label
        },
        BoardTool::AzureDevops => BoardCapabilities {
            sprints: true,
            lanes: true,
            card_types: true,
            priorities: true,
            subtasks: true,
            ..label
        },
        BoardTool::Trello => BoardCapabilities {
            many_assignees: true,
            checklists: true,
            app_key: trello::app_key().map(str::to_owned),
            ..label
        },
    }
}
