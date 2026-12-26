//! Hawk 1.1 (github.com/mozilla/hawk, API.md).
use super::crypto::{Hash, digest, hmac};
use super::{Subject, find, flag, given, param};
use crate::Auth;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use portopus_core::{Error, ErrorCode, Result};

pub(super) async fn apply(auth: &Auth, to: &mut Subject<'_>, now: u64, nonce: &str) -> Result<()> {
    let hash = match param(auth, "algorithm").to_ascii_lowercase().as_str() {
        "" | "sha256" => Hash::Sha256,
        "sha1" => Hash::Sha1,
        _ => {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "this Hawk algorithm is not supported",
            ));
        }
    };
    let id = given(auth, "authId").ok_or_else(|| Error::invalid("Hawk needs an id"))?;
    let now = now.to_string();
    let ts = given(auth, "timestamp").unwrap_or(&now);
    let nonce = given(auth, "nonce").unwrap_or(nonce);
    let ext = param(auth, "extraData")
        .replace('\\', "\\\\")
        .replace('\n', "\\n");
    let mut payload = String::new();
    if flag(auth, "includePayloadHash", false) && to.payload.present {
        let kind = find(to.headers, "Content-Type")
            .and_then(|t| t.split(';').next())
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let body = to.payload.bytes.as_deref().ok_or_else(|| {
            Error::new(
                ErrorCode::Unsupported,
                "Hawk cannot sign a body read from a file",
            )
        })?;
        let mut text = format!("hawk.1.payload\n{kind}\n").into_bytes();
        text.extend(body);
        text.push(b'\n');
        payload = STANDARD.encode(digest(hash, &text));
    }
    let mut signed = format!(
        "hawk.1.header\n{ts}\n{nonce}\n{}\n{}\n{}\n{}\n{payload}\n{ext}\n",
        to.method.to_uppercase(),
        to.target.path,
        to.target.host,
        to.target.port
    );
    let app = given(auth, "app");
    let delegation = param(auth, "delegation").trim();
    if let Some(app) = app {
        signed.push_str(&format!("{app}\n{delegation}\n"));
    }
    let mac = STANDARD.encode(hmac(
        hash,
        param(auth, "authKey").as_bytes(),
        signed.as_bytes(),
    )?);
    let mut value = format!("Hawk id=\"{id}\", ts=\"{ts}\", nonce=\"{nonce}\"");
    let mut add = |name: &str, text: &str| {
        if !text.is_empty() {
            value.push_str(&format!(", {name}=\"{}\"", text.replace('"', "\\\"")));
        }
    };
    add("hash", &payload);
    add("ext", &ext);
    add("mac", &mac);
    if let Some(app) = app {
        add("app", app);
        add("dlg", delegation);
    }
    to.authorization(value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Sample, auth};
    use super::*;
    use portopus_core::api::ApiAuthKind;

    const PARAMS: [(&str, &str); 5] = [
        ("authId", "dh37fgj492je"),
        ("authKey", "werxhqb98rpaxn39848xrunpaw3489ruxnpa98w4rxn"),
        ("algorithm", "sha256"),
        ("extraData", "some-app-ext-data"),
        ("includePayloadHash", "true"),
    ];

    // Both from the documentation of the protocol.
    #[tokio::test]
    async fn documented_examples() {
        let auth = auth(ApiAuthKind::Hawk, &PARAMS);
        let mut s = Sample::new("GET", "http://example.com:8000/resource/1?b=1&a=2", &[], "").await;
        apply(&auth, &mut s.subject(), 1_353_832_234, "j4h3g2")
            .await
            .unwrap();
        assert_eq!(
            s.header("authorization"),
            r#"Hawk id="dh37fgj492je", ts="1353832234", nonce="j4h3g2", ext="some-app-ext-data", mac="6R4rV5iE+NPoym+WwjeHzjAGXUtLNIxmo1vpMofpLAE=""#
        );
        let mut s = Sample::new(
            "POST",
            "http://example.com:8000/resource/1?b=1&a=2",
            &[("Content-Type", "text/plain; charset=x")],
            "Thank you for flying Hawk",
        )
        .await;
        apply(&auth, &mut s.subject(), 1_353_832_234, "j4h3g2")
            .await
            .unwrap();
        assert!(s.header("authorization").contains(
            r#"hash="Yi9LfIIFRtBEPt74PVmbTF/xVAwPn7ub15ePICfgnuY=", ext="some-app-ext-data", mac="aSe1DERmZuRl3pI36/9BdZmnErTw3sNzOOAUlfeKjVw=""#
        ));
    }
}
