//! Accounts of boards ready to use. Only in memory, and forgotten when the vault locks.
use crate::resolve::secret;
use crate::state::lock;
use hostdeck_boards::{AccountConfig, BoardProvider, connect};
use hostdeck_core::boards::BoardAccount;
use hostdeck_core::model::EntityKind;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_store::Store;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub struct Boards {
    store: Store,
    ready: Mutex<HashMap<String, Arc<dyn BoardProvider>>>,
}

impl Boards {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            ready: Mutex::default(),
        }
    }

    /// Records changed here or by the sync.
    pub fn changed(&self, kind: EntityKind) {
        if matches!(kind, EntityKind::BoardAccount | EntityKind::Secret) {
            self.forget_all();
        }
    }

    pub fn forget_all(&self) {
        lock(&self.ready).clear();
    }

    /// Connector of an account being edited, or saved. `typed` replaces the saved token.
    pub async fn build(
        &self,
        account: BoardAccount,
        typed: Option<Secret>,
    ) -> Result<Arc<dyn BoardProvider>> {
        let token = match typed {
            Some(typed) => Some(typed),
            None => secret(&self.store, account.secret_id.as_deref()).await?,
        };
        let token =
            token.ok_or_else(|| Error::new(ErrorCode::AuthFailed, "the account has no token"))?;
        connect(AccountConfig { account, token })
    }

    pub async fn account(&self, id: &str) -> Result<Arc<dyn BoardProvider>> {
        // Also refuses with the vault locked.
        let saved: BoardAccount = self.store.get(id).await?;
        if let Some(ready) = lock(&self.ready).get(id) {
            return Ok(ready.clone());
        }
        let ready = self.build(saved, None).await?;
        lock(&self.ready).insert(id.to_owned(), ready.clone());
        Ok(ready)
    }
}
