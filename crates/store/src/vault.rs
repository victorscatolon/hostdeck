use hostdeck_core::model::{VaultState, VaultStatus};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_vault::{KdfParams, PasswordSlot, SymmetricKey, Vault, VaultHeader, keychain};
use sqlx::Row;
use std::sync::{Arc, PoisonError};

use crate::{Store, StoreEvent, db};

/// Argon2 e chaveiro bloqueiam: rodam fora das threads assíncronas.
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

    /// Cria o cofre, já aberto, e devolve o kit de recuperação, que não pode ser obtido de novo.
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

    /// Abre com o kit, define a nova senha e devolve o novo kit; o anterior deixa de valer.
    pub async fn recover(&self, kit: Secret, new_password: Secret) -> Result<Secret> {
        let _guard = self.0.write.lock().await;
        let header = self.require_header().await?;
        let (vault, kit) = blocking(move || header.recover(&kit, &new_password)).await?;
        self.install(vault).await?;
        self.emit(StoreEvent::Outbox);
        Ok(kit)
    }

    /// Descarta a chave da memória.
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
        // O sync republica o envelope da senha.
        self.emit(StoreEvent::Outbox);
        Ok(())
    }

    /// `WrongPassword` se não for a senha mestra atual.
    pub async fn verify_password(&self, password: Secret) -> Result<()> {
        let header = self.require_header().await?;
        blocking(move || header.unlock(&password).map(drop)).await
    }

    /// Liga ou desliga o desbloqueio pelo chaveiro do sistema.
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
            // O cabeçalho primeiro: sem ele a chave que sobrar no chaveiro não abre nada.
            vault.disable_device_key();
            self.install(vault).await?;
            blocking(move || keychain::delete(&id)).await
        }
    }

    /// Envelope publicável da senha mestra e a chave que ele protege (veja o crate `sync`).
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
