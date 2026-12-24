//! System keychain. Without the `keychain` feature the functions exist, but report it as
//! unavailable.
use hostdeck_core::Result;

use crate::SymmetricKey;

#[cfg(feature = "keychain")]
const SERVICE: &str = "app.hostdeck.vault";

#[cfg(feature = "keychain")]
mod imp {
    use super::{Result, SERVICE, SymmetricKey};
    use hostdeck_core::{Error, ErrorCode};
    use keyring::v1::{Entry, Error as KeyringError};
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
    use super::{Result, SymmetricKey};
    use hostdeck_core::{Error, ErrorCode};

    fn unsupported() -> Error {
        Error::new(
            ErrorCode::Unsupported,
            "system keychain is not available in this build",
        )
    }
    pub fn available() -> bool {
        false
    }
    pub fn save(_: &str, _: &SymmetricKey) -> Result<()> {
        Err(unsupported())
    }
    pub fn load(_: &str) -> Result<SymmetricKey> {
        Err(unsupported())
    }
    pub fn delete(_: &str) -> Result<()> {
        Ok(())
    }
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
        let id = format!("test-{}", hostdeck_core::new_id());
        let key = SymmetricKey::random().unwrap();
        save(&id, &key).unwrap();
        assert_eq!(load(&id).unwrap().expose(), key.expose());
        delete(&id).unwrap();
        assert!(load(&id).is_err());
        delete(&id).unwrap();
    }
}
