use hostdeck_core::Result;
use hostdeck_core::boards::{BoardAccount, BoardLink};
use hostdeck_core::model::EntityKind;

use crate::Store;

impl Store {
    /// Deletes the account with its token and the boards kept from it.
    pub(crate) async fn delete_board_account(&self, id: &str) -> Result<()> {
        let account: BoardAccount = self.get(id).await?;
        let links = self.list::<BoardLink>().await?;
        let related = links
            .into_iter()
            .filter(|l| l.account_id == id)
            .map(|l| (EntityKind::BoardLink, l.id))
            .chain(account.secret_id.map(|s| (EntityKind::Secret, s)))
            .collect();
        self.delete_with(EntityKind::BoardAccount, id, related)
            .await
    }
}
