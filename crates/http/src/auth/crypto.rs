use hmac::digest::KeyInit;
use hmac::{Hmac, Mac};
use p256::pkcs8::DecodePrivateKey as _;
use portopus_core::{Error, Result};
use rsa::PrivateKey;
use rsa::pkcs1::DecodeRsaPrivateKey as _;
use rsa::pkcs1v15::Pkcs1v15Sign;
use rsa::pss::Pss;
use rsa::signature::Signer as _;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};
use tokio_rustls::rustls::pki_types::PrivateKeyDer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

pub(super) fn hmac(hash: Hash, key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    macro_rules! run {
        ($hash:ty) => {{
            let mut mac = Hmac::<$hash>::new_from_slice(key)
                .map_err(|_| Error::internal("invalid key for HMAC"))?;
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        }};
    }
    Ok(match hash {
        Hash::Sha1 => run!(Sha1),
        Hash::Sha256 => run!(Sha256),
        Hash::Sha384 => run!(Sha384),
        Hash::Sha512 => run!(Sha512),
    })
}

pub(super) fn digest(hash: Hash, data: &[u8]) -> Vec<u8> {
    match hash {
        Hash::Sha1 => Sha1::digest(data).to_vec(),
        Hash::Sha256 => Sha256::digest(data).to_vec(),
        Hash::Sha384 => Sha384::digest(data).to_vec(),
        Hash::Sha512 => Sha512::digest(data).to_vec(),
    }
}

fn rsa_key(pem: &str, passphrase: &str) -> Result<PrivateKey> {
    match crate::pem::private_key(pem.trim().as_bytes(), passphrase)? {
        PrivateKeyDer::Pkcs1(der) => PrivateKey::from_pkcs1_der(der.secret_pkcs1_der()).ok(),
        PrivateKeyDer::Pkcs8(der) => PrivateKey::from_pkcs8_der(der.secret_pkcs8_der()).ok(),
        _ => None,
    }
    .ok_or_else(|| Error::invalid("the private key is not an RSA key"))
}

/// RSASSA-PKCS1-v1_5, or PSS with a salt of the size of the hash.
pub(super) fn sign_rsa(
    hash: Hash,
    pss: bool,
    pem: &str,
    passphrase: &str,
    data: &[u8],
) -> Result<Vec<u8>> {
    let key = rsa_key(pem, passphrase)?;
    let hashed = digest(hash, data);
    macro_rules! run {
        ($hash:ty) => {
            if pss {
                key.sign(Pss::<$hash>::new(), &hashed)
            } else {
                key.sign(Pkcs1v15Sign::new::<$hash>(), &hashed)
            }
            .map_err(|_| Error::invalid("could not sign with this RSA key"))
        };
    }
    match hash {
        Hash::Sha1 => run!(Sha1),
        Hash::Sha256 => run!(Sha256),
        Hash::Sha384 => run!(Sha384),
        Hash::Sha512 => run!(Sha512),
    }
}

/// ECDSA with the curve that goes with the hash, in the fixed form of JWS.
pub(super) fn sign_ecdsa(hash: Hash, pem: &str, passphrase: &str, data: &[u8]) -> Result<Vec<u8>> {
    let der = crate::pem::private_key(pem.trim().as_bytes(), passphrase)?;
    let wrong = || Error::invalid("the private key is not of the curve of this algorithm");
    macro_rules! run {
        ($curve:ident) => {{
            let secret = match &der {
                PrivateKeyDer::Pkcs8(der) => {
                    $curve::SecretKey::from_pkcs8_der(der.secret_pkcs8_der()).ok()
                }
                PrivateKeyDer::Sec1(der) => {
                    $curve::SecretKey::from_sec1_der(der.secret_sec1_der()).ok()
                }
                _ => None,
            }
            .ok_or_else(wrong)?;
            let key = $curve::ecdsa::SigningKey::from(secret);
            let signature: $curve::ecdsa::Signature = key.sign(data);
            Ok(signature.to_bytes().to_vec())
        }};
    }
    match hash {
        Hash::Sha256 => run!(p256),
        Hash::Sha384 => run!(p384),
        Hash::Sha512 => run!(p521),
        Hash::Sha1 => Err(wrong()),
    }
}
