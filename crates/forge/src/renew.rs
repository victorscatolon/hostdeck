//! Replacing the token of an account without losing it. GitLab revokes the old token as soon as it is
//! replaced, and revokes the new one too if someone tries to replace with the old one.
use crate::service::{Forge, NewToken};
use async_trait::async_trait;
use portopus_core::{Error, Result, Secret};
use std::sync::Arc;

/// Where the token of the account lives.
#[async_trait]
pub trait TokenHome: Send + Sync {
    /// The sync is on, and carries the secrets.
    async fn syncs(&self) -> Result<bool>;
    async fn sync(&self) -> Result<()>;
    async fn token(&self) -> Result<Secret>;
    /// The account, with the token saved now.
    async fn open(&self) -> Result<Arc<dyn Forge>>;
    /// May be called again with the same token when it fails.
    async fn keep(&self, new: &NewToken) -> Result<()>;
}

/// In the `detail` of the error when the old token no longer exists and the new one was lost.
const NOT_SAVED: &str = "tokenNotSaved";

/// Tells whether the other devices can get the new token. Never drop this future: the old token is
/// revoked before the new one arrives.
pub async fn renew(home: &dyn TokenHome, expires_on: &str) -> Result<bool> {
    let syncs = home.syncs().await?;
    if syncs {
        let before = home.token().await?;
        // Without knowing what the others did, nothing is replaced.
        home.sync().await?;
        if home.token().await?.expose() != before.expose() {
            // Another device has just replaced it.
            return Ok(true);
        }
    }
    let account = home.open().await?;
    // A refused token stops here, before it can revoke the one that took its place.
    account.username().await?;
    let new = account.renew_token(expires_on).await?;
    if home.keep(&new).await.is_err() {
        // The old one is already revoked: there is nothing to go back to.
        home.keep(&new).await.map_err(|e| {
            let message = format!("the new token could not be saved ({:?})", e.code);
            Error::internal(message).with_detail(NOT_SAVED)
        })?;
    }
    Ok(syncs && home.sync().await.is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AccountConfig, connect};
    use portopus_client::testing::Server;
    use portopus_core::ErrorCode;
    use portopus_core::forge::ForgeAccount;
    use std::sync::Mutex;

    /// One of the computers of the user.
    struct Device {
        server: String,
        token: Mutex<String>,
        /// What the sync has, shared by the computers. `None`: no connection.
        cloud: Option<Arc<Mutex<String>>>,
        syncs: bool,
        /// Has something to send.
        changed: Mutex<bool>,
        /// Times that saving still fails.
        failures: Mutex<usize>,
    }

    impl Device {
        fn new(server: &Server, cloud: Option<&Arc<Mutex<String>>>) -> Self {
            Self {
                server: server.url(),
                token: Mutex::new("old".into()),
                cloud: cloud.cloned(),
                syncs: true,
                changed: Mutex::new(false),
                failures: Mutex::new(0),
            }
        }
        fn has(&self) -> String {
            self.token.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl TokenHome for Device {
        async fn syncs(&self) -> Result<bool> {
            Ok(self.syncs)
        }
        async fn sync(&self) -> Result<()> {
            let cloud = self
                .cloud
                .as_ref()
                .ok_or_else(|| Error::new(ErrorCode::Network, "offline"))?;
            let mut cloud = cloud.lock().unwrap();
            if std::mem::take(&mut *self.changed.lock().unwrap()) {
                *cloud = self.has();
            } else {
                *self.token.lock().unwrap() = cloud.clone();
            }
            Ok(())
        }
        async fn token(&self) -> Result<Secret> {
            Ok(Secret::new(self.has()))
        }
        async fn open(&self) -> Result<Arc<dyn Forge>> {
            connect(AccountConfig {
                account: ForgeAccount {
                    url: self.server.clone(),
                    ..ForgeAccount::default()
                },
                token: Some(self.token().await?),
                channels: None,
            })
        }
        async fn keep(&self, new: &NewToken) -> Result<()> {
            let mut failures = self.failures.lock().unwrap();
            if *failures > 0 {
                *failures -= 1;
                return Err(Error::new(ErrorCode::Io, "disk full"));
            }
            *self.token.lock().unwrap() = new.token.expose().to_owned();
            *self.changed.lock().unwrap() = true;
            Ok(())
        }
    }

    const ROTATE: &str = "POST /api/v4/personal_access_tokens/self/rotate";

    async fn gitlab(user: u16) -> Server {
        Server::start([
            ("GET /api/v4/user", user, r#"{"username": "ana"}"#),
            (ROTATE, 200, r#"{"token": "new"}"#),
        ])
        .await
    }

    fn replaced(server: &Server) -> usize {
        let requests = server.requests();
        requests.iter().filter(|r| r.method == "POST").count()
    }

    #[tokio::test]
    async fn the_second_computer_takes_the_token_of_the_first() {
        let server = gitlab(200).await;
        let cloud = Arc::new(Mutex::new("old".to_owned()));
        let (first, second) = (
            Device::new(&server, Some(&cloud)),
            Device::new(&server, Some(&cloud)),
        );
        assert!(renew(&first, "2027-12-01").await.unwrap());
        // It still had the old one: replacing with it would revoke the new one.
        assert_eq!(second.has(), "old");
        assert!(renew(&second, "2027-12-01").await.unwrap());
        assert_eq!((first.has(), second.has()), ("new".into(), "new".into()));
        assert_eq!(replaced(&server), 1);
    }

    #[tokio::test]
    async fn nothing_is_replaced_when_the_sync_does_not_answer() {
        let server = gitlab(200).await;
        let device = Device::new(&server, None);
        let error = renew(&device, "2027-12-01").await.unwrap_err();
        assert_eq!((error.code, replaced(&server)), (ErrorCode::Network, 0));
        assert_eq!(device.has(), "old");
    }

    #[tokio::test]
    async fn a_refused_token_never_replaces_itself() {
        let server = gitlab(401).await;
        let cloud = Arc::new(Mutex::new("old".to_owned()));
        let device = Device::new(&server, Some(&cloud));
        let error = renew(&device, "2027-12-01").await.unwrap_err();
        assert_eq!((error.code, replaced(&server)), (ErrorCode::AuthFailed, 0));
    }

    #[tokio::test]
    async fn without_the_sync_the_new_one_is_kept_only_here() {
        let server = gitlab(200).await;
        let mut device = Device::new(&server, None);
        device.syncs = false;
        assert!(!renew(&device, "2027-12-01").await.unwrap());
        assert_eq!(device.has(), "new");
    }

    #[tokio::test]
    async fn a_token_that_was_not_saved_is_tried_once_more() {
        let server = gitlab(200).await;
        let cloud = Arc::new(Mutex::new("old".to_owned()));
        let mut device = Device::new(&server, Some(&cloud));
        device.failures = Mutex::new(1);
        assert!(renew(&device, "2027-12-01").await.unwrap());
        assert_eq!((device.has(), replaced(&server)), ("new".into(), 1));

        device.failures = Mutex::new(usize::MAX);
        let error = renew(&device, "2027-12-01").await.unwrap_err();
        assert_eq!(error.detail.as_deref(), Some(NOT_SAVED));
        assert_eq!(error.message, "the new token could not be saved (Io)");
        // The server was not asked to replace it a second time because of the failure.
        assert_eq!(replaced(&server), 2);
    }
}
