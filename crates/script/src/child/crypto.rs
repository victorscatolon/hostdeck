//! `crypto.subtle` of the scripts, on bytes: keys are raw, PKCS #8 (private) or SPKI (public). The
//! JavaScript side checks usages and formats.
use super::native::{Bytes, Text, throw};
use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7, consts};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{AesGcm, Nonce};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use hmac::{Hmac, Mac};
use rquickjs::{Ctx, Function, Object};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey};
use rsa::{BoxedUint, Pkcs1v15Sign, PrivateKey, Pss, PublicKey};
use serde_json::Value;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

type Out = Result<Vec<u8>, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn unsupported(what: &str) -> String {
    format!("{what} is not supported")
}

/// Runs the expression with `$d` as the hash of that name.
macro_rules! with_hash {
    ($name:expr, $d:ident => $e:expr) => {
        match $name {
            "SHA-1" => {
                type $d = Sha1;
                $e
            }
            "SHA-256" => {
                type $d = Sha256;
                $e
            }
            "SHA-384" => {
                type $d = Sha384;
                $e
            }
            "SHA-512" => {
                type $d = Sha512;
                $e
            }
            other => Err(unsupported(other)),
        }
    };
}

fn digest(name: &str, data: &[u8]) -> Out {
    with_hash!(name, D => Ok(D::digest(data).to_vec()))
}

fn hmac(name: &str, key: &[u8], data: &[u8]) -> Out {
    with_hash!(name, D => {
        let mut mac = <Hmac<D> as KeyInit>::new_from_slice(key).map_err(text)?;
        mac.update(data);
        Ok(mac.finalize().into_bytes().to_vec())
    })
}

fn pbkdf2(name: &str, password: &[u8], salt: &[u8], rounds: u32, len: usize) -> Out {
    if rounds == 0 || len == 0 || len > 1 << 20 {
        return Err("invalid iterations or length".into());
    }
    let mut out = vec![0; len];
    with_hash!(name, D => {
        pbkdf2::pbkdf2_hmac::<D>(password, salt, rounds, &mut out);
        Ok(())
    })?;
    Ok(out)
}

fn aes_cbc(encrypt: bool, key: &[u8], iv: &[u8], data: &[u8]) -> Out {
    macro_rules! run {
        ($cipher:ty) => {
            if encrypt {
                cbc::Encryptor::<$cipher>::new_from_slices(key, iv)
                    .map(|c| c.encrypt_padded_vec::<Pkcs7>(data))
                    .map_err(|_| "the IV must have 16 bytes".to_owned())
            } else {
                cbc::Decryptor::<$cipher>::new_from_slices(key, iv)
                    .map_err(|_| "the IV must have 16 bytes".to_owned())?
                    .decrypt_padded_vec::<Pkcs7>(data)
                    .map_err(|_| "the data could not be decrypted".to_owned())
            }
        };
    }
    match key.len() {
        16 => run!(aes::Aes128),
        24 => run!(aes::Aes192),
        32 => run!(aes::Aes256),
        _ => Err("an AES key has 16, 24 or 32 bytes".into()),
    }
}

fn aes_gcm(encrypt: bool, key: &[u8], iv: &[u8], aad: &[u8], data: &[u8]) -> Out {
    macro_rules! run {
        ($cipher:ty, $size:ty) => {{
            let cipher = AesGcm::<$cipher, $size>::new_from_slice(key).map_err(text)?;
            let nonce = Nonce::<$size>::try_from(iv).map_err(text)?;
            let payload = Payload { msg: data, aad };
            if encrypt {
                cipher.encrypt(&nonce, payload)
            } else {
                cipher.decrypt(&nonce, payload)
            }
            .map_err(|_| "the data could not be encrypted or decrypted".to_owned())
        }};
    }
    match (key.len(), iv.len()) {
        (16, 12) => run!(aes::Aes128, consts::U12),
        (24, 12) => run!(aes::Aes192, consts::U12),
        (32, 12) => run!(aes::Aes256, consts::U12),
        (16, 16) => run!(aes::Aes128, consts::U16),
        (24, 16) => run!(aes::Aes192, consts::U16),
        (32, 16) => run!(aes::Aes256, consts::U16),
        (16 | 24 | 32, _) => Err(unsupported(
            "an AES-GCM IV that has neither 12 nor 16 bytes",
        )),
        _ => Err("an AES key has 16, 24 or 32 bytes".into()),
    }
}

fn private(der: &[u8]) -> Result<PrivateKey, String> {
    PrivateKey::from_pkcs8_der(der).map_err(|_| "invalid RSA private key".into())
}
fn public(der: &[u8]) -> Result<PublicKey, String> {
    PublicKey::from_public_key_der(der).map_err(|_| "invalid RSA public key".into())
}

/// `salt` is only of PSS; without it, PKCS #1 v1.5.
fn rsa_sign(hash: &str, key: &[u8], salt: Option<usize>, data: &[u8]) -> Out {
    let key = private(key)?;
    let mut rng = getrandom::rand_core::UnwrapErr(getrandom::SysRng);
    with_hash!(hash, D => {
        let hashed = D::digest(data);
        match salt {
            Some(len) => key.sign_with_rng(&mut rng, Pss::<D>::new_with_salt(len), &hashed),
            None => key.sign_with_rng(&mut rng, Pkcs1v15Sign::new::<D>(), &hashed),
        }
        .map_err(text)
    })
}
fn rsa_verify(
    hash: &str,
    key: &[u8],
    salt: Option<usize>,
    data: &[u8],
    signature: &[u8],
) -> Result<bool, String> {
    let key = public(key)?;
    with_hash!(hash, D => {
        let hashed = D::digest(data);
        Ok(match salt {
            Some(len) => key.verify(Pss::<D>::new_with_salt(len), &hashed, signature),
            None => key.verify(Pkcs1v15Sign::new::<D>(), &hashed, signature),
        }
        .is_ok())
    })
}

macro_rules! with_curve {
    ($name:expr, $c:ident => $e:expr) => {
        match $name {
            "P-256" => {
                use p256 as $c;
                $e
            }
            "P-384" => {
                use p384 as $c;
                $e
            }
            "P-521" => {
                use p521 as $c;
                $e
            }
            other => Err(unsupported(other)),
        }
    };
}

fn ec_sign(curve: &str, hash: &str, key: &[u8], data: &[u8]) -> Out {
    let hashed = digest(hash, data)?;
    with_curve!(curve, c => {
        use c::ecdsa::signature::hazmat::PrehashSigner;
        let key = c::ecdsa::SigningKey::from_pkcs8_der(key)
            .map_err(|_| "invalid ECDSA private key".to_owned())?;
        let signature: c::ecdsa::Signature = key.sign_prehash(&hashed).map_err(text)?;
        Ok(signature.to_bytes().to_vec())
    })
}
fn ec_verify(
    curve: &str,
    hash: &str,
    key: &[u8],
    data: &[u8],
    signature: &[u8],
) -> Result<bool, String> {
    let hashed = digest(hash, data)?;
    with_curve!(curve, c => {
        use c::ecdsa::signature::hazmat::PrehashVerifier;
        let key = c::ecdsa::VerifyingKey::from_public_key_der(key)
            .map_err(|_| "invalid ECDSA public key".to_owned())?;
        Ok(c::ecdsa::Signature::from_slice(signature)
            .is_ok_and(|s| key.verify_prehash(&hashed, &s).is_ok()))
    })
}

/// Checks a key and gives it back as PKCS #8 or SPKI. `format` is "pkcs8", "spki", "raw" (a public
/// point) or "jwk".
fn import(kind: &str, format: &str, key: &[u8]) -> Out {
    let invalid = |_| format!("invalid {kind} key");
    if kind == "RSA" {
        return match format {
            "pkcs8" => private(key).map(|_| key.to_vec()),
            "spki" => public(key).map(|_| key.to_vec()),
            "jwk" => rsa_jwk(key),
            other => Err(unsupported(&format!("an RSA key as {other}"))),
        };
    }
    with_curve!(kind, c => match format {
        "pkcs8" => c::SecretKey::from_pkcs8_der(key).map(|_| key.to_vec()).map_err(|_| format!("invalid {kind} key")),
        "spki" => c::PublicKey::from_public_key_der(key).map(|_| key.to_vec()).map_err(|_| format!("invalid {kind} key")),
        "raw" => {
            let key = c::PublicKey::from_sec1_bytes(key).map_err(|_| format!("invalid {kind} key"))?;
            Ok(key.to_public_key_der().map_err(text)?.as_bytes().to_vec())
        }
        "jwk" => {
            let jwk: Value = serde_json::from_slice(key).map_err(invalid)?;
            if jwk["d"].is_string() {
                let key = c::SecretKey::from_slice(&field(&jwk, "d")?).map_err(|_| format!("invalid {kind} key"))?;
                return Ok(key.to_pkcs8_der().map_err(text)?.as_bytes().to_vec());
            }
            let point = [vec![4], field(&jwk, "x")?, field(&jwk, "y")?].concat();
            let key = c::PublicKey::from_sec1_bytes(&point).map_err(|_| format!("invalid {kind} key"))?;
            Ok(key.to_public_key_der().map_err(text)?.as_bytes().to_vec())
        }
        other => Err(unsupported(&format!("a key as {other}"))),
    })
}

fn field(jwk: &Value, name: &str) -> Out {
    let missing = || format!("the JWK has no valid \"{name}\"");
    BASE64_URL_SAFE_NO_PAD
        .decode(jwk[name].as_str().ok_or_else(missing)?)
        .map_err(|_| missing())
}

fn rsa_jwk(json: &[u8]) -> Out {
    let invalid = "invalid RSA key";
    let jwk: Value = serde_json::from_slice(json).map_err(|_| invalid)?;
    let number = |name| field(&jwk, name).map(|b| BoxedUint::from_be_slice_vartime(&b));
    let (n, e) = (number("n")?, number("e")?);
    if jwk["d"].is_null() {
        let key = PublicKey::new(n, e).map_err(|_| invalid)?;
        return Ok(key.to_public_key_der().map_err(text)?.as_bytes().to_vec());
    }
    let primes = match (number("p"), number("q")) {
        (Ok(p), Ok(q)) => vec![p, q],
        // They are found from the exponents.
        _ => Vec::new(),
    };
    let key = PrivateKey::from_components(n, e, number("d")?, primes).map_err(|_| invalid)?;
    Ok(key.to_pkcs8_der().map_err(text)?.as_bytes().to_vec())
}

macro_rules! add {
    ($object:ident, $ctx:ident, $($name:literal => |$($arg:ident: $t:ty),*| $f:expr),* $(,)?) => {
        $($object.set($name, Function::new(
            $ctx.clone(),
            |ctx: Ctx<'js>, $($arg: $t),*| $f.map_err(|e: String| throw(&ctx, e)),
        )?)?;)*
    };
}

pub(super) fn add<'js>(ctx: &Ctx<'js>, native: &Object<'js>) -> rquickjs::Result<()> {
    add! { native, ctx,
        "digest" => |hash: Text, data: Bytes| digest(&hash.0, &data.0).map(Bytes),
        "hmac" => |hash: Text, key: Bytes, data: Bytes| hmac(&hash.0, &key.0, &data.0).map(Bytes),
        "pbkdf2" => |hash: Text, password: Bytes, salt: Bytes, rounds: u32, len: u32|
            pbkdf2(&hash.0, &password.0, &salt.0, rounds, len as usize).map(Bytes),
        "aesCbc" => |encrypt: bool, key: Bytes, iv: Bytes, data: Bytes|
            aes_cbc(encrypt, &key.0, &iv.0, &data.0).map(Bytes),
        "aesGcm" => |encrypt: bool, key: Bytes, iv: Bytes, aad: Bytes, data: Bytes|
            aes_gcm(encrypt, &key.0, &iv.0, &aad.0, &data.0).map(Bytes),
        "rsaSign" => |hash: Text, key: Bytes, salt: Option<u32>, data: Bytes|
            rsa_sign(&hash.0, &key.0, salt.map(|s| s as usize), &data.0).map(Bytes),
        "rsaVerify" => |hash: Text, key: Bytes, salt: Option<u32>, data: Bytes, signature: Bytes|
            rsa_verify(&hash.0, &key.0, salt.map(|s| s as usize), &data.0, &signature.0),
        "ecSign" => |curve: Text, hash: Text, key: Bytes, data: Bytes|
            ec_sign(&curve.0, &hash.0, &key.0, &data.0).map(Bytes),
        "ecVerify" => |curve: Text, hash: Text, key: Bytes, data: Bytes, signature: Bytes|
            ec_verify(&curve.0, &hash.0, &key.0, &data.0, &signature.0),
        "importKey" => |kind: Text, format: Text, key: Bytes| import(&kind.0, &format.0, &key.0).map(Bytes),
    }
    Ok(())
}
