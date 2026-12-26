//! Git accounts ready to use. They stay in memory and are forgotten when the vault locks.
use crate::observe::OpenHost;
use crate::resolve::secret;
use crate::state::{Connector, lock};
use hostdeck_core::forge::ForgeAccount;
use hostdeck_core::model::EntityKind;
use hostdeck_core::ssh::SshChannels;
use hostdeck_core::{Result, Secret};
use hostdeck_forge::{AccountConfig, Forge, connect};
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
