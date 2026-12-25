//! OAuth 1.0a (RFC 5849).
use super::crypto::{Hash, digest, hmac, sign_rsa};
use super::{Subject, find, flag, given, param};
use crate::address::{encode_component, encode_form};
use crate::body::mime;
use crate::payload::Payload;
use crate::{Auth, Body};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hostdeck_core::{Error, ErrorCode, Result};
use percent_encoding::percent_decode_str;

pub(super) async fn apply(auth: &Auth, to: &mut Subject<'_>, now: u64, nonce: &str) -> Result<()> {
    let method = given(auth, "signatureMethod")
        .unwrap_or("HMAC-SHA1")
        .to_uppercase();
    let now = now.to_string();
    let form = mime(find(to.headers, "Content-Type").unwrap_or_default())
        == "application/x-www-form-urlencoded";
    let mut own: Vec<(&str, String)> = Vec::new();
    let keep_empty = flag(auth, "addEmptyParamsToSign", false);
    let mut add = |name: &'static str, value: &str| {
        if !value.is_empty() || keep_empty {
            own.push((name, value.to_owned()));
        }
    };
    add("oauth_consumer_key", param(auth, "consumerKey").trim());
    add("oauth_token", param(auth, "token").trim());
    add("oauth_signature_method", &method);
    add("oauth_timestamp", given(auth, "timestamp").unwrap_or(&now));
    add("oauth_nonce", given(auth, "nonce").unwrap_or(nonce));
    add("oauth_version", given(auth, "version").unwrap_or("1.0"));
    add("oauth_callback", param(auth, "callback").trim());
    add("oauth_verifier", param(auth, "verifier").trim());
    if flag(auth, "includeBodyHash", false) && !form && !to.payload.multipart {
        // The hash is the one of the signature; SHA-1 with PLAINTEXT.
        let hash = hash_of(&method).unwrap_or(Hash::Sha1);
        let hashed = match &to.payload.bytes {
            Some(bytes) => digest(hash, bytes),
            None if to.payload.present => {
                return Err(Error::new(
                    ErrorCode::Unsupported,
                    "OAuth 1.0 cannot sign a body read from a file",
                ));
            }
            None => digest(hash, b""),
        };
        add("oauth_body_hash", &STANDARD.encode(hashed));
    }

    let mut pairs = split_pairs(to.target.query());
    if form && let Some(body) = &to.payload.bytes {
        pairs.extend(split_pairs(&String::from_utf8_lossy(body)));
    }
    pairs.extend(own.iter().map(|(k, v)| ((*k).to_owned(), v.clone())));
    let mut pairs: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (encode_component(k), encode_component(v)))
        .collect();
    pairs.sort();
    let pairs: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let base = format!(
        "{}&{}&{}",
        encode_component(&to.method.to_uppercase()),
        encode_component(&format!("{}{}", to.target.origin(), to.target.path_only())),
        encode_component(&pairs.join("&"))
    );
    let key = format!(
        "{}&{}",
        encode_component(param(auth, "consumerSecret")),
        encode_component(param(auth, "tokenSecret"))
    );
    let signature = match (method.split_once('-'), hash_of(&method)) {
        (Some(("HMAC", _)), Some(hash)) => {
            STANDARD.encode(hmac(hash, key.as_bytes(), base.as_bytes())?)
        }
        (Some(("RSA", _)), Some(hash)) => STANDARD.encode(sign_rsa(
            hash,
            false,
            param(auth, "privateKey"),
            param(auth, "passphrase"),
            base.as_bytes(),
        )?),
        _ if method == "PLAINTEXT" => key,
        _ => {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "this OAuth 1.0 signature method is not supported",
            ));
        }
    };
    to.masks.add(&signature);
    own.push(("oauth_signature", signature));

    if flag(auth, "addParamsToHeader", true) {
        let encode = !flag(auth, "disableHeaderEncoding", false);
        let mut parts = Vec::new();
        if let Some(realm) = given(auth, "realm") {
            parts.push(format!("realm=\"{}\"", realm.replace('"', "%22")));
        }
        parts.extend(own.iter().map(|(k, v)| {
            let value = if encode {
                encode_component(v)
            } else {
                v.replace('"', "%22")
            };
            format!("{k}=\"{value}\"")
        }));
        to.authorization(format!("OAuth {}", parts.join(",")));
    } else if form && let Some(body) = &to.payload.bytes {
        let fields: Vec<(&str, &str)> = own.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let mut text = String::from_utf8_lossy(body).into_owned();
        if !text.is_empty() {
            text.push('&');
        }
        text.push_str(&encode_form(&fields));
        *to.payload = Payload::new(&Body::Bytes(text.into_bytes()), None).await?;
    } else {
        for (key, value) in &own {
            to.target.add_query(key, value);
        }
    }
    Ok(())
}

fn hash_of(method: &str) -> Option<Hash> {
    match method.split_once('-')?.1 {
        "SHA1" => Some(Hash::Sha1),
        "SHA256" => Some(Hash::Sha256),
        "SHA512" => Some(Hash::Sha512),
        _ => None,
    }
}

fn split_pairs(query: &str) -> Vec<(String, String)> {
    let decode = |s: &str| {
        percent_decode_str(&s.replace('+', " "))
            .decode_utf8_lossy()
            .into_owned()
    };
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (key, value) = p.split_once('=').unwrap_or((p, ""));
            (decode(key), decode(value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Sample, auth};
    use super::*;
    use hostdeck_core::api::ApiAuthKind;

    // Twitter's "Creating a signature".
    const TWITTER: [(&str, &str); 4] = [
        ("consumerKey", "xvz1evFS4wEEPTGEFPHBog"),
        (
            "consumerSecret",
            "kAcSOqF21Fu85e7zjz7ZN2U4ZRhfV3WpwPAoE3Z7kBw",
        ),
        (
            "token",
            "370773112-GmHxMAgYyLbNEtIKZeRNFsMKPR9EyMZeS9weJAEb",
        ),
        ("tokenSecret", "LswwdoUaIvS8ltyTt5jkRh4J50vUPVVHtR2YPi5kE"),
    ];
    const NONCE: &str = "kYjzVBB8Y0ZFabxSWbWovY3uYSQ2pTgmZeNu2VS4cg";

    async fn twitter(extra: &[(&str, &str)]) -> Sample {
        let mut s = Sample::new(
            "POST",
            "https://api.twitter.com/1.1/statuses/update.json?include_entities=true",
            &[("Content-Type", "application/x-www-form-urlencoded")],
            "status=Hello%20Ladies%20%2b%20Gentlemen%2c%20a%20signed%20OAuth%20request%21",
        )
        .await;
        let params: Vec<_> = TWITTER.iter().chain(extra).copied().collect();
        let auth = auth(ApiAuthKind::Oauth1, &params);
        apply(&auth, &mut s.subject(), 1_318_622_958, NONCE)
            .await
            .unwrap();
        s
    }

    #[tokio::test]
    async fn twitter_example() {
        let s = twitter(&[]).await;
        let value = s.header("authorization");
        assert!(value.starts_with("OAuth oauth_consumer_key=\"xvz1evFS4wEEPTGEFPHBog\","));
        assert!(
            value.contains("oauth_signature=\"hCtSmYh%2BiHYCEqBWrE7C7hYmtUk%3D\""),
            "{value}"
        );
        assert!(s.masks.text(value).contains("oauth_signature=\"***\""));
    }

    #[tokio::test]
    async fn parameters_in_the_body() {
        let s = twitter(&[("addParamsToHeader", "false")]).await;
        assert_eq!(s.header("authorization"), "");
        let body = String::from_utf8(s.payload.bytes.unwrap().to_vec()).unwrap();
        assert!(body.starts_with("status=Hello%20Ladies"));
        assert!(body.ends_with("&oauth_signature=hCtSmYh%2BiHYCEqBWrE7C7hYmtUk%3D"));
        assert_eq!(s.payload.size, body.len() as u64);
    }

    #[tokio::test]
    async fn other_methods() {
        let s = twitter(&[("signatureMethod", "PLAINTEXT")]).await;
        assert!(s.header("authorization").contains("oauth_signature=\"kAcSOqF21Fu85e7zjz7ZN2U4ZRhfV3WpwPAoE3Z7kBw%26LswwdoUaIvS8ltyTt5jkRh4J50vUPVVHtR2YPi5kE\""));
        let s = twitter(&[("signatureMethod", "HMAC-SHA256")]).await;
        assert!(s.header("authorization").contains("HMAC-SHA256"));
    }
}
