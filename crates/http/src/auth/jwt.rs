//! JSON Web Token signed here (RFC 7515, 7518 and 7519).
use super::crypto::{Hash, hmac, sign_ecdsa, sign_rsa};
use super::{flag, given, param};
use crate::Auth;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use hostdeck_core::{Error, ErrorCode, Result};
use serde_json::{Map, Value};
use zeroize::Zeroizing;

pub(super) fn token(auth: &Auth) -> Result<String> {
    let algorithm = given(auth, "algorithm").unwrap_or("HS256").to_uppercase();
    let unsupported = || {
        Error::new(
            ErrorCode::Unsupported,
            "this algorithm is not supported for a JWT",
        )
    };
    let hash = match algorithm.get(2..) {
        Some("256") => Hash::Sha256,
        Some("384") => Hash::Sha384,
        Some("512") => Hash::Sha512,
        _ => return Err(unsupported()),
    };
    let object = |name: &str, what: &str| -> Result<Map<String, Value>> {
        match given(auth, name) {
            None => Ok(Map::new()),
            Some(text) => serde_json::from_str(text)
                .map_err(|_| Error::invalid(format!("the {what} of the JWT is not a JSON object"))),
        }
    };
    let mut header = object("header", "header")?;
    header.insert("alg".into(), algorithm.clone().into());
    header.entry("typ").or_insert_with(|| "JWT".into());
    // Only checked: the claims go as they were written, with their numbers and order.
    object("payload", "payload")?;
    let payload = given(auth, "payload").unwrap_or("{}");
    let signed = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(Value::Object(header).to_string()),
        URL_SAFE_NO_PAD.encode(payload)
    );
    let key = || {
        given(auth, "privateKey")
            .or_else(|| given(auth, "secret"))
            .ok_or_else(|| Error::invalid("the JWT has no private key"))
    };
    let passphrase = param(auth, "passphrase");
    let signature = match &algorithm[..2] {
        "HS" => {
            let secret = param(auth, "secret");
            let secret = if flag(auth, "isSecretBase64Encoded", false) {
                let text = secret.trim().trim_end_matches('=');
                STANDARD_NO_PAD
                    .decode(text)
                    .or_else(|_| URL_SAFE_NO_PAD.decode(text))
                    .or_else(|_| STANDARD.decode(text))
                    .map_err(|_| Error::invalid("the secret of the JWT is not base64"))?
            } else {
                secret.as_bytes().to_vec()
            };
            hmac(hash, &Zeroizing::new(secret), signed.as_bytes())?
        }
        "RS" => sign_rsa(hash, false, key()?, passphrase, signed.as_bytes())?,
        "PS" => sign_rsa(hash, true, key()?, passphrase, signed.as_bytes())?,
        "ES" => sign_ecdsa(hash, key()?, passphrase, signed.as_bytes())?,
        _ => return Err(unsupported()),
    };
    Ok(format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature)))
}
