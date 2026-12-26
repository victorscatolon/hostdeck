use portopus_core::{Error, ErrorCode, Result, Secret};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::key::{KdfParams, SealedKey, SymmetricKey, random};
use crate::recovery;

pub const HEADER_VERSION: u32 = 1;
// Authenticated with the data: these keep the first name of the app (ADR 0002).
const AAD_PASSWORD: &[u8] = b"hostdeck/header/v1/password";
const AAD_RECOVERY: &[u8] = b"hostdeck/header/v1/recovery";
const AAD_KEYCHAIN: &[u8] = b"hostdeck/header/v1/keychain";
const AAD_SHARE_LOCAL: &[u8] = b"hostdeck/header/v1/share-local";
const AAD_SHARE: &[u8] = b"hostdeck/share/v1";

/// Key encrypted with a password: holds everything needed to open it, except the password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordSlot {
    kdf: KdfParams,
    salt: String,
    key: SealedKey,
}

impl PasswordSlot {
    /// Standalone slot (backup, for example) for a new key. Blocking.
    pub fn create(password: &Secret, kdf: KdfParams) -> Result<(Self, SymmetricKey)> {
        let key = SymmetricKey::random()?;
        let (salt, kek) = new_kek(password, kdf)?;
        let slot = Self {
            kdf,
            salt,
            key: kek.wrap(AAD_SHARE, &key)?,
        };
        Ok((slot, key))
    }

    /// Blocking. A wrong password returns `WrongPassword`.
    pub fn open(&self, password: &Secret) -> Result<SymmetricKey> {
        self.kdf
            .derive(password, self.salt.as_bytes())?
            .unwrap(AAD_SHARE, &self.key)
            .map_err(|_| wrong_password())
    }
}

/// Public part of the vault. It can sit in plaintext in the database: without the password, kit or
/// keychain it opens nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultHeader {
    version: u32,
    /// Also the name of the entry in the system keychain.
    id: String,
    kdf: KdfParams,
    salt: String,
    password: SealedKey,
    recovery: SealedKey,
    #[serde(default)]
    keychain: Option<SealedKey>,
    /// Auxiliary key encrypted with the same password, publishable in the sync storage without
    /// exposing the data key. Renewed on every password change.
    share: SealedKey,
    share_local: SealedKey,
}

impl VaultHeader {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        #[derive(Deserialize)]
        struct Probe {
            version: u32,
        }
        // The version is read before the rest, which may have changed format.
        let probe: Probe = serde_json::from_slice(bytes)?;
        if probe.version > HEADER_VERSION {
            return Err(Error::new(
                ErrorCode::NewerFormat,
                "vault was created by a newer version of the app",
            ));
        }
        Ok(serde_json::from_slice(bytes)?)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(self)?)
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn keychain_enabled(&self) -> bool {
        self.keychain.is_some()
    }

    /// Publishable envelope of the current password; opens with [`PasswordSlot::open`].
    pub fn share_slot(&self) -> PasswordSlot {
        PasswordSlot {
            kdf: self.kdf,
            salt: self.salt.clone(),
            key: self.share.clone(),
        }
    }

    /// Blocking.
    pub fn unlock(self, password: &Secret) -> Result<Vault> {
        let key = self
            .kdf
            .derive(password, self.salt.as_bytes())?
            .unwrap(AAD_PASSWORD, &self.password)
            .map_err(|_| wrong_password())?;
        Ok(Vault { header: self, key })
    }

    /// Opens with the kit, sets the new password and replaces the kit: the used one is no longer
    /// valid. Blocking.
    pub fn recover(self, kit: &Secret, new_password: &Secret) -> Result<(Vault, Secret)> {
        let key = recovery::decode(kit)?
            .unwrap(AAD_RECOVERY, &self.recovery)
            .map_err(|_| {
                Error::new(
                    ErrorCode::WrongPassword,
                    "recovery kit does not match this vault",
                )
            })?;
        let mut vault = Vault { header: self, key };
        vault.set_password(new_password)?;
        let recovery_key = SymmetricKey::random()?;
        vault.header.recovery = recovery_key.wrap(AAD_RECOVERY, &vault.key)?;
        Ok((vault, recovery::encode(&recovery_key)))
    }

    /// Opens with the key kept in the system keychain.
    pub fn unlock_with_device_key(self, device_key: &SymmetricKey) -> Result<Vault> {
        let sealed = self
            .keychain
            .as_ref()
            .ok_or_else(|| Error::not_found("keychain unlock"))?;
        let key = device_key.unwrap(AAD_KEYCHAIN, sealed)?;
        Ok(Vault { header: self, key })
    }
}

/// Open vault. Dropping it wipes the key from memory.
#[derive(Debug, Clone)]
pub struct Vault {
    header: VaultHeader,
    key: SymmetricKey,
}

impl Vault {
    /// Also returns the recovery kit, which is not stored anywhere. Blocking.
    pub fn create(password: &Secret, kdf: KdfParams) -> Result<(Self, Secret)> {
        check_new_password(password)?;
        let key = SymmetricKey::random()?;
        let recovery_key = SymmetricKey::random()?;
        let (salt, kek) = new_kek(password, kdf)?;
        let share = SymmetricKey::random()?;
        let header = VaultHeader {
            version: HEADER_VERSION,
            id: hex(&random::<16>()?),
            kdf,
            salt,
            password: kek.wrap(AAD_PASSWORD, &key)?,
            recovery: recovery_key.wrap(AAD_RECOVERY, &key)?,
            keychain: None,
            share: kek.wrap(AAD_SHARE, &share)?,
            share_local: key.wrap(AAD_SHARE_LOCAL, &share)?,
        };
        Ok((Self { header, key }, recovery::encode(&recovery_key)))
    }

    pub fn header(&self) -> &VaultHeader {
        &self.header
    }

    /// Only the header changes; the caller must write it. The kit remains valid. Blocking.
    pub fn change_password(&mut self, current: &Secret, new: &Secret) -> Result<()> {
        self.header.clone().unlock(current)?;
        self.set_password(new)
    }

    fn set_password(&mut self, new: &Secret) -> Result<()> {
        check_new_password(new)?;
        let (salt, kek) = new_kek(new, self.header.kdf)?;
        let share = SymmetricKey::random()?;
        self.header.password = kek.wrap(AAD_PASSWORD, &self.key)?;
        self.header.share = kek.wrap(AAD_SHARE, &share)?;
        self.header.share_local = self.key.wrap(AAD_SHARE_LOCAL, &share)?;
        self.header.salt = salt;
        Ok(())
    }

    /// Key protected by [`VaultHeader::share_slot`].
    pub fn share_key(&self) -> Result<SymmetricKey> {
        self.key.unwrap(AAD_SHARE_LOCAL, &self.header.share_local)
    }

    /// Generates the key to keep in the keychain; invalidates the previous one.
    pub fn enable_device_key(&mut self) -> Result<SymmetricKey> {
        let device_key = SymmetricKey::random()?;
        self.header.keychain = Some(device_key.wrap(AAD_KEYCHAIN, &self.key)?);
        Ok(device_key)
    }

    pub fn disable_device_key(&mut self) {
        self.header.keychain = None;
    }

    pub fn seal(&self, kind: &str, id: &str, plaintext: &[u8]) -> Result<Vec<u8>> {
        self.key.seal(&aad(kind, id), plaintext)
    }

    pub fn open(&self, kind: &str, id: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        self.key.open(&aad(kind, id), sealed)
    }

    pub fn blind_id(&self, domain: &str, value: &str) -> Result<String> {
        self.key.blind_id(domain, value)
    }
}

fn aad(kind: &str, id: &str) -> Vec<u8> {
    format!("{kind}/{id}").into_bytes()
}

fn new_kek(password: &Secret, kdf: KdfParams) -> Result<(String, SymmetricKey)> {
    let salt = hex(&random::<16>()?);
    let kek = kdf.derive(password, salt.as_bytes())?;
    Ok((salt, kek))
}

fn check_new_password(password: &Secret) -> Result<()> {
    if password.is_empty() {
        return Err(Error::invalid("password cannot be empty"));
    }
    Ok(())
}

fn wrong_password() -> Error {
    Error::new(ErrorCode::WrongPassword, "wrong password")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: KdfParams = KdfParams::INSECURE_FAST;

    fn new() -> (Vault, Secret) {
        Vault::create(&Secret::new("first"), FAST).unwrap()
    }
    fn reload(v: &Vault) -> VaultHeader {
        VaultHeader::from_bytes(&v.header().to_bytes().unwrap()).unwrap()
    }

    #[test]
    fn default_parameters_round_trip() {
        let (v, _) = Vault::create(&Secret::new("a"), KdfParams::default()).unwrap();
        assert!(reload(&v).unlock(&Secret::new("a")).is_ok());
    }

    #[test]
    fn changing_password_keeps_records_and_kit() {
        let (mut v, kit) = new();
        let record = v.seal("host", "1", b"data").unwrap();
        let err = v
            .change_password(&Secret::new("nope"), &Secret::new("second"))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::WrongPassword);
        v.change_password(&Secret::new("first"), &Secret::new("second"))
            .unwrap();
        let h = reload(&v);
        assert_eq!(
            h.clone().unlock(&Secret::new("first")).unwrap_err().code,
            ErrorCode::WrongPassword
        );
        let opened = h.clone().unlock(&Secret::new("second")).unwrap();
        assert_eq!(&*opened.open("host", "1", &record).unwrap(), b"data");
        assert!(opened.open("host", "2", &record).is_err());
        assert!(h.recover(&kit, &Secret::new("third")).is_ok());
    }

    #[test]
    fn recovery_replaces_password_and_kit() {
        let (v, kit) = new();
        let record = v.seal("host", "1", b"data").unwrap();
        let (v2, kit2) = reload(&v).recover(&kit, &Secret::new("new")).unwrap();
        assert_eq!(&*v2.open("host", "1", &record).unwrap(), b"data");
        let h = reload(&v2);
        assert!(h.clone().unlock(&Secret::new("first")).is_err());
        assert!(h.clone().unlock(&Secret::new("new")).is_ok());
        assert_eq!(
            h.clone().recover(&kit, &Secret::new("x")).unwrap_err().code,
            ErrorCode::WrongPassword
        );
        assert!(h.recover(&kit2, &Secret::new("x")).is_ok());
    }

    #[test]
    fn device_key_can_be_revoked() {
        let (mut v, _) = new();
        let key = v.enable_device_key().unwrap();
        assert!(reload(&v).unlock_with_device_key(&key).is_ok());
        let newer = v.enable_device_key().unwrap();
        assert!(reload(&v).unlock_with_device_key(&key).is_err());
        assert!(reload(&v).unlock_with_device_key(&newer).is_ok());
        v.disable_device_key();
        assert!(reload(&v).unlock_with_device_key(&newer).is_err());
    }

    #[test]
    fn share_slot_opens_with_password_and_changes_with_it() {
        let (mut v, _) = new();
        let slot = v.header().share_slot();
        let shared = slot.open(&Secret::new("first")).unwrap();
        assert_eq!(shared.expose(), v.share_key().unwrap().expose());
        assert_eq!(
            slot.open(&Secret::new("bad")).unwrap_err().code,
            ErrorCode::WrongPassword
        );
        v.change_password(&Secret::new("first"), &Secret::new("second"))
            .unwrap();
        assert_ne!(v.header().share_slot(), slot);
        assert_ne!(shared.expose(), v.share_key().unwrap().expose());
    }

    #[test]
    fn newer_header_is_refused_even_with_another_shape() {
        let err = VaultHeader::from_bytes(br#"{"version":2,"other":true}"#).unwrap_err();
        assert_eq!(err.code, ErrorCode::NewerFormat);
    }

    #[test]
    fn empty_password_is_refused() {
        assert!(Vault::create(&Secret::new(""), FAST).is_err());
    }
}
