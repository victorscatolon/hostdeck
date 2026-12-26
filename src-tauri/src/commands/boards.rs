//! Reading can be cancelled. Writing cannot: the server may have already done it.
use super::App;
use hostdeck_boards::capabilities;
use hostdeck_core::boards::*;
use hostdeck_core::{Error, Result, Secret};
use std::collections::BTreeMap;

async fn read<T>(app: &App<'_>, op_id: &str, work: impl Future<Output = Result<T>>) -> Result<T> {
    let op = app.begin(op_id);
    tokio::select! {
        biased;
        () = op.cancel.cancelled() => Err(Error::cancelled()),
        result = work => result,
    }
}

#[tauri::command]
pub fn board_capabilities() -> BTreeMap<BoardTool, BoardCapabilities> {
    BoardTool::ALL.map(|t| (t, capabilities(t))).into()
}

/// `account` may not have been saved yet; `secret` replaces the saved token.
#[tauri::command]
pub async fn board_test(
    app: App<'_>,
    account: BoardAccount,
    secret: Option<Secret>,
    op_id: String,
) -> Result<BoardUser> {
    app.require_unlocked()?;
    read(&app, &op_id, async {
        app.boards.build(account, secret).await?.me().await
    })
    .await
}

#[tauri::command]
pub async fn board_list(app: App<'_>, account_id: String, op_id: String) -> Result<Vec<BoardInfo>> {
    read(&app, &op_id, async {
        app.boards.account(&account_id).await?.boards().await
    })
    .await
}

#[tauri::command]
pub async fn board_open(
    app: App<'_>,
    account_id: String,
    board_id: String,
    op_id: String,
) -> Result<Board> {
    read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .board(&board_id)
            .await
    })
    .await
}

#[tauri::command]
pub async fn board_cards(
    app: App<'_>,
    account_id: String,
    board_id: String,
    scope: CardScope,
    op_id: String,
) -> Result<CardPage> {
    read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .cards(&board_id, &scope)
            .await
    })
    .await
}

#[tauri::command]
pub async fn board_card(
    app: App<'_>,
    account_id: String,
    board_id: String,
    card_id: String,
    op_id: String,
) -> Result<Card> {
    read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .card(&board_id, &card_id)
            .await
    })
    .await
}

#[tauri::command]
pub async fn board_move_plan(
    app: App<'_>,
    account_id: String,
    board_id: String,
    request: MoveRequest,
    op_id: String,
) -> Result<MovePlan> {
    read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .plan(&board_id, &request)
            .await
    })
    .await
}

#[tauri::command]
pub async fn board_move(
    app: App<'_>,
    account_id: String,
    board_id: String,
    request: MoveRequest,
) -> Result<MoveResult> {
    let account = app.boards.account(&account_id).await?;
    account.move_card(&board_id, &request).await
}

#[tauri::command]
pub async fn board_card_edit(
    app: App<'_>,
    account_id: String,
    board_id: String,
    card_id: String,
    revision: Option<String>,
    change: CardChange,
) -> Result<CardSummary> {
    let account = app.boards.account(&account_id).await?;
    account
        .edit(&board_id, &card_id, revision.as_deref(), &change)
        .await
}

#[tauri::command]
pub async fn board_comment(
    app: App<'_>,
    account_id: String,
    card_id: String,
    markdown: String,
) -> Result<CardComment> {
    if markdown.trim().is_empty() {
        return Err(Error::invalid("the comment is empty"));
    }
    let account = app.boards.account(&account_id).await?;
    account.comment(&card_id, &markdown).await
}

#[tauri::command]
pub async fn board_card_types(
    app: App<'_>,
    account_id: String,
    board_id: String,
    op_id: String,
) -> Result<Vec<CardTypeInfo>> {
    read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .card_types(&board_id)
            .await
    })
    .await
}

#[tauri::command]
pub async fn board_new_card_fields(
    app: App<'_>,
    account_id: String,
    project_id: String,
    type_id: String,
    op_id: String,
) -> Result<Vec<CardField>> {
    read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .new_card_fields(&project_id, &type_id)
            .await
    })
    .await
}

#[tauri::command]
pub async fn board_card_create(
    app: App<'_>,
    account_id: String,
    board_id: String,
    card: NewCard,
) -> Result<CreateResult> {
    if card.title.trim().is_empty() {
        return Err(Error::invalid("the card has no title"));
    }
    let account = app.boards.account(&account_id).await?;
    account.create(&board_id, &card).await
}

#[tauri::command]
pub async fn board_people(
    app: App<'_>,
    account_id: String,
    board_id: String,
    text: String,
    op_id: String,
) -> Result<Vec<BoardUser>> {
    read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .people(&board_id, &text)
            .await
    })
    .await
}

#[tauri::command]
pub async fn board_labels(
    app: App<'_>,
    account_id: String,
    board_id: String,
    text: String,
    op_id: String,
) -> Result<Vec<CardLabel>> {
    read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .labels(&board_id, &text)
            .await
    })
    .await
}

#[tauri::command]
pub async fn board_priorities(
    app: App<'_>,
    account_id: String,
    board_id: String,
    op_id: String,
) -> Result<Vec<NamedItem>> {
    read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .priorities(&board_id)
            .await
    })
    .await
}
