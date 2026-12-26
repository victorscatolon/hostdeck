//! Turns a request of the screen into the one the engine sends, and into the one the scripts see.
use crate::vars::Resolver;
use portopus_core::api::*;
use portopus_core::{Error, ErrorCode, Result, Secret};
use portopus_http::{Auth, Body, Part, PartContent};
use portopus_script::{ScriptBody, ScriptRequest};
use serde_json::{Map, Value, json};
use std::time::Duration;

/// Authentication in effect: that of the request, of the nearest folder that has one, or of the
/// collection.
pub fn effective_auth(
    request: &ApiAuth,
    folders: &[impl AsRef<ApiFolder>],
    collection: &ApiAuth,
) -> ApiAuth {
    let nearest = folders.iter().rev().map(|f| &f.as_ref().auth);
    std::iter::once(request)
        .chain(nearest)
        .chain(std::iter::once(collection))
        .find(|a| a.kind != ApiAuthKind::Inherit)
        .cloned()
        .unwrap_or(ApiAuth {
            kind: ApiAuthKind::None,
            ..ApiAuth::default()
        })
}

/// Each setting comes from the nearest that defines it.
pub fn effective_settings(
    request: &ApiSettings,
    folders: &[impl AsRef<ApiFolder>],
    collection: &ApiSettings,
) -> ApiSettings {
    let mut out = request.clone();
    let parents = folders.iter().rev().map(|f| &f.as_ref().settings);
    for s in parents.chain(std::iter::once(collection)) {
        out = ApiSettings {
            follow_redirects: out.follow_redirects.or(s.follow_redirects),
            max_redirects: out.max_redirects.or(s.max_redirects),
            keep_method: out.keep_method.or(s.keep_method),
            timeout_ms: out.timeout_ms.or(s.timeout_ms),
            http_version: out.http_version.or(s.http_version),
            cookies: out.cookies.or(s.cookies),
            encode_url: out.encode_url.or(s.encode_url),
        };
    }
    out
}

pub fn options(settings: &ApiSettings) -> portopus_http::Options {
    let default = portopus_http::Options::default();
    portopus_http::Options {
        follow_redirects: settings
            .follow_redirects
            .unwrap_or(default.follow_redirects),
        max_redirects: settings.max_redirects.unwrap_or(default.max_redirects),
        keep_method: settings.keep_method.unwrap_or(default.keep_method),
        timeout: match settings.timeout_ms {
            None => default.timeout,
            Some(0) => None,
            Some(ms) => Some(Duration::from_millis(ms.into())),
        },
        http_version: settings.http_version.unwrap_or(default.http_version),
        encode_url: settings.encode_url.unwrap_or(default.encode_url),
        ..default
    }
}

fn is_hex(bytes: &[u8]) -> bool {
    bytes.len() == 2 && bytes.iter().all(u8::is_ascii_hexdigit)
}

/// Encodes what is not valid in a query, and `extra`. What is already encoded stays.
fn encode(text: &str, extra: &[u8]) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        let typed = *b == b'%' && bytes.get(i + 1..i + 3).is_some_and(is_hex);
        let plain = b.is_ascii_graphic() && !b"\"#<>'%".contains(b) && !extra.contains(b);
        if typed || plain {
            out.push(char::from(*b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Separates the address from `?` on.
fn split_query(url: &str) -> (&str, &str) {
    match url.find(['?', '#']) {
        Some(at) => url.split_at(at),
        None => (url, ""),
    }
}

/// Where the path starts.
fn path_start(url: &str) -> usize {
    let host = url.find("://").map_or(0, |at| at + 3);
    url[host..].find('/').map_or(url.len(), |at| host + at)
}

pub async fn url(vars: &mut Resolver<'_>, request: &ApiRequest, encoded: bool) -> Result<String> {
    let base = vars.text(request.url.trim()).await?;
    if base.trim().is_empty() {
        return Err(Error::invalid("the request has no address").with_detail("noAddress"));
    }
    let (address, rest) = split_query(&base);
    let (origin, path) = address.split_at(path_start(address));
    let mut out = origin.to_owned();
    for (i, segment) in path.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        let variable = segment
            .strip_prefix(':')
            .filter(|n| !n.is_empty())
            .and_then(|name| request.path_vars.iter().find(|v| v.key == name));
        match variable {
            Some(variable) => {
                let value = vars.text(&variable.value).await?;
                // It cannot start the query.
                out.push_str(&value.replace('?', "%3F").replace('#', "%23"));
            }
            None => out.push_str(segment),
        }
    }
    let (mut query, fragment) = match rest.split_once('#') {
        Some((q, f)) => (q.to_owned(), Some(f)),
        None => (rest.to_owned(), None),
    };
    for param in request.query.iter().filter(|p| p.enabled) {
        let key = vars.text(&param.key).await?;
        let value = vars.text(&param.value).await?;
        if key.is_empty() && value.is_empty() {
            continue;
        }
        query.push(match query.as_str() {
            "" => '?',
            _ => '&',
        });
        if encoded {
            query.push_str(&encode(&key, b"&="));
            query.push('=');
            query.push_str(&encode(&value, b"&"));
        } else {
            query.push_str(&format!("{key}={value}"));
        }
    }
    // "?" alone, left by the typed address.
    out.push_str(&query.replacen("?&", "?", 1));
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    Ok(out)
}

async fn headers(vars: &mut Resolver<'_>, list: &[ApiParam]) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    for header in list.iter().filter(|h| h.enabled) {
        let name = vars.text(&header.key).await?.trim().to_owned();
        if !name.is_empty() {
            out.push((name, vars.text(&header.value).await?));
        }
    }
    Ok(out)
}

fn content_type(language: ApiLanguage) -> &'static str {
    match language {
        ApiLanguage::Text => "text/plain",
        ApiLanguage::Json => "application/json",
        ApiLanguage::Xml => "application/xml",
        ApiLanguage::Html => "text/html",
        ApiLanguage::Javascript => "application/javascript",
    }
}

fn no_file(name: &str) -> Error {
    Error::invalid(format!("no file was chosen: {name}")).with_detail("noFile")
}

/// The path as it was chosen. A variable would let whoever sets it, a script for example, choose
/// which file of this computer is sent.
pub fn local_path(path: &str) -> Result<&str> {
    if crate::secrets::has_variable(path) {
        return Err(
            Error::invalid("the path of a file cannot have variables: choose the file")
                .with_detail("filePathVariable"),
        );
    }
    Ok(path)
}

async fn graphql(vars: &mut Resolver<'_>, body: &ApiBody) -> Result<String> {
    let mut out = Map::new();
    out.insert("query".into(), vars.text(&body.graphql_query).await?.into());
    let operation = vars.text(&body.graphql_operation).await?;
    if !operation.trim().is_empty() {
        out.insert("operationName".into(), operation.trim().into());
    }
    let variables = vars.text(&body.graphql_variables).await?;
    if !variables.trim().is_empty() {
        let value: Value = serde_json::from_str(&variables).map_err(|e| {
            Error::invalid(format!(
                "the GraphQL variables are not valid JSON at {}:{}",
                e.line(),
                e.column()
            ))
        })?;
        out.insert("variables".into(), value);
    }
    Ok(Value::Object(out).to_string())
}

/// The body and its default `Content-Type`; that of a form comes from the engine, with the boundary.
async fn body(vars: &mut Resolver<'_>, body: &ApiBody) -> Result<(Body, Option<&'static str>)> {
    Ok(match body.mode {
        ApiBodyMode::None => (Body::None, None),
        ApiBodyMode::Raw => {
            let text = vars.text(&body.raw).await?;
            if text.is_empty() {
                return Ok((Body::None, None));
            }
            (
                Body::Bytes(text.into_bytes()),
                Some(content_type(body.language)),
            )
        }
        ApiBodyMode::UrlEncoded => {
            let mut out = String::new();
            for field in body.url_encoded.iter().filter(|f| f.enabled) {
                let key = vars.text(&field.key).await?;
                let value = vars.text(&field.value).await?;
                if !out.is_empty() {
                    out.push('&');
                }
                let form = |text: &str| crate::secrets::percent(text).replace("%20", "+");
                out.push_str(&format!("{}={}", form(&key), form(&value)));
            }
            (
                Body::Bytes(out.into_bytes()),
                Some("application/x-www-form-urlencoded"),
            )
        }
        ApiBodyMode::FormData => {
            let mut parts = Vec::new();
            for field in body.form.iter().filter(|f| f.enabled) {
                let name = vars.text(&field.key).await?;
                let content_type = match &field.content_type {
                    Some(t) => Some(vars.text(t).await?).filter(|t| !t.trim().is_empty()),
                    None => None,
                };
                if !field.file {
                    let content = PartContent::Text(vars.text(&field.value).await?);
                    parts.push(Part {
                        name,
                        content_type,
                        content,
                    });
                    continue;
                }
                if field.files.iter().all(|f| f.trim().is_empty()) {
                    return Err(no_file(&name));
                }
                for file in field.files.iter().filter(|f| !f.trim().is_empty()) {
                    parts.push(Part {
                        name: name.clone(),
                        content_type: content_type.clone(),
                        content: PartContent::File(local_path(file)?.into()),
                    });
                }
            }
            (Body::Form(parts), None)
        }
        ApiBodyMode::File => {
            let path = body.file_path.as_deref().unwrap_or_default();
            if path.trim().is_empty() {
                return Err(no_file("body"));
            }
            (
                Body::File(local_path(path)?.into()),
                Some("application/octet-stream"),
            )
        }
        ApiBodyMode::Graphql => (
            Body::Bytes(graphql(vars, body).await?.into_bytes()),
            Some("application/json"),
        ),
    })
}

pub async fn auth(vars: &mut Resolver<'_>, auth: &ApiAuth) -> Result<Auth> {
    let mut out = Auth {
        kind: auth.kind,
        ..Auth::default()
    };
    match auth.kind {
        ApiAuthKind::Unsupported => {
            let name = auth.extra.values().find_map(|v| v.get("type")?.as_str());
            let name = name.map(|n| format!(" ({n})")).unwrap_or_default();
            return Err(Error::new(
                ErrorCode::Unsupported,
                format!(
                    "the authentication of this request{name} is not supported, so it was not sent"
                ),
            )
            .with_detail("unsupportedAuth"));
        }
        ApiAuthKind::Inherit | ApiAuthKind::None => {
            out.kind = ApiAuthKind::None;
            return Ok(out);
        }
        _ => {}
    }
    for (name, value) in &auth.params {
        let value = vars.value(value, secret_auth_param(name)).await?;
        out.params.insert(name.clone(), value);
    }
    Ok(out)
}

/// Without options. The authentication and the settings are the ones in effect.
pub async fn request(
    vars: &mut Resolver<'_>,
    request: &ApiRequest,
    effective: &ApiAuth,
    encoded: bool,
) -> Result<portopus_http::Request> {
    let auth = auth(vars, effective).await?;
    let url = url(vars, request, encoded).await?;
    let mut headers = headers(vars, &request.headers).await?;
    let (body, content_type) = match request.kind {
        ApiRequestKind::Http => body(vars, &request.body).await?,
        ApiRequestKind::WebSocket | ApiRequestKind::Grpc => (Body::None, None),
    };
    if let Some(content_type) = content_type
        && !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
    {
        headers.push(("Content-Type".into(), content_type.into()));
    }
    Ok(portopus_http::Request {
        method: vars.text(crate::index::method(request)).await?,
        url,
        headers,
        body,
        auth,
        options: portopus_http::Options::default(),
        mask: Vec::new(),
    })
}

// ---------------------------------------------------------------------------------------------
// Scripts
// ---------------------------------------------------------------------------------------------

const AUTH_NAMES: [(ApiAuthKind, &str); 11] = [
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

/// Values that are secret arrive empty at the script.
fn auth_to_script(auth: &ApiAuth) -> Value {
    let Some((_, name)) = AUTH_NAMES.iter().find(|(kind, _)| *kind == auth.kind) else {
        return Value::Null;
    };
    let params: Vec<Value> = auth
        .params
        .iter()
        .map(|(key, value)| {
            let plain = value.secret_id.is_none()
                && value.credential.is_none()
                && (!secret_auth_param(key) || crate::secrets::has_variable(&value.value));
            let text = if plain { value.value.as_str() } else { "" };
            json!({ "key": key, "value": text, "type": "string" })
        })
        .collect();
    let mut out = Map::new();
    out.insert("type".into(), (*name).into());
    if auth.kind != ApiAuthKind::None {
        out.insert((*name).into(), params.into());
    }
    Value::Object(out)
}

/// `before` fills in the secrets the script did not touch.
fn auth_from_script(value: &Value, before: &ApiAuth) -> Result<ApiAuth> {
    let name = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("noauth");
    let Some((kind, _)) = AUTH_NAMES.iter().find(|(_, n)| *n == name) else {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "a script chose an authentication that is not supported",
        )
        .with_detail(name.chars().take(40).collect::<String>()));
    };
    let mut out = ApiAuth {
        kind: *kind,
        ..ApiAuth::default()
    };
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let mut add = |key: &str, value: &Value| {
        let value = text(value);
        let old = before.params.get(key).filter(|_| before.kind == *kind);
        let value = match old {
            Some(old) if value.is_empty() => old.clone(),
            _ => ApiValue::plain(value),
        };
        out.params.insert(key.to_owned(), value);
    };
    match value.get(name) {
        Some(Value::Array(list)) => {
            for item in list {
                if let Some(key) = item.get("key").and_then(Value::as_str) {
                    add(key, item.get("value").unwrap_or(&Value::Null));
                }
            }
        }
        Some(Value::Object(map)) => map.iter().for_each(|(key, value)| add(key, value)),
        _ => {}
    }
    Ok(out)
}

fn pairs(list: &[ApiParam]) -> Vec<ApiHeader> {
    list.iter()
        .filter(|p| p.enabled)
        .map(|p| ApiHeader {
            name: p.key.clone(),
            value: p.value.clone(),
        })
        .collect()
}
fn params(list: &[ApiHeader]) -> Vec<ApiParam> {
    list.iter()
        .map(|h| ApiParam {
            key: h.name.clone(),
            value: h.value.clone(),
            enabled: true,
            ..ApiParam::default()
        })
        .collect()
}

fn language_name(language: ApiLanguage) -> &'static str {
    match language {
        ApiLanguage::Text => "text",
        ApiLanguage::Json => "json",
        ApiLanguage::Xml => "xml",
        ApiLanguage::Html => "html",
        ApiLanguage::Javascript => "javascript",
    }
}
fn language(name: &str) -> ApiLanguage {
    match name {
        "json" => ApiLanguage::Json,
        "xml" => ApiLanguage::Xml,
        "html" => ApiLanguage::Html,
        "javascript" => ApiLanguage::Javascript,
        _ => ApiLanguage::Text,
    }
}

pub fn to_script(request: &ApiRequest, auth: &ApiAuth) -> ScriptRequest {
    let query: Vec<String> = request
        .query
        .iter()
        .filter(|p| p.enabled)
        .map(|p| format!("{}={}", p.key, p.value))
        .collect();
    let mut url = request.url.clone();
    if !query.is_empty() {
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&query.join("&"));
    }
    let body = &request.body;
    ScriptRequest {
        id: request.id.clone(),
        name: request.name.clone(),
        method: crate::index::method(request).to_owned(),
        url,
        headers: pairs(&request.headers),
        body: match body.mode {
            ApiBodyMode::None => ScriptBody::None,
            ApiBodyMode::Raw => ScriptBody::Raw {
                raw: body.raw.clone(),
                language: language_name(body.language).into(),
            },
            ApiBodyMode::UrlEncoded => ScriptBody::Urlencoded {
                urlencoded: pairs(&body.url_encoded),
            },
            ApiBodyMode::FormData if body.form.iter().any(|f| f.enabled && f.file) => {
                ScriptBody::File
            }
            ApiBodyMode::FormData => ScriptBody::Formdata {
                formdata: body
                    .form
                    .iter()
                    .filter(|f| f.enabled)
                    .map(|f| ApiHeader {
                        name: f.key.clone(),
                        value: f.value.clone(),
                    })
                    .collect(),
            },
            ApiBodyMode::File => ScriptBody::File,
            ApiBodyMode::Graphql => ScriptBody::Graphql {
                query: body.graphql_query.clone(),
                variables: body.graphql_variables.clone(),
            },
        },
        auth: auth_to_script(auth),
    }
}

/// Address as the request keeps it, with the query apart.
fn set_url(request: &mut ApiRequest, url: &str) {
    let (address, query) = url.split_once('?').unwrap_or((url, ""));
    request.url = address.to_owned();
    request.query = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            ApiParam {
                key: key.to_owned(),
                value: value.to_owned(),
                enabled: true,
                ..ApiParam::default()
            }
        })
        .collect();
}

fn set_body(body: &mut ApiBody, changed: &ScriptBody) {
    match changed {
        ScriptBody::File => {}
        ScriptBody::None => body.mode = ApiBodyMode::None,
        ScriptBody::Raw { raw, language: l } => {
            body.mode = ApiBodyMode::Raw;
            body.raw.clone_from(raw);
            body.language = language(l);
        }
        ScriptBody::Urlencoded { urlencoded } => {
            body.mode = ApiBodyMode::UrlEncoded;
            body.url_encoded = params(urlencoded);
        }
        ScriptBody::Formdata { formdata } => {
            body.mode = ApiBodyMode::FormData;
            body.form = formdata
                .iter()
                .map(|h| ApiFormField {
                    key: h.name.clone(),
                    value: h.value.clone(),
                    enabled: true,
                    ..ApiFormField::default()
                })
                .collect();
        }
        ScriptBody::Graphql { query, variables } => {
            body.mode = ApiBodyMode::Graphql;
            body.graphql_query.clone_from(query);
            body.graphql_variables.clone_from(variables);
        }
    }
}

/// Applies only what the script changed.
pub fn apply_script(
    before: &ScriptRequest,
    after: &ScriptRequest,
    request: &mut ApiRequest,
    auth: &mut ApiAuth,
) -> Result<()> {
    if after.method != before.method {
        request.method.clone_from(&after.method);
    }
    if after.url != before.url {
        set_url(request, &after.url);
    }
    if after.headers != before.headers {
        request.headers = params(&after.headers);
    }
    if after.body != before.body {
        set_body(&mut request.body, &after.body);
    }
    if after.auth != before.auth {
        *auth = auth_from_script(&after.auth, auth)?;
    }
    Ok(())
}

/// Request made by a script with `pm.sendRequest`.
pub fn from_script(script: &ScriptRequest) -> Result<(ApiRequest, ApiAuth)> {
    let mut request = ApiRequest {
        name: script.name.clone(),
        method: script.method.clone(),
        headers: params(&script.headers),
        ..ApiRequest::default()
    };
    set_url(&mut request, &script.url);
    set_body(&mut request.body, &script.body);
    if script.body == ScriptBody::File {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "a script cannot send a file",
        ));
    }
    let none = ApiAuth {
        kind: ApiAuthKind::None,
        ..ApiAuth::default()
    };
    let auth = match script.auth.is_null() {
        true => none,
        false => auth_from_script(&script.auth, &none)?,
    };
    Ok((request, auth))
}

/// For the history: as on the screen, without the literals of the fields that are secret.
pub fn without_secrets(request: &ApiRequest) -> ApiRequest {
    let mut out = request.clone();
    for (name, value) in &mut out.auth.params {
        if secret_auth_param(name) && !crate::secrets::has_variable(&value.value) {
            value.value.clear();
        }
    }
    for header in &mut out.headers {
        if crate::secrets::secret_header(&header.key)
            && !crate::secrets::has_variable(&header.value)
        {
            header.value.clear();
        }
    }
    out
}

/// Text of a secret for a field that only takes text.
pub fn expose(value: &Secret) -> String {
    value.expose().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_are_encoded_once() {
        assert_eq!(encode("a b&c=d", b"&"), "a%20b%26c=d");
        assert_eq!(encode("100%", b""), "100%25");
        assert_eq!(encode("a%20b%2", b""), "a%20b%252");
        assert_eq!(encode("ção+\"'", b""), "%C3%A7%C3%A3o+%22%27");
    }

    #[test]
    fn only_what_a_script_changed_is_replaced() {
        let mut request = ApiRequest {
            url: "{{base}}/a".into(),
            query: vec![
                ApiParam {
                    key: "x".into(),
                    value: "a&b".into(),
                    enabled: true,
                    ..ApiParam::default()
                },
                ApiParam {
                    key: "off".into(),
                    ..ApiParam::default()
                },
            ],
            ..ApiRequest::default()
        };
        let mut auth = ApiAuth {
            kind: ApiAuthKind::Bearer,
            params: [(
                "token".to_owned(),
                ApiValue {
                    secret_id: Some("s".into()),
                    ..ApiValue::default()
                },
            )]
            .into(),
            ..ApiAuth::default()
        };
        let before = to_script(&request, &auth);
        assert_eq!(before.url, "{{base}}/a?x=a&b");
        assert_eq!(before.method, "GET");
        assert!(!before.auth.to_string().contains("\"s\""));
        let original = request.clone();
        let mut after = before.clone();
        after.headers.push(ApiHeader {
            name: "X-A".into(),
            value: "1".into(),
        });
        after.auth["bearer"]
            .as_array_mut()
            .unwrap()
            .push(json!({"key": "extra", "value": 1}));
        apply_script(&before, &after, &mut request, &mut auth).unwrap();
        assert_eq!(request.query, original.query);
        assert_eq!(request.headers[0].key, "X-A");
        assert_eq!(auth.params["token"].secret_id.as_deref(), Some("s"));
        assert_eq!(auth.params["extra"].value, "1");
        after.url = "https://y/z?q=1&r".into();
        after.auth = json!({"type": "magic"});
        assert!(apply_script(&before, &after, &mut request, &mut auth).is_err());
        assert_eq!(request.url, "https://y/z");
        assert_eq!(request.query.len(), 2);
    }

    #[test]
    fn the_nearest_authentication_and_setting_win() {
        let folder = |kind, timeout| {
            std::sync::Arc::new(ApiFolder {
                auth: ApiAuth {
                    kind,
                    ..ApiAuth::default()
                },
                settings: ApiSettings {
                    timeout_ms: timeout,
                    ..ApiSettings::default()
                },
                ..ApiFolder::default()
            })
        };
        let folders = [
            folder(ApiAuthKind::Basic, Some(5)),
            folder(ApiAuthKind::Inherit, None),
        ];
        let bearer = ApiAuth {
            kind: ApiAuthKind::Bearer,
            ..ApiAuth::default()
        };
        let own = ApiAuth::default();
        assert_eq!(
            effective_auth(&own, &folders, &bearer).kind,
            ApiAuthKind::Basic
        );
        assert_eq!(
            effective_auth(&own, &folders[1..], &bearer).kind,
            ApiAuthKind::Bearer
        );
        assert_eq!(
            effective_auth(&own, &folders[1..], &own).kind,
            ApiAuthKind::None
        );
        let collection = ApiSettings {
            timeout_ms: Some(9),
            cookies: Some(false),
            ..ApiSettings::default()
        };
        let merged = effective_settings(&ApiSettings::default(), &folders, &collection);
        assert_eq!((merged.timeout_ms, merged.cookies), (Some(5), Some(false)));
        assert_eq!(
            options(&ApiSettings {
                timeout_ms: Some(0),
                ..merged
            })
            .timeout,
            None
        );
    }
}
