//! Git accounts ready to use. They stay in memory and are forgotten when the vault locks.
use crate::observe::OpenHost;
use crate::resolve::secret;
use crate::state::{Connector, lock};
use portopus_core::forge::ForgeAccount;
use portopus_core::model::EntityKind;
use portopus_core::ssh::SshChannels;
use portopus_core::{Error, ErrorCode, Result, Secret};
use portopus_forge::{AccountConfig, Forge, NewToken, TokenHome, connect};
use portopus_store::Store;
use portopus_sync::SyncEngine;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

/// What is ready, and how many times it was forgotten: preparing an account waits for the vault, which
/// can change meanwhile.
#[derive(Default)]
struct Ready {
    accounts: HashMap<String, Arc<dyn Forge>>,
    generation: u64,
}

impl Ready {
    fn forget(&mut self) {
        self.accounts.clear();
        self.generation += 1;
    }

    /// `false` when it was prepared from what is no longer valid.
    fn keep(&mut self, generation: u64, id: &str, account: &Arc<dyn Forge>) -> bool {
        let valid = self.generation == generation;
        if valid {
            self.accounts.insert(id.to_owned(), account.clone());
        }
        valid
    }
}

pub struct Forges {
    connector: Arc<Connector>,
    ready: Mutex<Ready>,
}

impl Forges {
    pub fn new(connector: Arc<Connector>) -> Self {
        Self {
            connector,
            ready: Mutex::default(),
        }
    }

    /// Records changed here or by the sync: a token may have been replaced.
    pub fn changed(&self, kind: EntityKind) {
        if matches!(
            kind,
            EntityKind::ForgeAccount | EntityKind::Secret | EntityKind::Host
        ) {
            self.forget_all();
        }
    }

    pub fn forget_all(&self) {
        lock(&self.ready).forget();
    }

    /// Account being edited, or saved. `typed` replaces the saved token.
    pub async fn build(
        &self,
        account: ForgeAccount,
        typed: Option<Secret>,
    ) -> Result<Arc<dyn Forge>> {
        let token = match typed {
            Some(typed) => Some(typed),
            None => secret(&self.connector.store, account.secret_id.as_deref()).await?,
        };
        let channels = account.host_id.clone().map(|host_id| {
            Arc::new(OpenHost {
                connector: self.connector.clone(),
                host_id,
            }) as Arc<dyn SshChannels>
        });
        connect(AccountConfig {
            account,
            token,
            channels,
        })
    }

    pub async fn open_host(
        &self,
        account: &ForgeAccount,
        cancel: &CancellationToken,
    ) -> Result<()> {
        match &account.host_id {
            Some(host) => self.connector.open(host, cancel).await.map(drop),
            None => Ok(()),
        }
    }

    /// With `open`, connects to the SSH host if needed, which may ask the user something.
    pub async fn account(
        &self,
        id: &str,
        open: bool,
        cancel: &CancellationToken,
    ) -> Result<Arc<dyn Forge>> {
        if open {
            let saved = self.connector.store.get(id).await?;
            self.open_host(&saved, cancel).await?;
        }
        loop {
            let generation = lock(&self.ready).generation;
            // Also refuses with the vault locked.
            let saved: ForgeAccount = self.connector.store.get(id).await?;
            if let Some(ready) = lock(&self.ready).accounts.get(id) {
                return Ok(ready.clone());
            }
            let ready = self.build(saved, None).await?;
            if lock(&self.ready).keep(generation, id, &ready) {
                return Ok(ready);
            }
        }
    }
}

/// The token of a saved account.
pub struct SavedToken<'a> {
    pub forges: &'a Forges,
    pub sync: &'a SyncEngine,
    pub store: &'a Store,
    pub account_id: String,
}

#[async_trait::async_trait]
impl TokenHome for SavedToken<'_> {
    async fn syncs(&self) -> Result<bool> {
        Ok(self.sync.is_configured().await? && self.store.include_secrets().await?)
    }

    async fn sync(&self) -> Result<()> {
        self.sync
            .sync_once(&CancellationToken::new())
            .await
            .map(drop)
    }

    async fn token(&self) -> Result<Secret> {
        let account: ForgeAccount = self.store.get(&self.account_id).await?;
        secret(self.store, account.secret_id.as_deref())
            .await?
            .ok_or_else(|| Error::new(ErrorCode::AuthFailed, "the account has no token"))
    }

    async fn open(&self) -> Result<Arc<dyn Forge>> {
        // What is in memory may have the token from before the sync.
        self.forges.forget_all();
        self.forges
            .account(&self.account_id, true, &CancellationToken::new())
            .await
    }

    async fn keep(&self, new: &NewToken) -> Result<()> {
        let mut account: ForgeAccount = self.store.get(&self.account_id).await?;
        let id = self
            .store
            .secret_set(account.secret_id.as_deref(), &new.token)
            .await?;
        self.forges.forget_all();
        account.secret_id = Some(id);
        account.token_expires_on = new.expires_on.clone();
        self.store.save(&account).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portopus_core::sync::SyncProviderConfig;
    use portopus_sync::{ProviderFactory, SyncOptions, SyncProvider};

    struct NoProvider;

    #[async_trait::async_trait]
    impl ProviderFactory for NoProvider {
        async fn open(&self, _: &SyncProviderConfig) -> Result<Arc<dyn SyncProvider>> {
            Err(Error::new(ErrorCode::Unsupported, "no provider"))
        }
    }

    #[tokio::test]
    async fn a_new_token_takes_the_place_of_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("test.db")).await.unwrap();
        let password = Secret::new("a long password");
        store.create_vault(password).await.unwrap();
        let secret_id = store.secret_set(None, &Secret::new("old")).await.unwrap();
        let account = ForgeAccount {
            name: "Work".into(),
            url: "https://git.example.com".into(),
            secret_id: Some(secret_id.clone()),
            token_expires_on: Some("2027-01-01".into()),
            ..ForgeAccount::default()
        };
        let account = store.save(&account).await.unwrap();
        let connector = Connector::new(Arc::new(|_, _| Ok(())), store.clone());
        let forges = Forges::new(Arc::new(connector));
        let options = SyncOptions::new("test", "test");
        let sync = SyncEngine::new(store.clone(), Arc::new(NoProvider), options);
        let home = SavedToken {
            forges: &forges,
            sync: &sync,
            store: &store,
            account_id: account.id.clone(),
        };

        let cancel = CancellationToken::new();
        let before = forges.account(&account.id, false, &cancel).await.unwrap();
        let again = forges.account(&account.id, false, &cancel).await.unwrap();
        assert!(Arc::ptr_eq(&before, &again));
        let generation = lock(&forges.ready).generation;

        let new = NewToken {
            token: Secret::new("new"),
            expires_on: Some("2027-12-01".into()),
        };
        home.keep(&new).await.unwrap();
        assert_eq!(home.token().await.unwrap().expose(), "new");
        let saved: ForgeAccount = store.get(&account.id).await.unwrap();
        let expected = ForgeAccount {
            token_expires_on: new.expires_on,
            ..account.clone()
        };
        assert_eq!(saved, expected);

        // Whoever was still preparing the account with the old token cannot leave it here.
        assert!(!lock(&forges.ready).keep(generation, &account.id, &before));
        let after = forges.account(&account.id, false, &cancel).await.unwrap();
        assert!(!Arc::ptr_eq(&before, &after));
    }
}
