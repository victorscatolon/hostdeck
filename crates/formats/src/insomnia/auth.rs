use crate::assemble::{flag, object, scalar, text};
use crate::common::Notes;
use portopus_core::api::{ApiAuth, ApiAuthKind, ApiNoteCode, ApiValue};
use serde_json::Value;

/// An empty authentication is inherited.
pub(super) fn read(raw: &Value, notes: &mut Notes) -> ApiAuth {
    let kind = text(raw, "type");
    if kind.is_empty() {
        return ApiAuth::default();
    }
    if flag(raw, "disabled") || kind == "none" {
        return ApiAuth {
            kind: ApiAuthKind::None,
            ..ApiAuth::default()
        };
    }
    let mut get = |k: &str| {
        let v = raw.get(k).map(scalar).unwrap_or_default();
        super::template::convert(&v, notes)
    };
    let mut fixed: Vec<(&str, String)> = Vec::new();
    let (kind, names): (ApiAuthKind, &[(&str, &str)]) = match kind {
        "basic" => (
            ApiAuthKind::Basic,
            &[("username", "username"), ("password", "password")],
        ),
        "digest" => (
            ApiAuthKind::Digest,
            &[("username", "username"), ("password", "password")],
        ),
        "ntlm" => (
            ApiAuthKind::Ntlm,
            &[("username", "username"), ("password", "password")],
        ),
        "bearer" | "singleToken" => {
            let prefix = get("prefix");
            if prefix.is_empty() || prefix.eq_ignore_ascii_case("bearer") {
                (ApiAuthKind::Bearer, &[("token", "token")])
            } else {
                // Only a header can have another prefix.
                fixed.push(("key", "Authorization".into()));
                fixed.push(("value", format!("{prefix} {}", get("token"))));
                fixed.push(("in", "header".into()));
                (ApiAuthKind::ApiKey, &[])
            }
        }
        "apikey" => {
            let place = match text(raw, "addTo") {
                "queryParams" => "query",
                "cookie" => {
                    fixed.push(("value", format!("{}={}", get("key"), get("value"))));
                    fixed.push(("key", "Cookie".into()));
                    "header"
                }
                _ => "header",
            };
            fixed.push(("in", place.into()));
            match fixed.len() {
                1 => (ApiAuthKind::ApiKey, &[("key", "key"), ("value", "value")]),
                _ => (ApiAuthKind::ApiKey, &[]),
            }
        }
        "oauth1" => {
            fixed.push(("addParamsToHeader", "true".into()));
            (
                ApiAuthKind::Oauth1,
                &[
                    ("consumerKey", "consumerKey"),
                    ("consumerSecret", "consumerSecret"),
                    ("tokenKey", "token"),
                    ("tokenSecret", "tokenSecret"),
                    ("signatureMethod", "signatureMethod"),
                    ("privateKey", "privateKey"),
                    ("version", "version"),
                    ("nonce", "nonce"),
                    ("timestamp", "timestamp"),
                    ("callback", "callback"),
                    ("verifier", "verifier"),
                    ("realm", "realm"),
                    ("includeBodyHash", "includeBodyHash"),
                ],
            )
        }
        "oauth2" => {
            let grant = match (text(raw, "grantType"), flag(raw, "usePkce")) {
                ("password", _) => "password_credentials",
                ("client_credentials", _) => "client_credentials",
                ("implicit", _) => "implicit",
                (_, true) => "authorization_code_with_pkce",
                _ => "authorization_code",
            };
            fixed.push(("grant_type", grant.into()));
            let place = if flag(raw, "credentialsInBody") {
                "body"
            } else {
                "header"
            };
            fixed.push(("client_authentication", place.into()));
            (
                ApiAuthKind::Oauth2,
                &[
                    ("accessTokenUrl", "accessTokenUrl"),
                    ("authorizationUrl", "authUrl"),
                    ("clientId", "clientId"),
                    ("clientSecret", "clientSecret"),
                    ("scope", "scope"),
                    ("state", "state"),
                    ("username", "username"),
                    ("password", "password"),
                    ("redirectUrl", "redirect_uri"),
                    ("tokenPrefix", "headerPrefix"),
                    ("audience", "audience"),
                    ("resource", "resource"),
                    ("accessToken", "accessToken"),
                    ("refreshToken", "refreshToken"),
                ],
            )
        }
        "hawk" => (
            ApiAuthKind::Hawk,
            &[
                ("id", "authId"),
                ("key", "authKey"),
                ("algorithm", "algorithm"),
                ("ext", "extraData"),
            ],
        ),
        "iam" => (
            ApiAuthKind::AwsV4,
            &[
                ("accessKeyId", "accessKey"),
                ("secretAccessKey", "secretKey"),
                ("sessionToken", "sessionToken"),
                ("region", "region"),
                ("service", "service"),
            ],
        ),
        other => {
            // Without the values, which may be secrets: there is no place to keep them encrypted.
            notes.lossy(ApiNoteCode::UnsupportedAuth, other);
            return ApiAuth {
                kind: ApiAuthKind::Unsupported,
                extra: object([("insomnia", serde_json::json!({"type": other}))]),
                ..ApiAuth::default()
            };
        }
    };
    let named = names.iter().map(|(from, to)| (*to, get(from)));
    let params = named
        .chain(fixed)
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k.to_owned(), ApiValue::plain(v)))
        .collect();
    ApiAuth {
        kind,
        params,
        ..ApiAuth::default()
    }
}
