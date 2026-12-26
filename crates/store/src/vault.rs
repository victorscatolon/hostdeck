use portopus_core::model::{VaultState, VaultStatus};
use portopus_core::{Error, ErrorCode, Result, Secret};
use portopus_vault::{KdfParams, PasswordSlot, SymmetricKey, Vault, VaultHeader, keychain};
use sqlx::Row;
use std::sync::{Arc, PoisonError};

use crate::{Store, StoreEvent, db};

/// Argon2 and the keychain block: they run outside the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| Error::internal("background task failed"))?
}

impl Store {
    pub async fn vault_status(&self) -> Result<VaultStatus> {
        let header = self.read_header().await?;
        let state = match &header {
            None => VaultState::Missing,
            Some(_) if self.is_unlocked() => VaultState::Unlocked,
            Some(_) => VaultState::Locked,
        };
        Ok(VaultStatus {
            state,
            keychain_available: blocking(|| Ok(keychain::available())).await?,
            keychain_enabled: header.is_some_and(|h| h.keychain_enabled()),
        })
    }

    pub fn is_unlocked(&self) -> bool {
        self.unlocked().is_ok()
    }

    /// Creates the vault, already open, and returns the recovery kit, which cannot be obtained
    /// again.
    pub async fn create_vault(&self, password: Secret) -> Result<Secret> {
        self.create_vault_with(password, KdfParams::default()).await
    }

    pub async fn create_vault_with(&self, password: Secret, kdf: KdfParams) -> Result<Secret> {
        let _guard = self.0.write.lock().await;
        if self.read_header().await?.is_some() {
            return Err(Error::new(ErrorCode::VaultExists, "vault already exists"));
        }
        let (vault, kit) = blocking(move || Vault::create(&password, kdf)).await?;
        self.install(vault).await?;
        Ok(kit)
    }

    pub async fn unlock(&self, password: Secret) -> Result<()> {
        let header = self.require_header().await?;
        let vault = blocking(move || header.unlock(&password)).await?;
        self.set_vault(Some(vault));
        Ok(())
    }

    pub async fn unlock_with_keychain(&self) -> Result<()> {
        let header = self.require_header().await?;
        let vault = blocking(move || {
            let key = keychain::load(header.id())?;
            header.unlock_with_device_key(&key)
        })
        .await?;
        self.set_vault(Some(vault));
        Ok(())
    }

    /// Opens with the kit, sets the new password and returns the new kit; the previous one is no
    /// longer valid.
    pub async fn recover(&self, kit: Secret, new_password: Secret) -> Result<Secret> {
        let _guard = self.0.write.lock().await;
        let header = self.require_header().await?;
        let (vault, kit) = blocking(move || header.recover(&kit, &new_password)).await?;
        self.install(vault).await?;
        self.emit(StoreEvent::Outbox);
        Ok(kit)
    }

    /// Discards the key from memory.
    pub fn lock(&self) {
        if self.is_unlocked() {
            self.set_vault(None);
        }
    }

    pub async fn change_password(&self, current: Secret, new: Secret) -> Result<()> {
        let _guard = self.0.write.lock().await;
        let mut vault = (*self.unlocked()?).clone();
        let vault = blocking(move || {
            vault.change_password(&current, &new)?;
            Ok(vault)
        })
        .await?;
        self.install(vault).await?;
        // The sync republishes the password envelope.
        self.emit(StoreEvent::Outbox);
        Ok(())
    }

    /// `WrongPassword` if it is not the current master password.
    pub async fn verify_password(&self, password: Secret) -> Result<()> {
        let header = self.require_header().await?;
        blocking(move || header.unlock(&password).map(drop)).await
    }

    /// Turns unlocking through the system keychain on or off.
    pub async fn set_keychain(&self, enabled: bool) -> Result<()> {
        let _guard = self.0.write.lock().await;
        let mut vault = (*self.unlocked()?).clone();
        let id = vault.header().id().to_owned();
        if enabled {
            let vault = blocking(move || {
                let key = vault.enable_device_key()?;
                keychain::save(&id, &key)?;
                Ok(vault)
            })
            .await?;
            self.install(vault).await
        } else {
            // The header first: without it, a key left in the keychain opens nothing.
            vault.disable_device_key();
            self.install(vault).await?;
            blocking(move || keychain::delete(&id)).await
        }
    }

    /// Publishable envelope of the master password and the key it protects (see the `sync` crate).
    pub fn share_envelope(&self) -> Result<(PasswordSlot, SymmetricKey)> {
        let vault = self.unlocked()?;
        Ok((vault.header().share_slot(), vault.share_key()?))
    }

    async fn install(&self, vault: Vault) -> Result<()> {
        sqlx::query("INSERT OR REPLACE INTO meta (key, value) VALUES ('vault_header', ?)")
            .bind(vault.header().to_bytes()?)
            .execute(&self.0.pool)
            .await
            .map_err(db)?;
        self.set_vault(Some(vault));
        Ok(())
    }

    fn set_vault(&self, vault: Option<Vault>) {
        let state = if vault.is_some() {
            VaultState::Unlocked
        } else {
            VaultState::Locked
        };
        *self.0.vault.write().unwrap_or_else(PoisonError::into_inner) = vault.map(Arc::new);
        self.emit(StoreEvent::Vault(state));
    }

    async fn read_header(&self) -> Result<Option<VaultHeader>> {
        sqlx::query("SELECT value FROM meta WHERE key = 'vault_header'")
            .fetch_optional(&self.0.pool)
            .await
            .map_err(db)?
            .map(|row| VaultHeader::from_bytes(row.try_get(0).map_err(db)?))
            .transpose()
    }

    async fn require_header(&self) -> Result<VaultHeader> {
        self.read_header()
            .await?
            .ok_or_else(|| Error::new(ErrorCode::VaultMissing, "vault has not been created"))
    }
}
