//! System keychain. Without the `keychain` feature, the app may [`install`] its own, and until then
//! it is reported as unavailable.
use portopus_core::Result;

use crate::SymmetricKey;

#[cfg(feature = "keychain")]
const SERVICE: &str = "app.hostdeck.vault";

#[cfg(feature = "keychain")]
mod imp {
    use super::{Result, SERVICE, SymmetricKey};
    use keyring::v1::{Entry, Error as KeyringError};
    use portopus_core::{Error, ErrorCode};
    use zeroize::Zeroizing;

    fn fail(e: &KeyringError) -> Error {
        // The keyring error may carry the content read (BadEncoding); do not pass it on.
        match e {
            KeyringError::NoEntry => Error::not_found("keychain entry"),
            KeyringError::NoStorageAccess(_) => Error::new(
                ErrorCode::PermissionDenied,
                "system keychain is not accessible",
            ),
            _ => Error::new(ErrorCode::Unsupported, "system keychain failed"),
        }
    }

    pub fn available() -> bool {
        Entry::store_status().is_ok()
    }
    pub fn save(vault_id: &str, key: &SymmetricKey) -> Result<()> {
        Entry::new(SERVICE, vault_id)
            .and_then(|e| e.set_secret(key.expose()))
            .map_err(|e| fail(&e))
    }
    pub fn load(vault_id: &str) -> Result<SymmetricKey> {
        let bytes = Entry::new(SERVICE, vault_id)
            .and_then(|e| e.get_secret())
            .map(Zeroizing::new)
            .map_err(|e| fail(&e))?;
        SymmetricKey::from_slice(&bytes)
    }
    pub fn delete(vault_id: &str) -> Result<()> {
        match Entry::new(SERVICE, vault_id).and_then(|e| e.delete_credential()) {
            Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
            Err(e) => Err(fail(&e)),
        }
    }
}

#[cfg(not(feature = "keychain"))]
mod imp {
    use super::{Keychain, Result, SymmetricKey};
    use portopus_core::{Error, ErrorCode};
    use std::sync::OnceLock;

    static INSTALLED: OnceLock<Box<dyn Keychain>> = OnceLock::new();

    /// Only the first call counts.
    pub fn install(keychain: Box<dyn Keychain>) {
        let _ = INSTALLED.set(keychain);
    }

    fn installed() -> Result<&'static dyn Keychain> {
        INSTALLED.get().map(AsRef::as_ref).ok_or_else(unsupported)
    }

    fn unsupported() -> Error {
        Error::new(
            ErrorCode::Unsupported,
            "system keychain is not available in this build",
        )
    }
    pub fn available() -> bool {
        installed().is_ok_and(Keychain::available)
    }
    pub fn save(vault_id: &str, key: &SymmetricKey) -> Result<()> {
        installed()?.save(vault_id, key.expose())
    }
    pub fn load(vault_id: &str) -> Result<SymmetricKey> {
        SymmetricKey::from_slice(&installed()?.load(vault_id)?)
    }
    pub fn delete(vault_id: &str) -> Result<()> {
        installed().map_or(Ok(()), |k| k.delete(vault_id))
    }
}

#[cfg(not(feature = "keychain"))]
pub use imp::install;

/// Where a system without a library for it keeps the key of a vault. The calls may block.
#[cfg(not(feature = "keychain"))]
pub trait Keychain: Send + Sync {
    fn available(&self) -> bool;
    fn save(&self, vault_id: &str, key: &[u8]) -> Result<()>;
    fn load(&self, vault_id: &str) -> Result<zeroize::Zeroizing<Vec<u8>>>;
    /// A key that is not there is not an error.
    fn delete(&self, vault_id: &str) -> Result<()>;
}

/// All of them may block (and open a system dialog): run them outside the async threads.
pub fn available() -> bool {
    imp::available()
}
pub fn save(vault_id: &str, key: &SymmetricKey) -> Result<()> {
    imp::save(vault_id, key)
}
pub fn load(vault_id: &str) -> Result<SymmetricKey> {
    imp::load(vault_id)
}
pub fn delete(vault_id: &str) -> Result<()> {
    imp::delete(vault_id)
}

#[cfg(all(test, feature = "keychain"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "uses the real system keychain"]
    fn real_keychain_round_trip() {
        let id = format!("test-{}", portopus_core::new_id());
        let key = SymmetricKey::random().unwrap();
        save(&id, &key).unwrap();
        assert_eq!(load(&id).unwrap().expose(), key.expose());
        delete(&id).unwrap();
        assert!(load(&id).is_err());
        delete(&id).unwrap();
    }
}
