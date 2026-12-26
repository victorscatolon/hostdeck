use hostdeck_core::Result;
use hostdeck_core::forge::ForgeAccount;
use hostdeck_core::model::EntityKind;

use crate::Store;

impl Store {
    /// Deletes the account with its token.
    pub(crate) async fn delete_forge_account(&self, id: &str) -> Result<()> {
        let account: ForgeAccount = self.get(id).await?;
        let token = account.secret_id.map(|s| (EntityKind::Secret, s));
        self.delete_with(EntityKind::ForgeAccount, id, token.into_iter().collect())
            .await
    }
}
