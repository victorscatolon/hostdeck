//! Git accounts ready to use. They stay in memory and are forgotten when the vault locks.
use crate::observe::OpenHost;
use crate::resolve::secret;
use crate::state::{Connector, lock};
use hostdeck_core::forge::ForgeAccount;
use hostdeck_core::model::EntityKind;
use hostdeck_core::ssh::SshChannels;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_forge::{AccountConfig, Forge, NewToken, TokenHome, connect};
use hostdeck_store::Store;
use hostdeck_sync::SyncEngine;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

pub struct Forges {
    connector: Arc<Connector>,
    accounts: Mutex<HashMap<String, Arc<dyn Forge>>>,
}

impl Forges {
    pub fn new(connector: Arc<Connector>) -> Self {
        Self {
            connector,
            accounts: Mutex::default(),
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
        lock(&self.accounts).clear();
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
        let saved: ForgeAccount = self.connector.store.get(id).await?;
        if open {
            self.open_host(&saved, cancel).await?;
        }
        if let Some(ready) = lock(&self.accounts).get(id) {
            return Ok(ready.clone());
        }
        let ready = self.build(saved, None).await?;
        lock(&self.accounts).insert(id.to_owned(), ready.clone());
        Ok(ready)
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

    async fn keep(&self, new: NewToken) -> Result<()> {
        let mut account: ForgeAccount = self.store.get(&self.account_id).await?;
        let id = self
            .store
            .secret_set(account.secret_id.as_deref(), &new.token)
            .await?;
        self.forges.forget_all();
        account.secret_id = Some(id);
        account.token_expires_on = new.expires_on;
        self.store.save(&account).await.map(drop)
    }
}
