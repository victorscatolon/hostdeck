//! What the versions of the format have in common.
use crate::WriteOptions;
use crate::common::{Notes, looks_like_secret, secret_name, secret_out};
use portopus_core::api::{
    ApiAuth, ApiAuthKind, ApiHttpVersion, ApiNoteCode, ApiSettings, ApiVariable, secret_auth_param,
};
use serde_json::{Map, Value, json};

/// Key of `ApiAuth::extra` with the name of an authentication that is not supported.
const TYPE: &str = "type";

const KINDS: [(ApiAuthKind, &str); 11] = [
    (ApiAuthKind::None, "noauth"),
    (ApiAuthKind::Basic, "basic"),
    (ApiAuthKind::Bearer, "bearer"),
    (ApiAuthKind::ApiKey, "apikey"),
    (ApiAuthKind::Digest, "digest"),
    (ApiAuthKind::Oauth1, "oauth1"),
    (ApiAuthKind::Oauth2, "oauth2"),
    (ApiAuthKind::AwsV4, "awsv4"),
    (ApiAuthKind::Hawk, "hawk"),
    (ApiAuthKind::Ntlm, "ntlm"),
    (ApiAuthKind::Jwt, "jwt"),
];

/// An unknown name is kept, with its parameters.
pub fn auth_named(name: &str, notes: &mut Notes) -> ApiAuth {
    let mut auth = ApiAuth::default();
    match KINDS.iter().find(|k| k.1 == name) {
        Some((kind, _)) => auth.kind = *kind,
        None if matches!(name, "inherit" | "") => {}
        None => {
            auth.kind = ApiAuthKind::Unsupported;
            auth.extra
                .insert("postman".into(), json!({ TYPE: name.to_owned() }));
            notes.lossy(ApiNoteCode::UnsupportedAuth, name);
        }
    }
    auth
}

/// `None` for an inherited one, and for one of another program that Postman does not have.
pub fn auth_name(auth: &ApiAuth) -> Option<String> {
    if auth.kind == ApiAuthKind::Unsupported {
        let name = auth.extra.get("postman")?.get(TYPE)?.as_str()?;
        return Some(name.to_owned());
    }
    let kind = KINDS.iter().find(|k| k.0 == auth.kind)?;
    Some(kind.1.to_owned())
}

pub fn is_secret_param(name: &str) -> bool {
    secret_auth_param(name) || secret_name(name)
}

/// Parameters with their values as they go to the file.
pub fn auth_params(auth: &ApiAuth, options: &WriteOptions, notes: &mut Notes) -> Vec<Value> {
    auth.params
        .iter()
        .map(|(key, value)| {
            let text = if is_secret_param(key) || value.secret_id.is_some() {
                secret_out(value, options, key, notes)
            } else {
                value.value.clone()
            };
            json!({"key": key, "value": text})
        })
        .collect()
}

/// Value of a variable as it goes to the file.
pub fn variable_out(v: &ApiVariable, options: &WriteOptions, notes: &mut Notes) -> String {
    let linked = v.value.secret_id.is_some() || v.value.credential.is_some();
    if v.secret || linked {
        secret_out(&v.value, options, &v.key, notes)
    } else {
        v.value.value.clone()
    }
}

pub fn plain_variable_secrets(variables: &[ApiVariable], notes: &mut Notes) {
    for v in variables {
        if !v.secret && looks_like_secret(&v.key, &v.value.value) {
            notes.info(ApiNoteCode::SecretInPlainField, v.key.clone());
        }
    }
}

/// `protocolProfileBehavior` of version 2 and `settings` of version 3 use the same names.
pub fn settings_in(value: Option<&Value>, notes: &mut Notes) -> ApiSettings {
    let get = |name: &str| value.and_then(|v| v.get(name));
    let flag = |name: &str| get(name).and_then(Value::as_bool);
    if flag("strictSSL") == Some(false) {
        notes.skipped(ApiNoteCode::TlsCheckOff, "strictSSL");
    }
    ApiSettings {
        follow_redirects: flag("followRedirects"),
        max_redirects: get("maxRedirects")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok()),
        keep_method: flag("followOriginalHttpMethod"),
        timeout_ms: None,
        http_version: match get("protocolVersion").and_then(Value::as_str) {
            Some("auto") => Some(ApiHttpVersion::Auto),
            Some("http1") => Some(ApiHttpVersion::Http1),
            Some("http2") => Some(ApiHttpVersion::Http2),
            _ => None,
        },
        cookies: flag("disableCookies").map(|off| !off),
        encode_url: flag("disableUrlEncoding").map(|off| !off),
    }
}

pub fn settings_out(settings: &ApiSettings, notes: &mut Notes) -> Map<String, Value> {
    let mut out = Map::new();
    let mut put = |name: &str, value: Option<Value>| {
        if let Some(value) = value {
            out.insert(name.into(), value);
        }
    };
    put(
        "followRedirects",
        settings.follow_redirects.map(Value::from),
    );
    put("maxRedirects", settings.max_redirects.map(Value::from));
    put(
        "followOriginalHttpMethod",
        settings.keep_method.map(Value::from),
    );
    let version = settings.http_version.map(|v| match v {
        ApiHttpVersion::Auto => "auto",
        ApiHttpVersion::Http1 => "http1",
        ApiHttpVersion::Http2 => "http2",
    });
    put("protocolVersion", version.map(Value::from));
    put("disableCookies", settings.cookies.map(|on| (!on).into()));
    put(
        "disableUrlEncoding",
        settings.encode_url.map(|on| (!on).into()),
    );
    if settings.timeout_ms.is_some() {
        notes.lossy(ApiNoteCode::UnsupportedField, "timeout");
    }
    out
}

/// Position of `needle` outside `{{…}}`.
pub fn find_outside(text: &str, needle: &[char]) -> Option<usize> {
    let mut at = 0;
    while let Some(rest) = text.get(at..) {
        let c = rest.chars().next()?;
        if rest.starts_with("{{")
            && let Some(end) = rest.find("}}")
        {
            at += end + 2;
            continue;
        }
        if needle.contains(&c) {
            return Some(at);
        }
        at += c.len_utf8();
    }
    None
}

/// Splits outside `{{…}}`.
pub fn split_outside(text: &str, separator: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = find_outside(rest, &[separator]) {
        out.push(&rest[..at]);
        rest = &rest[at + separator.len_utf8()..];
    }
    out.push(rest);
    out
}

/// Address without query and fragment, and the query. The fragment never goes to the server.
pub fn split_url(raw: &str) -> (&str, Option<&str>) {
    let raw = match find_outside(raw, &['#']) {
        Some(at) => &raw[..at],
        None => raw,
    };
    match find_outside(raw, &['?']) {
        Some(at) => (&raw[..at], Some(&raw[at + 1..])),
        None => (raw, None),
    }
}

/// `a=1&b`, without decoding: the text is what the user sees and edits.
pub fn parse_query(query: &str) -> Vec<portopus_core::api::ApiParam> {
    let pairs = split_outside(query, '&');
    if pairs == [""] {
        return Vec::new();
    }
    pairs
        .into_iter()
        .map(|pair| {
            let (key, value) = match find_outside(pair, &['=']) {
                Some(at) => (&pair[..at], &pair[at + 1..]),
                None => (pair, ""),
            };
            portopus_core::api::ApiParam {
                key: key.into(),
                value: value.into(),
                enabled: true,
                ..Default::default()
            }
        })
        .collect()
}

pub fn join_query(url: &str, query: &[portopus_core::api::ApiParam]) -> String {
    let pairs: Vec<String> = query
        .iter()
        .filter(|p| p.enabled)
        .map(|p| format!("{}={}", p.key, p.value))
        .collect();
    match pairs.is_empty() {
        true => url.to_owned(),
        false => format!("{url}?{}", pairs.join("&")),
    }
}
