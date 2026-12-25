use super::EXTRA;
use crate::assemble::{object, scalar, text};
use crate::common::Notes;
use hostdeck_core::api::{ApiAuth, ApiAuthKind, ApiNoteCode, ApiValue};
use serde_json::{Map, Value, json};

/// Names there, and here.
type Names = &'static [(&'static str, &'static str)];

const PAIR: Names = &[("username", "username"), ("password", "password")];
const NTLM: Names = &[
    ("username", "username"),
    ("password", "password"),
    ("domain", "domain"),
];
const AWS: Names = &[
    ("accessKeyId", "accessKey"),
    ("secretAccessKey", "secretKey"),
    ("sessionToken", "sessionToken"),
    ("service", "service"),
    ("region", "region"),
];
const API_KEY: Names = &[("key", "key"), ("value", "value"), ("placement", "in")];
const OAUTH1: Names = &[
    ("consumerKey", "consumerKey"),
    ("consumerSecret", "consumerSecret"),
    ("accessToken", "token"),
    ("accessTokenSecret", "tokenSecret"),
    ("callbackUrl", "callback"),
    ("verifier", "verifier"),
    ("signatureMethod", "signatureMethod"),
    ("timestamp", "timestamp"),
    ("nonce", "nonce"),
    ("version", "version"),
    ("realm", "realm"),
];
/// With the pointer to where each one is.
const OAUTH2: Names = &[
    ("/accessTokenUrl", "accessTokenUrl"),
    ("/refreshTokenUrl", "refreshTokenUrl"),
    ("/authorizationUrl", "authUrl"),
    ("/callbackUrl", "redirect_uri"),
    ("/credentials/clientId", "clientId"),
    ("/credentials/clientSecret", "clientSecret"),
    ("/resourceOwner/username", "username"),
    ("/resourceOwner/password", "password"),
    ("/scope", "scope"),
    ("/state", "state"),
];

fn simple(kind: ApiAuthKind) -> Option<(&'static str, Names)> {
    Some(match kind {
        ApiAuthKind::Basic => ("basic", PAIR),
        ApiAuthKind::Digest => ("digest", PAIR),
        ApiAuthKind::Ntlm => ("ntlm", NTLM),
        ApiAuthKind::Bearer => ("bearer", &[("token", "token")]),
        ApiAuthKind::ApiKey => ("apikey", API_KEY),
        ApiAuthKind::AwsV4 => ("awsv4", AWS),
        ApiAuthKind::Oauth1 => ("oauth1", OAUTH1),
        _ => return None,
    })
}

/// Without one, nothing is sent: only the word `inherit` takes the one of the folder.
pub fn read(raw: Option<&Value>, notes: &mut Notes) -> ApiAuth {
    let none = ApiAuth {
        kind: ApiAuthKind::None,
        ..ApiAuth::default()
    };
    let raw = match raw {
        Some(Value::String(s)) if s == "inherit" => return ApiAuth::default(),
        Some(v @ Value::Object(_)) => v,
        _ => return none,
    };
    let mut params: Vec<(&str, String)> = Vec::new();
    let kind = match text(raw, "type") {
        "basic" => ApiAuthKind::Basic,
        "digest" => ApiAuthKind::Digest,
        "ntlm" => ApiAuthKind::Ntlm,
        "bearer" => ApiAuthKind::Bearer,
        "apikey" => ApiAuthKind::ApiKey,
        "awsv4" => {
            if !text(raw, "profileName").is_empty() {
                notes.lossy(ApiNoteCode::LocalFile, "awsv4: profileName");
            }
            ApiAuthKind::AwsV4
        }
        "oauth1" => {
            let key = raw.get("privateKey").unwrap_or(&Value::Null);
            if text(key, "type") == "file" {
                notes.lossy(ApiNoteCode::LocalFile, "oauth1: privateKey");
            } else {
                params.push(("privateKey", text(key, "value").to_owned()));
            }
            let place = text(raw, "placement");
            params.push((
                "addParamsToHeader",
                (place != "query" && place != "body").to_string(),
            ));
            if raw.get("includeBodyHash") == Some(&Value::Bool(true)) {
                params.push(("includeBodyHash", "true".into()));
            }
            ApiAuthKind::Oauth1
        }
        "oauth2" => {
            oauth2(raw, &mut params, notes);
            ApiAuthKind::Oauth2
        }
        "" | "none" => return none,
        other => {
            // Without the values, which may be secrets: there is no place to keep them encrypted.
            notes.lossy(ApiNoteCode::UnsupportedAuth, other);
            return ApiAuth {
                kind: ApiAuthKind::Unsupported,
                extra: object([(EXTRA, json!({"type": other}))]),
                ..ApiAuth::default()
            };
        }
    };
    if let Some((_, names)) = simple(kind) {
        let named = names.iter();
        params.extend(named.map(|(from, to)| (*to, raw.get(from).map(scalar).unwrap_or_default())));
    }
    // An empty prefix is not the same as none: the token goes alone.
    let params = params
        .into_iter()
        .filter(|(k, v)| !v.is_empty() || *k == "headerPrefix");
    ApiAuth {
        kind,
        params: params
            .map(|(k, v)| (k.to_owned(), ApiValue::plain(v)))
            .collect(),
        ..ApiAuth::default()
    }
}

fn oauth2(raw: &Value, params: &mut Vec<(&str, String)>, notes: &mut Notes) {
    let at = |p: &str| raw.pointer(p).map(scalar).unwrap_or_default();
    let pkce = raw.get("pkce").filter(|p| p.is_object());
    let pkce = pkce.filter(|p| !crate::assemble::flag(p, "disabled"));
    let grant = match (text(raw, "flow"), pkce) {
        ("client_credentials", _) => "client_credentials",
        ("resource_owner_password_credentials", _) => "password_credentials",
        ("implicit", _) => "implicit",
        (_, Some(_)) => "authorization_code_with_pkce",
        _ => "authorization_code",
    };
    params.push(("grant_type", grant.into()));
    params.extend(OAUTH2.iter().map(|(from, to)| (*to, at(from))));
    if let Some(p) = pkce {
        params.push(("challengeAlgorithm", text(p, "method").to_owned()));
    }
    let place = match at("/credentials/placement").as_str() {
        "body" => "body",
        _ => "header",
    };
    params.push(("client_authentication", place.into()));
    if raw.pointer("/tokenConfig/placement/query").is_some() {
        params.push(("addTokenTo", "queryParams".into()));
        if !matches!(
            at("/tokenConfig/placement/query").as_str(),
            "" | "access_token"
        ) {
            notes.lossy(
                ApiNoteCode::UnsupportedField,
                "oauth2: tokenConfig.placement",
            );
        }
    } else {
        params.push(("addTokenTo", "header".into()));
        if raw.pointer("/tokenConfig/placement/header").is_some() {
            params.push(("headerPrefix", at("/tokenConfig/placement/header")));
        }
    }
    if at("/tokenConfig/source") == "id_token" {
        notes.lossy(ApiNoteCode::UnsupportedField, "oauth2: tokenConfig.source");
    }
    let more = raw.get("additionalParameters").and_then(Value::as_object);
    if more.is_some_and(|m| {
        m.values()
            .any(|v| v.as_array().is_some_and(|a| !a.is_empty()))
    }) {
        notes.lossy(
            ApiNoteCode::UnsupportedField,
            "oauth2: additionalParameters",
        );
    }
}

/// `None` is an authentication that sends nothing. `secret` gives what goes out for a parameter.
pub fn write(
    auth: &ApiAuth,
    secret: &mut dyn FnMut(&str, &ApiValue) -> String,
    notes: &mut Notes,
) -> Option<Value> {
    let mut get = |name: &str| match auth.params.get(name) {
        Some(v) if hostdeck_core::api::secret_auth_param(name) => secret(name, v),
        Some(v) => v.value.clone(),
        None => String::new(),
    };
    let mut out = Map::new();
    if let Some((name, names)) = simple(auth.kind) {
        out.insert("type".into(), name.into());
        for (theirs, ours) in names {
            let v = get(ours);
            if !v.is_empty() {
                out.insert((*theirs).into(), v.into());
            }
        }
        if auth.kind == ApiAuthKind::ApiKey {
            let place = if get("in") == "query" {
                "query"
            } else {
                "header"
            };
            out.insert("placement".into(), place.into());
        }
        if auth.kind == ApiAuthKind::Oauth1 {
            // The schema has a list of them.
            let known = [
                "HMAC-SHA1",
                "HMAC-SHA256",
                "HMAC-SHA512",
                "RSA-SHA1",
                "RSA-SHA256",
            ];
            let known = [&known[..], &["RSA-SHA512", "PLAINTEXT"]].concat();
            let method = get("signatureMethod");
            if !method.is_empty() && !known.contains(&method.as_str()) {
                notes.lossy(ApiNoteCode::UnsupportedAuth, format!("oauth1: {method}"));
                out.remove("signatureMethod");
            }
            let place = if get("addParamsToHeader") == "false" {
                "query"
            } else {
                "header"
            };
            out.insert("placement".into(), place.into());
            if get("includeBodyHash") == "true" {
                out.insert("includeBodyHash".into(), true.into());
            }
            let key = get("privateKey");
            if !key.is_empty() {
                out.insert("privateKey".into(), json!({"type": "text", "value": key}));
            }
        }
        return Some(out.into());
    }
    match auth.kind {
        ApiAuthKind::Inherit => return Some("inherit".into()),
        ApiAuthKind::None => return None,
        ApiAuthKind::Oauth2 => {}
        kind => {
            notes.lossy(ApiNoteCode::UnsupportedAuth, crate::fill::auth_name(kind));
            return None;
        }
    }
    let grant = get("grant_type");
    let flow = match grant.as_str() {
        "client_credentials" | "implicit" => grant.as_str(),
        "password_credentials" => "resource_owner_password_credentials",
        "" | "authorization_code" | "authorization_code_with_pkce" => "authorization_code",
        other => {
            notes.lossy(ApiNoteCode::UnsupportedAuth, format!("oauth2: {other}"));
            return None;
        }
    };
    // Each flow only accepts its own fields.
    let skip: &[&str] = match flow {
        "client_credentials" => &["authUrl", "redirect_uri", "state", "username", "password"],
        "implicit" => &[
            "accessTokenUrl",
            "refreshTokenUrl",
            "clientSecret",
            "username",
            "password",
        ],
        "authorization_code" => &["username", "password"],
        _ => &["authUrl", "redirect_uri", "state"],
    };
    let mut out = json!({"type": "oauth2", "flow": flow});
    for (pointer, ours) in OAUTH2.iter().filter(|(_, o)| !skip.contains(o)) {
        let v = get(ours);
        if v.is_empty() {
            continue;
        }
        match pointer[1..].split_once('/') {
            Some((group, name)) => out[group][name] = v.into(),
            None => out[&pointer[1..]] = v.into(),
        }
    }
    if flow != "implicit" {
        let place = match get("client_authentication").as_str() {
            "body" => "body",
            _ => "basic_auth_header",
        };
        out["credentials"]["placement"] = place.into();
    }
    if grant == "authorization_code_with_pkce" {
        out["pkce"] = json!({"disabled": false});
        let method = get("challengeAlgorithm");
        if matches!(method.as_str(), "S256" | "plain") {
            out["pkce"]["method"] = method.into();
        }
    }
    let place = match get("addTokenTo").as_str() {
        "queryParams" => json!({"query": "access_token"}),
        _ => {
            let prefix = match auth.params.get("headerPrefix") {
                Some(p) => p.value.trim(),
                None => "Bearer",
            };
            json!({"header": prefix})
        }
    };
    out["tokenConfig"] = json!({"placement": place});
    Some(out)
}
