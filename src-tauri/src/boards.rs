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

/// What was built, and how many times it was forgotten: building waits for the vault, which can change meanwhile.
struct Ready<T> {
    items: HashMap<String, T>,
    generation: u64,
}

impl<T> Default for Ready<T> {
    fn default() -> Self {
        Self {
            items: HashMap::new(),
            generation: 0,
        }
    }
}

impl<T: Clone> Ready<T> {
    fn forget(&mut self) {
        self.items.clear();
        self.generation += 1;
    }

    /// `false` when it was built from what is no longer valid.
    fn keep(&mut self, generation: u64, id: &str, item: &T) -> bool {
        let valid = self.generation == generation;
        if valid {
            self.items.insert(id.to_owned(), item.clone());
        }
        valid
    }
}

pub struct Boards {
    store: Store,
    ready: Mutex<Ready<Arc<dyn BoardProvider>>>,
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
        lock(&self.ready).forget();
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
        // The label is for the whole team, but whoever creates it chooses the language.
        let portuguese = self.store.preferences().await?.locale.starts_with("pt");
        connect(AccountConfig {
            account,
            token,
            blocked_label: if portuguese { "Bloqueado" } else { "Blocked" }.into(),
        })
    }

    pub async fn account(&self, id: &str) -> Result<Arc<dyn BoardProvider>> {
        loop {
            let generation = lock(&self.ready).generation;
            // Also refuses with the vault locked.
            let saved: BoardAccount = self.store.get(id).await?;
            if let Some(ready) = lock(&self.ready).items.get(id) {
                return Ok(ready.clone());
            }
            let ready = self.build(saved, None).await?;
            if lock(&self.ready).keep(generation, id, &ready) {
                return Ok(ready);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_keep_what_was_built_before_forgetting() {
        let mut ready = Ready::default();
        let before = ready.generation;
        ready.forget();
        assert!(!ready.keep(before, "a", &1));
        assert!(ready.items.is_empty());
        assert!(ready.keep(ready.generation, "a", &2));
        assert_eq!(ready.items.get("a"), Some(&2));
        ready.forget();
        assert!(ready.items.is_empty());
    }
}
