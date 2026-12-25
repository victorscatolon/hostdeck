//! Authentication of a request. The names of the parameters are those of the Postman collection
//! format, v2.1 (key "auth"). Booleans are "true" and "false".
//!
//! | Kind | Parameters |
//! |---|---|
//! | `Basic` | `username`, `password` |
//! | `Bearer` | `token` |
//! | `ApiKey` | `key`, `value`, `in`: "header" (default) or "query" |
//! | `Digest` | `username`, `password`, `disableRetryRequest`; to answer without a challenge: `realm`, `nonce`, `algorithm`, `qop`, `nonceCount`, `clientNonce`, `opaque` |
//! | `Oauth1` | `consumerKey`, `consumerSecret`, `token`, `tokenSecret`, `signatureMethod`, `privateKey`, `timestamp`, `nonce`, `version`, `realm`, `callback`, `verifier`, `addParamsToHeader`, `addEmptyParamsToSign`, `includeBodyHash`, `disableHeaderEncoding` |
//! | `Oauth2` | `accessToken`, `headerPrefix`, `addTokenTo`: "header" (default) or "queryParams"; the ones that obtain the token are in [`crate::oauth2`] |
//! | `AwsV4` | `accessKey`, `secretKey`, `sessionToken`, `region`, `service`, `addAuthDataToQuery` |
//! | `Hawk` | `authId`, `authKey`, `algorithm`: "sha256" (default) or "sha1", `nonce`, `timestamp`, `extraData`, `app`, `delegation`, `includePayloadHash` |
//! | `Ntlm` | `username` (also as `DOMAIN\user`), `password`, `domain`, `workstation`, `disableRetryRequest` |
//! | `Jwt` | `algorithm`: HS, RS, PS or ES with 256, 384 or 512, `secret`, `isSecretBase64Encoded`, `privateKey`, `passphrase` (of the key), `payload`, `header`, `headerPrefix`, `addTokenTo`: "header" (default) or "queryParam", `queryParamKey` (default "token") |
mod aws;
mod challenge;
mod crypto;
pub(crate) mod digest;
mod hawk;
mod jwt;
pub(crate) mod ntlm;
mod oauth1;

use crate::Auth;
use crate::address::{Target, encode_component};
use crate::mask::Masks;
use crate::payload::Payload;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hostdeck_core::api::{ApiAuthKind, secret_auth_param};
use hostdeck_core::{Error, ErrorCode, Result};

/// The request to authenticate, already with the other headers.
pub(crate) struct Subject<'a> {
    pub method: &'a str,
    pub target: &'a mut Target,
    pub headers: &'a mut Vec<(String, String)>,
    pub payload: &'a mut Payload,
    pub masks: &'a mut Masks,
}

impl Subject<'_> {
    /// The header written by the user wins.
    fn header(&mut self, name: &str, value: String) {
        if !has(self.headers, name) {
            self.headers.push((name.into(), value));
        }
    }
    fn authorization(&mut self, value: String) {
        if let Some((_, token)) = value.split_once(' ')
            && !token.contains([' ', '='])
        {
            self.masks.add(token);
        }
        self.header("Authorization", value);
    }
}

pub(crate) fn has(headers: &[(String, String)], name: &str) -> bool {
    find(headers, name).is_some()
}

pub(crate) fn find<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

pub(crate) fn param<'a>(auth: &'a Auth, name: &str) -> &'a str {
    auth.params.get(name).map_or("", |v| v.expose())
}

pub(crate) fn flag(auth: &Auth, name: &str, default: bool) -> bool {
    match param(auth, name).trim() {
        "" => default,
        value => value.eq_ignore_ascii_case("true"),
    }
}

/// `None` when it is missing or empty.
fn given<'a>(auth: &'a Auth, name: &str) -> Option<&'a str> {
    Some(param(auth, name).trim()).filter(|v| !v.is_empty())
}

pub(crate) fn mask(auth: &Auth, masks: &mut Masks) {
    for (name, value) in &auth.params {
        if secret_auth_param(name) || matches!(name.as_str(), "passphrase" | "code_verifier") {
            masks.add(value.expose());
        }
    }
}

/// Adds what does not depend on an answer of the server. Digest and NTLM are in their modules.
pub(crate) async fn apply(auth: &Auth, mut to: Subject<'_>) -> Result<()> {
    match auth.kind {
        // `Inherit` is only the default of a request without authentication.
        ApiAuthKind::None | ApiAuthKind::Inherit | ApiAuthKind::Digest | ApiAuthKind::Ntlm => {}
        ApiAuthKind::Basic => {
            let pair = format!("{}:{}", param(auth, "username"), param(auth, "password"));
            to.authorization(format!("Basic {}", STANDARD.encode(pair)));
        }
        ApiAuthKind::Bearer => {
            if let Some(token) = given(auth, "token") {
                to.authorization(format!("Bearer {token}"));
            }
        }
        ApiAuthKind::ApiKey => {
            let Some(key) = given(auth, "key") else {
                return Err(Error::invalid("the API key has no name"));
            };
            let value = param(auth, "value");
            if param(auth, "in") == "query" {
                // A redirect may already bring it.
                let pair = format!("{}={}", encode_component(key), encode_component(value));
                if !to.target.query().split('&').any(|p| p == pair) {
                    to.target.add_query(key, value);
                }
            } else {
                to.header(key, value.trim().to_owned());
            }
        }
        ApiAuthKind::Oauth2 => {
            let token = given(auth, "accessToken").ok_or_else(|| {
                Error::new(ErrorCode::AuthFailed, "there is no OAuth 2.0 token yet")
            })?;
            place(&mut to, auth, token, "queryParams", "access_token");
        }
        ApiAuthKind::Jwt => {
            let token = jwt::token(auth)?;
            let key = given(auth, "queryParamKey").unwrap_or("token");
            place(&mut to, auth, &token, "queryParam", key);
        }
        ApiAuthKind::Oauth1 => oauth1::apply(auth, &mut to, now(), &nonce()?).await?,
        ApiAuthKind::AwsV4 => aws::apply(auth, &mut to, now()).await?,
        ApiAuthKind::Hawk => hawk::apply(auth, &mut to, now(), &nonce()?).await?,
        ApiAuthKind::Unsupported => {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "this kind of authentication is not supported",
            ));
        }
    }
    Ok(())
}

fn place(to: &mut Subject<'_>, auth: &Auth, token: &str, in_query: &str, key: &str) {
    to.masks.add(token);
    if param(auth, "addTokenTo") == in_query {
        to.target.add_query(key, token);
        return;
    }
    let prefix = match auth.params.get("headerPrefix") {
        Some(prefix) => prefix.expose().trim(),
        None => "Bearer",
    };
    to.header(
        "Authorization",
        format!("{prefix} {token}").trim().to_owned(),
    );
}

fn now() -> u64 {
    crate::now() / 1000
}

fn nonce() -> Result<String> {
    Ok(crate::pem::to_hex(crate::payload::random::<8>()?))
}

#[cfg(test)]
pub(crate) fn hostile_challenge(header: &str) {
    challenge::parse([header]);
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use crate::Body;
    use hostdeck_core::Secret;

    pub fn auth(kind: ApiAuthKind, params: &[(&str, &str)]) -> Auth {
        Auth {
            kind,
            params: params
                .iter()
                .map(|(k, v)| ((*k).to_owned(), Secret::new(*v)))
                .collect(),
        }
    }

    pub struct Sample {
        pub method: String,
        pub target: Target,
        pub headers: Vec<(String, String)>,
        pub payload: Payload,
        pub masks: Masks,
    }
    impl Sample {
        pub async fn new(method: &str, url: &str, headers: &[(&str, &str)], body: &str) -> Self {
            let target = Target::parse(url, false, None).unwrap();
            let mut all = vec![("Host".to_owned(), target.authority())];
            all.extend(headers.iter().map(|(k, v)| ((*k).into(), (*v).into())));
            let body = if body.is_empty() {
                Body::None
            } else {
                Body::Bytes(body.into())
            };
            Self {
                method: method.into(),
                target,
                headers: all,
                payload: Payload::new(&body, None).await.unwrap(),
                masks: Masks::default(),
            }
        }
        pub fn subject(&mut self) -> Subject<'_> {
            Subject {
                method: &self.method,
                target: &mut self.target,
                headers: &mut self.headers,
                payload: &mut self.payload,
                masks: &mut self.masks,
            }
        }
        pub fn header(&self, name: &str) -> &str {
            find(&self.headers, name).unwrap_or_default()
        }
    }

    #[tokio::test]
    async fn simple_kinds() {
        let mut s = Sample::new("GET", "http://h/", &[], "").await;
        let basic = auth(
            ApiAuthKind::Basic,
            &[("username", "Aladdin"), ("password", "open sesame")],
        );
        apply(&basic, s.subject()).await.unwrap();
        assert_eq!(
            s.header("authorization"),
            "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="
        );

        let mut s = Sample::new("GET", "http://h/", &[("authorization", "mine")], "").await;
        apply(&basic, s.subject()).await.unwrap();
        assert_eq!(s.header("Authorization"), "mine");

        let mut s = Sample::new("GET", "http://h/?a=1", &[], "").await;
        let key = auth(
            ApiAuthKind::ApiKey,
            &[("key", "k y"), ("value", "s&t"), ("in", "query")],
        );
        apply(&key, s.subject()).await.unwrap();
        assert_eq!(s.target.path, "/?a=1&k%20y=s%26t");

        let mut s = Sample::new("GET", "http://h/", &[], "").await;
        let token = auth(
            ApiAuthKind::Oauth2,
            &[("accessToken", "abc"), ("headerPrefix", "token ")],
        );
        apply(&token, s.subject()).await.unwrap();
        assert_eq!(s.header("Authorization"), "token abc");
        let none = auth(ApiAuthKind::Oauth2, &[]);
        assert!(apply(&none, s.subject()).await.is_err());
        let kind = auth(ApiAuthKind::Unsupported, &[]);
        assert!(apply(&kind, s.subject()).await.is_err());
    }
}
