use argon2::{Algorithm, Argon2, Block, Params, Version};
use base64::{Engine, engine::general_purpose::STANDARD};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hmac::{Hmac, Mac};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::Sha256;
use zeroize::{Zeroize, Zeroizing};

const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;

pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|_| Error::internal("system random source unavailable"))?;
    Ok(out)
}

/// 256-bit key for XChaCha20-Poly1305. Wiped from memory when it goes out of scope.
#[derive(Clone)]
pub struct SymmetricKey(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for SymmetricKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SymmetricKey(***)")
    }
}

impl SymmetricKey {
    pub fn random() -> Result<Self> {
        let mut key = Self(Zeroizing::new([0; 32]));
        getrandom::fill(key.0.as_mut())
            .map_err(|_| Error::internal("system random source unavailable"))?;
        Ok(key)
    }

    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        let mut key = Self(Zeroizing::new([0; 32]));
        if bytes.len() != 32 {
            return Err(corrupted());
        }
        key.0.copy_from_slice(bytes);
        Ok(key)
    }

    /// Raw bytes: only for keeping the key inside other content that is already encrypted.
    pub fn expose(&self) -> &[u8] {
        self.0.as_ref()
    }

    /// `nonce || ciphertext || tag`, with a random nonce per call.
    pub fn seal(&self, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
        let nonce: [u8; NONCE_LEN] = random()?;
        let sealed = self
            .cipher()?
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| Error::internal("encryption failed"))?;
        let mut out = Vec::with_capacity(NONCE_LEN + sealed.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// Fails with `Corrupted` if the key, the content or the `aad` do not match.
    pub fn open(&self, aad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        if sealed.len() < NONCE_LEN + TAG_LEN {
            return Err(corrupted());
        }
        let (nonce, msg) = sealed.split_at(NONCE_LEN);
        let nonce: [u8; NONCE_LEN] = nonce.try_into().map_err(|_| corrupted())?;
        self.cipher()?
            .decrypt(&XNonce::from(nonce), Payload { msg, aad })
            .map(Zeroizing::new)
            .map_err(|_| corrupted())
    }

    pub fn wrap(&self, aad: &[u8], key: &SymmetricKey) -> Result<SealedKey> {
        self.seal(aad, key.expose()).map(SealedKey)
    }

    pub fn unwrap(&self, aad: &[u8], sealed: &SealedKey) -> Result<SymmetricKey> {
        SymmetricKey::from_slice(&self.open(aad, &sealed.0)?)
    }

    /// Opaque and stable identifier: equal for the same input, without revealing the content.
    pub fn blind_id(&self, domain: &str, value: &str) -> Result<String> {
        // A subkey of its own: the encryption key is never used directly in another algorithm.
        let sub = Zeroizing::new(hmac(self.expose(), &[b"hostdeck/blind-id/v1"])?);
        let mac = hmac(sub.as_ref(), &[domain.as_bytes(), &[0], value.as_bytes()])?;
        Ok(mac[..16].iter().map(|b| format!("{b:02x}")).collect())
    }

    fn cipher(&self) -> Result<XChaCha20Poly1305> {
        XChaCha20Poly1305::new_from_slice(self.expose())
            .map_err(|_| Error::internal("invalid key length"))
    }
}

fn hmac(key: &[u8], parts: &[&[u8]]) -> Result<[u8; 32]> {
    let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key)
        .map_err(|_| Error::internal("invalid key length"))?;
    for part in parts {
        mac.update(part);
    }
    Ok(mac.finalize().into_bytes().into())
}

fn corrupted() -> Error {
    Error::new(
        ErrorCode::Corrupted,
        "encrypted data is damaged or the key does not match",
    )
}

/// Key encrypted by another; in JSON it becomes base64.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedKey(pub(crate) Vec<u8>);

impl Serialize for SealedKey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for SealedKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        STANDARD
            .decode(String::deserialize(d)?)
            .map(Self)
            .map_err(|_| serde::de::Error::custom("invalid base64"))
    }
}

/// Cost of Argon2id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KdfParams {
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
}

impl Default for KdfParams {
    /// 64 MiB, 3 passes: RFC 9106's second recommendation, feasible on phones too.
    fn default() -> Self {
        Self {
            memory_kib: 64 * 1024,
            iterations: 3,
            parallelism: 4,
        }
    }
}

impl KdfParams {
    /// Minimum cost. Only for automated tests.
    pub const INSECURE_FAST: Self = Self {
        memory_kib: 8,
        iterations: 1,
        parallelism: 1,
    };

    /// Blocking and expensive on purpose: run it outside the async threads.
    pub(crate) fn derive(&self, password: &Secret, salt: &[u8]) -> Result<SymmetricKey> {
        // The header may come from the storage: without a ceiling, it could exhaust the memory.
        if self.memory_kib > 1024 * 1024 || self.iterations > 64 || self.parallelism > 64 {
            return Err(Error::new(
                ErrorCode::Corrupted,
                "key derivation parameters out of range",
            ));
        }
        let bad = |_| Error::new(ErrorCode::Corrupted, "invalid key derivation parameters");
        let params = Params::new(self.memory_kib, self.iterations, self.parallelism, Some(32))
            .map_err(bad)?;
        let mut memory = vec![Block::default(); params.block_count()];
        let mut key = SymmetricKey(Zeroizing::new([0; 32]));
        let result = Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into_with_memory(
                password.expose().as_bytes(),
                salt,
                key.0.as_mut(),
                &mut memory,
            );
        memory.iter_mut().for_each(Zeroize::zeroize);
        result.map_err(bad)?;
        Ok(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_uses_fresh_nonce_and_binds_aad() {
        let key = SymmetricKey::random().unwrap();
        let a = key.seal(b"host/1", b"payload").unwrap();
        let b = key.seal(b"host/1", b"payload").unwrap();
        assert_ne!(a, b);
        assert_eq!(&*key.open(b"host/1", &a).unwrap(), b"payload");
        assert_eq!(
            key.open(b"host/2", &a).unwrap_err().code,
            ErrorCode::Corrupted
        );
    }

    #[test]
    fn every_flipped_byte_and_truncation_is_detected() {
        let key = SymmetricKey::random().unwrap();
        let sealed = key.seal(b"x", b"abc").unwrap();
        for i in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert!(key.open(b"x", &bad).is_err());
            assert!(key.open(b"x", &sealed[..i]).is_err());
        }
    }

    #[test]
    fn blind_id_is_stable_and_separated_by_domain() {
        let key = SymmetricKey::random().unwrap();
        let id = key.blind_id("known", "10.0.0.1:22").unwrap();
        assert_eq!(id, key.blind_id("known", "10.0.0.1:22").unwrap());
        assert_ne!(id, key.blind_id("other", "10.0.0.1:22").unwrap());
        assert_ne!(
            id,
            SymmetricKey::random()
                .unwrap()
                .blind_id("known", "10.0.0.1:22")
                .unwrap()
        );
    }

    /// Argon2id vector from the reference implementation (t=2, m=256 KiB, p=1).
    #[test]
    fn argon2id_matches_reference_vector() {
        let p = KdfParams {
            memory_kib: 256,
            iterations: 2,
            parallelism: 1,
        };
        let key = p.derive(&Secret::new("password"), b"somesalt").unwrap();
        let hex: String = key.expose().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "9dfeb910e80bad0311fee20f9c0e2b12c17987b4cac90c2ef54d5b3021c68bfe"
        );
    }

    #[test]
    fn hostile_parameters_are_refused() {
        let p = KdfParams {
            memory_kib: u32::MAX,
            iterations: 1,
            parallelism: 1,
        };
        assert_eq!(
            p.derive(&Secret::new("x"), b"somesalt").unwrap_err().code,
            ErrorCode::Corrupted
        );
    }

    #[test]
    fn debug_never_prints_key() {
        assert_eq!(
            format!("{:?}", SymmetricKey::random().unwrap()),
            "SymmetricKey(***)"
        );
    }
}
