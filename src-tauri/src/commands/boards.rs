//! Reading can be cancelled. Writing cannot: the server may have already done it.
use super::App;
use hostdeck_boards::{MAX_FILE, NewFile, capabilities};
use hostdeck_core::boards::*;
use hostdeck_core::{Error, Result, Secret};
use std::collections::BTreeMap;
use std::path::Path;
use tauri::ipc::Response;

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
    change: CardChange,
) -> Result<CardSummary> {
    let account = app.boards.account(&account_id).await?;
    account.edit(&board_id, &card_id, &change).await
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
pub async fn board_checklist(
    app: App<'_>,
    account_id: String,
    card_id: String,
    change: ChecklistChange,
) -> Result<Vec<Checklist>> {
    let account = app.boards.account(&account_id).await?;
    account.checklist(&card_id, &change).await
}

#[tauri::command]
pub async fn board_child_add(
    app: App<'_>,
    account_id: String,
    board_id: String,
    card_id: String,
    title: String,
) -> Result<CardChild> {
    let title = title.trim();
    if title.is_empty() {
        return Err(Error::invalid("the card has no title"));
    }
    let account = app.boards.account(&account_id).await?;
    account.add_child(&board_id, &card_id, title).await
}

#[tauri::command]
pub async fn board_history(
    app: App<'_>,
    account_id: String,
    board_id: String,
    card_id: String,
    op_id: String,
) -> Result<CardHistory> {
    read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .history(&board_id, &card_id)
            .await
    })
    .await
}

/// Sends a file of the disk.
#[tauri::command]
pub async fn board_attach(
    app: App<'_>,
    account_id: String,
    board_id: String,
    card_id: String,
    path: String,
) -> Result<CardAttachment> {
    let account = app.boards.account(&account_id).await?;
    let path = Path::new(&path);
    let name = path
        .file_name()
        .ok_or_else(|| Error::invalid("the path is not of a file"))?
        .to_string_lossy();
    let info = tokio::fs::metadata(path).await?;
    if !info.is_file() || info.len() > MAX_FILE as u64 {
        return Err(Error::invalid(format!(
            "only files up to {} MB can be attached",
            MAX_FILE / 1024 / 1024
        )));
    }
    let bytes = tokio::fs::read(path).await?;
    let file = NewFile {
        name: &name,
        mime: hostdeck_boards::mime(&name),
        bytes: &bytes,
    };
    account.attach(&board_id, &card_id, file).await
}

#[tauri::command]
pub async fn board_attachment_read(
    app: App<'_>,
    account_id: String,
    board_id: String,
    card_id: String,
    attachment_id: String,
    op_id: String,
) -> Result<Response> {
    let bytes = read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .attachment(&board_id, &card_id, &attachment_id)
            .await
    })
    .await?;
    Ok(Response::new(bytes))
}

/// Writes the file where the user chose.
#[tauri::command]
pub async fn board_attachment_save(
    app: App<'_>,
    account_id: String,
    board_id: String,
    card_id: String,
    attachment_id: String,
    path: String,
) -> Result<()> {
    let account = app.boards.account(&account_id).await?;
    let bytes = account
        .attachment(&board_id, &card_id, &attachment_id)
        .await?;
    Ok(tokio::fs::write(path, bytes).await?)
}

/// Cards of the owner of the account and what others did in them since `mark`.
#[tauri::command]
pub async fn board_inbox(
    app: App<'_>,
    account_id: String,
    mark: Option<InboxMark>,
    op_id: String,
) -> Result<BoardInbox> {
    read(&app, &op_id, async {
        let account = app.boards.account(&account_id).await?;
        hostdeck_boards::news::inbox(&*account, mark).await
    })
    .await
}

#[tauri::command]
pub async fn board_find(
    app: App<'_>,
    account_id: String,
    text: String,
    op_id: String,
) -> Result<Vec<FoundCard>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    read(&app, &op_id, async {
        app.boards.account(&account_id).await?.find(text).await
    })
    .await
}

/// A board where a card found by itself can be opened.
#[tauri::command]
pub async fn board_locate(
    app: App<'_>,
    account_id: String,
    card_id: String,
    preferred: Vec<String>,
    op_id: String,
) -> Result<String> {
    read(&app, &op_id, async {
        app.boards
            .account(&account_id)
            .await?
            .locate(&card_id, &preferred)
            .await
    })
    .await
}

#[tauri::command]
pub async fn board_branch(app: App<'_>, folder: String, name: String) -> Result<BranchStart> {
    app.require_unlocked()?;
    hostdeck_boards::branch::start(Path::new(&folder), &name).await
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
