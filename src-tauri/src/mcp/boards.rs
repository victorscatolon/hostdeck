//! Boards of Jira, Azure DevOps and Trello, one saved board at a time.
use super::call::Call;
use super::{Inner, parse, text};
use hostdeck_boards::agent::*;
use hostdeck_core::boards::{BoardAccount, BoardLink};
use hostdeck_core::mcp::*;
use hostdeck_core::{Error, Result};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Which {
    board: String,
    #[serde(default)]
    card: String,
}

impl Inner {
    async fn board(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        wanted: &str,
        need: McpAccess,
    ) -> Result<(BoardLink, BoardAccount)> {
        let link = self.board_link(call, config, wanted, need).await?;
        let account = self.parts.store.get(&link.account_id).await?;
        Ok((link, account))
    }

    pub async fn read_board_tool(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        tool: &str,
        a: Value,
    ) -> Result<String> {
        let which: Which = parse(a.clone())?;
        let (link, account) = self
            .board(call, config, &which.board, McpAccess::Read)
            .await?;
        call.detail(&which.card);
        let provider = self.parts.boards.account(&account.id).await?;
        let desk = Desk {
            provider: &*provider,
            tool: account.tool,
            link: &link,
        };
        text(&match tool {
            "read_card" => desk.read_card(&which.card).await?,
            _ => desk.read_board(&parse(a)?).await?,
        })
    }

    pub async fn change_board_tool(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        tool: &str,
        a: Value,
    ) -> Result<String> {
        let which: Which = parse(a.clone())?;
        let (link, account) = self
            .board(call, config, &which.board, McpAccess::Write)
            .await?;
        let provider = self.parts.boards.account(&account.id).await?;
        let desk = Desk {
            provider: &*provider,
            tool: account.tool,
            link: &link,
        };
        let prepared = match tool {
            "create_card" => desk.create(&parse(a)?).await?,
            "move_card" => desk.change_place(&parse(a)?).await?,
            "edit_card" => desk.edit(&parse(a)?).await?,
            "comment_card" => desk.comment(&parse(a)?).await?,
            _ => return Err(Error::not_found(format!("tool {tool}"))),
        };
        call.detail(&prepared.detail);
        call.approve(config, McpArea::Boards, &link.id, &prepared.detail, false)
            .await?;
        text(&desk.run(prepared).await?)
    }
}
