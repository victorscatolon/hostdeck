//! Collections v2.0 and v2.1, environments and globals: JSON.
//!
//! Each record is written the same way on import and on export; see [`super::patch`] for how the
//! original comes back.
use super::patch::{self, Differ};
use super::shared::*;
use crate::common::*;
use crate::detect::unwrap_envelope;
use crate::{Document, OutFile, WriteOptions};
use hostdeck_core::api::*;
use hostdeck_core::{Error, Result};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};

const EXTRA: &str = "postman2";
const SCHEMA: &str = "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";
const SCHEMA_20: &str = "https://schema.getpostman.com/json/collection/v2.0.0/collection.json";

/// Everything of the document goes out: it is only compared with the original.
const ALL: WriteOptions = WriteOptions {
    secrets: true,
    examples: true,
};

pub(super) fn read_collection(value: &Value, format: ApiFormat) -> Result<Document> {
    let root = unwrap_envelope(value)
        .as_object()
        .ok_or_else(|| Error::invalid("the collection is not an object"))?;
    let mut reader = Reader {
        doc: Document {
            format,
            ..Document::default()
        },
        notes: Notes::default(),
        budget: Budget::default(),
        collection_id: new_id(),
        old: format == ApiFormat::Postman20,
    };
    reader.collection(root)?;
    let mut doc = reader.doc;
    doc.notes = reader.notes.into_list();
    Ok(doc)
}

struct Reader {
    doc: Document,
    notes: Notes,
    budget: Budget,
    collection_id: String,
    /// Version 2.0, where the parameters of an authentication are an object.
    old: bool,
}

impl Reader {
    /// What our record does not have of the original.
    fn residue(&mut self, ours: &Value, theirs: &Value) -> ApiExtra {
        let mut differ = Differ::default();
        let patch = patch::diff(&mut differ, ours, theirs);
        for name in differ.secrets {
            self.notes.lossy(ApiNoteCode::SecretLeftOut, name);
        }
        let mut extra = ApiExtra::new();
        if let Some(patch) = patch {
            extra.insert(EXTRA.into(), patch);
        }
        extra
    }

    fn collection(&mut self, root: &Map<String, Value>) -> Result<()> {
        let mut root = root.clone();
        let items = root.get_mut("item").map(Value::take);
        if items.is_some() {
            root.insert("item".into(), json!([]));
        }
        if self.old {
            upgrade_auth(root.get_mut("auth"));
        }
        let info = root.get("info").and_then(Value::as_object);
        let settings = settings_in(root.get("protocolProfileBehavior"), &mut self.notes);
        let mut c = ApiCollection {
            id: self.collection_id.clone(),
            name: info
                .map(|i| str_field(i, "name"))
                .unwrap_or_default()
                .into(),
            description: description(info.and_then(|i| i.get("description"))),
            variables: self.variables(root.get("variable")),
            auth: self.auth(root.get("auth")),
            scripts: self.scripts(root.get("event")),
            settings,
            ..ApiCollection::default()
        };
        let ours = collection_out(&c, &ALL, &mut Notes::default());
        c.extra = self.residue(&ours, &Value::Object(root));
        self.doc.collection = Some(c);
        self.items(items.as_ref(), None, 0)
    }

    fn items(&mut self, items: Option<&Value>, parent: Option<&str>, depth: usize) -> Result<()> {
        if depth > MAX_FOLDER_DEPTH {
            return Err(Error::invalid("the folders are nested too deeply"));
        }
        let Some(Value::Array(items)) = items else {
            return Ok(());
        };
        for (i, item) in items.iter().enumerate() {
            let Some(map) = item.as_object() else {
                self.notes.skipped(ApiNoteCode::InvalidPart, "item");
                continue;
            };
            self.budget.take()?;
            self.notes.enter(str_field(map, "name"));
            // An empty folder has `item: []`; without either, it is a request without data.
            if map.contains_key("item") && !map.contains_key("request") {
                self.folder(map, parent, sort_at(i), depth)?;
            } else {
                self.request(map, parent, sort_at(i))?;
            }
            self.notes.leave();
        }
        Ok(())
    }

    fn folder(
        &mut self,
        map: &Map<String, Value>,
        parent: Option<&str>,
        sort: f64,
        depth: usize,
    ) -> Result<()> {
        let mut map = map.clone();
        let items = map.insert("item".into(), json!([]));
        if self.old {
            upgrade_auth(map.get_mut("auth"));
        }
        let mut folder = ApiFolder {
            id: new_id(),
            collection_id: self.collection_id.clone(),
            parent_id: parent.map(str::to_owned),
            name: str_field(&map, "name").into(),
            description: description(map.get("description")),
            sort,
            variables: self.variables(map.get("variable")),
            auth: self.auth(map.get("auth")),
            scripts: self.scripts(map.get("event")),
            settings: settings_in(map.get("protocolProfileBehavior"), &mut self.notes),
            extra: ApiExtra::new(),
        };
        let ours = folder_out(&folder, &ALL, &mut Notes::default());
        folder.extra = self.residue(&ours, &Value::Object(map));
        let id = folder.id.clone();
        self.doc.folders.push(folder);
        self.items(items.as_ref(), Some(&id), depth + 1)
    }

    fn request(&mut self, map: &Map<String, Value>, parent: Option<&str>, sort: f64) -> Result<()> {
        let mut map = map.clone();
        let responses = map
            .get_mut("response")
            .filter(|r| r.is_array())
            .map(Value::take);
        if responses.is_some() {
            map.insert("response".into(), json!([]));
        }
        // Without an address it could be anything; a text is only the address.
        let given = map.get("request").cloned().unwrap_or_default();
        let as_text = given.as_str().map(|url| json!({ "url": url }));
        let mut given = as_text.unwrap_or(given);
        if self.old {
            upgrade_auth(given.get_mut("auth"));
            if let Some(auth) = map.get_mut("request").and_then(|r| r.get_mut("auth")) {
                upgrade_auth(Some(auth));
            }
        }
        let empty = Map::new();
        let r = given.as_object().unwrap_or(&empty);
        let (url, query, path_vars) = url_in(r.get("url"));
        let headers = headers_in(r.get("header"));
        self.notes.plain_secrets(&headers);
        self.notes.plain_secrets(&query);
        for (field, name) in [("certificate", "certificate"), ("proxy", "proxy")] {
            if r.get(field).is_some_and(|v| !v.is_null()) {
                self.notes.lossy(ApiNoteCode::UnsupportedField, name);
            }
        }
        if map
            .get("variable")
            .and_then(Value::as_array)
            .is_some_and(|v| !v.is_empty())
        {
            self.notes.lossy(ApiNoteCode::UnsupportedField, "variable");
        }
        let body = self.body(r.get("body"), &headers);
        let own = description(r.get("description"));
        let mut request = ApiRequest {
            id: new_id(),
            collection_id: self.collection_id.clone(),
            folder_id: parent.map(str::to_owned),
            name: str_field(&map, "name").into(),
            description: match own.is_empty() {
                true => description(map.get("description")),
                false => own,
            },
            sort,
            method: match str_field(r, "method") {
                "" => "GET".into(),
                method => method.into(),
            },
            url,
            query,
            path_vars,
            headers,
            body,
            auth: self.auth(r.get("auth")),
            scripts: self.scripts(map.get("event")),
            settings: settings_in(map.get("protocolProfileBehavior"), &mut self.notes),
            ..ApiRequest::default()
        };
        let ours = request_out(&request, &ALL, &mut Notes::default());
        request.extra = self.residue(&ours, &Value::Object(map));
        for (i, response) in list(responses.as_ref()).enumerate() {
            match response.as_object() {
                Some(map) => {
                    self.budget.take()?;
                    self.example(map, &request.id, sort_at(i));
                }
                None => self.notes.skipped(ApiNoteCode::InvalidPart, "response"),
            }
        }
        self.doc.requests.push(request);
        Ok(())
    }

    fn example(&mut self, map: &Map<String, Value>, request_id: &str, sort: f64) {
        let headers = headers_in(map.get("header"));
        let body = map.get("body").and_then(text_of).unwrap_or_default();
        let named = map.get("_postman_previewlanguage").and_then(Value::as_str);
        let mut theirs = map.clone();
        if self.old {
            let original = theirs.get_mut("originalRequest");
            upgrade_auth(original.and_then(|r| r.get_mut("auth")));
        }
        let cut = body.len() > crate::MAX_EXAMPLE;
        if cut {
            // The whole of it must not come back through the patch.
            theirs.shift_remove("body");
        }
        let mut example = ApiExample {
            id: new_id(),
            collection_id: self.collection_id.clone(),
            request_id: request_id.into(),
            name: str_field(map, "name").into(),
            sort,
            status: map
                .get("code")
                .and_then(Value::as_u64)
                .and_then(|c| u16::try_from(c).ok())
                .unwrap_or_default(),
            status_text: str_field(map, "status").into(),
            language: named
                .and_then(language_named)
                .unwrap_or_else(|| language_by(&headers, &body)),
            headers,
            body: String::new(),
            extra: ApiExtra::new(),
        };
        example.body = cut_example(body, &mut self.notes);
        let mut ours = example_out(&example);
        if cut && let Some(map) = ours.as_object_mut() {
            map.shift_remove("body");
        }
        example.extra = self.residue(&ours, &Value::Object(theirs));
        self.doc.examples.push(example);
    }

    fn variables(&mut self, value: Option<&Value>) -> Vec<ApiVariable> {
        let out: Vec<ApiVariable> = list(value)
            .filter_map(Value::as_object)
            .map(|v| variable_in(v, v.get("disabled") != Some(&Value::Bool(true))))
            .collect();
        plain_variable_secrets(&out, &mut self.notes);
        out
    }

    /// `null` and missing are both inherited; no authentication is `noauth`.
    fn auth(&mut self, value: Option<&Value>) -> ApiAuth {
        let Some(map) = value.and_then(Value::as_object) else {
            return ApiAuth::default();
        };
        let name = str_field(map, "type");
        let mut auth = auth_named(name, &mut self.notes);
        for attribute in list(map.get(name)).filter_map(Value::as_object) {
            let value = attribute.get("value").and_then(text_of).unwrap_or_default();
            auth.params
                .insert(str_field(attribute, "key").into(), ApiValue::plain(value));
        }
        auth
    }

    fn scripts(&mut self, value: Option<&Value>) -> ApiScripts {
        let mut out = ApiScripts::default();
        for event in list(value) {
            if event.get("disabled") == Some(&Value::Bool(true)) {
                continue;
            }
            let script = event.get("script");
            if script
                .and_then(|s| s.get("src"))
                .is_some_and(|s| !s.is_null())
            {
                self.notes.skipped(ApiNoteCode::ExternalRef, "script");
            }
            let code = match script.and_then(|s| s.get("exec")) {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(lines)) => {
                    let lines: Vec<&str> = lines.iter().filter_map(Value::as_str).collect();
                    lines.join("\n")
                }
                _ => continue,
            };
            let target = match event.get("listen").and_then(Value::as_str) {
                Some("prerequest") => &mut out.pre_request,
                Some("test") => &mut out.test,
                _ => {
                    self.notes.skipped(ApiNoteCode::UnsupportedField, "event");
                    continue;
                }
            };
            if !target.is_empty() && !code.is_empty() {
                target.push('\n');
            }
            target.push_str(&code);
        }
        out
    }

    fn body(&mut self, value: Option<&Value>, headers: &[ApiParam]) -> ApiBody {
        let mut out = ApiBody::default();
        let Some(map) = value.and_then(Value::as_object) else {
            return out;
        };
        out.raw = map.get("raw").and_then(text_of).unwrap_or_default();
        let named = map
            .get("options")
            .and_then(|o| o.get("raw")?.get("language")?.as_str())
            .and_then(language_named);
        out.language = named.unwrap_or_else(|| match headers_language(headers) {
            Some(language) if map.contains_key("raw") => language,
            _ => ApiLanguage::Text,
        });
        out.url_encoded = list(map.get("urlencoded")).filter_map(param_in).collect();
        self.notes.plain_secrets(&out.url_encoded);
        for field in list(map.get("formdata")).filter_map(Value::as_object) {
            let file = str_field(field, "type") == "file";
            if file && has_path(field.get("src")) {
                self.notes
                    .info(ApiNoteCode::LocalFile, str_field(field, "key"));
            }
            out.form.push(ApiFormField {
                key: field.get("key").and_then(text_of).unwrap_or_default(),
                value: match file {
                    true => String::new(),
                    false => field.get("value").and_then(text_of).unwrap_or_default(),
                },
                file,
                files: Vec::new(),
                content_type: field
                    .get("contentType")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                enabled: field.get("disabled") != Some(&Value::Bool(true)),
                description: description(field.get("description")),
            });
        }
        if let Some(file) = map.get("file")
            && (has_path(file.get("src")) || file.is_string())
        {
            self.notes.info(ApiNoteCode::LocalFile, "body");
        }
        if let Some(Value::Object(graphql)) = map.get("graphql") {
            out.graphql_query = str_field(graphql, "query").into();
            out.graphql_variables = graphql
                .get("variables")
                .and_then(text_of)
                .unwrap_or_default();
            out.graphql_operation = str_field(graphql, "operationName").into();
        }
        out.mode = match map.get("mode").and_then(Value::as_str) {
            _ if map.get("disabled") == Some(&Value::Bool(true)) => ApiBodyMode::None,
            Some("raw") => ApiBodyMode::Raw,
            Some("urlencoded") => ApiBodyMode::UrlEncoded,
            Some("formdata") => ApiBodyMode::FormData,
            Some("file" | "binary") => ApiBodyMode::File,
            Some("graphql") => ApiBodyMode::Graphql,
            None | Some("none" | "") => ApiBodyMode::None,
            Some(other) => {
                self.notes.lossy(ApiNoteCode::UnsupportedBody, other);
                ApiBodyMode::None
            }
        };
        out
    }
}

fn list(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value.and_then(Value::as_array).into_iter().flatten()
}

fn has_path(src: Option<&Value>) -> bool {
    match src {
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        _ => false,
    }
}

fn description(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(map)) => str_field(map, "content").into(),
        _ => String::new(),
    }
}

fn variable_in(v: &Map<String, Value>, enabled: bool) -> ApiVariable {
    let key = v
        .get("key")
        .or_else(|| v.get("id"))
        .or_else(|| v.get("name"));
    ApiVariable {
        key: key.and_then(text_of).unwrap_or_default(),
        value: ApiValue::plain(v.get("value").and_then(text_of).unwrap_or_default()),
        secret: str_field(v, "type") == "secret" || v.get("secret") == Some(&Value::Bool(true)),
        enabled,
        description: description(v.get("description")),
    }
}

fn param_in(value: &Value) -> Option<ApiParam> {
    let map = value.as_object()?;
    let key = map.get("key").or_else(|| map.get("id"));
    Some(ApiParam {
        key: key.and_then(text_of).unwrap_or_default(),
        value: map.get("value").and_then(text_of).unwrap_or_default(),
        enabled: map.get("disabled") != Some(&Value::Bool(true)),
        description: description(map.get("description")),
    })
}

/// A list, or a text with a header per line.
fn headers_in(value: Option<&Value>) -> Vec<ApiParam> {
    let line = |text: &str| {
        let (key, value) = text.split_once(':')?;
        Some(ApiParam {
            key: key.trim().into(),
            value: value.trim().into(),
            enabled: true,
            ..ApiParam::default()
        })
    };
    match value {
        Some(Value::String(text)) => text.lines().filter_map(line).collect(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) => line(text),
                other => param_in(other),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn headers_language(headers: &[ApiParam]) -> Option<ApiLanguage> {
    let header = headers
        .iter()
        .find(|h| h.enabled && h.key.eq_ignore_ascii_case("content-type"))?;
    Some(language_of(&header.value))
}

fn language_by(headers: &[ApiParam], body: &str) -> ApiLanguage {
    headers_language(headers).unwrap_or_else(|| guess_language(body))
}

fn url_in(value: Option<&Value>) -> (String, Vec<ApiParam>, Vec<ApiParam>) {
    let map = match value {
        Some(Value::String(raw)) => {
            let (url, query) = split_url(raw);
            return (
                url.into(),
                query.map(parse_query).unwrap_or_default(),
                Vec::new(),
            );
        }
        Some(Value::Object(map)) => map,
        _ => return Default::default(),
    };
    let built;
    let raw = match str_field(map, "raw") {
        "" => {
            built = build_url(map);
            &built
        }
        raw => raw,
    };
    let (url, query) = split_url(raw);
    let query = match map.get("query") {
        Some(Value::Array(items)) => items.iter().filter_map(param_in).collect(),
        Some(Value::String(text)) => parse_query(text),
        _ => query.map(parse_query).unwrap_or_default(),
    };
    let path_vars = list(map.get("variable")).filter_map(param_in).collect();
    (url.into(), query, path_vars)
}

/// From the parts, when there is no `raw`.
fn build_url(map: &Map<String, Value>) -> String {
    let join = |key: &str, separator: &str| match map.get(key) {
        Some(Value::Array(parts)) => {
            let parts: Vec<String> = parts
                .iter()
                .filter_map(|p| text_of(p.get("value").unwrap_or(p)))
                .collect();
            parts.join(separator)
        }
        Some(other) => text_of(other).unwrap_or_default(),
        None => String::new(),
    };
    let mut out = String::new();
    let protocol = str_field(map, "protocol").trim_end_matches("://");
    if !protocol.is_empty() {
        out = format!("{protocol}://");
    }
    out += &join("host", ".");
    let port = join("port", "");
    if !port.is_empty() {
        out = format!("{out}:{port}");
    }
    let path = join("path", "/");
    if !path.is_empty() {
        out = format!("{out}/{}", path.strip_prefix('/').unwrap_or(&path));
    }
    out
}

/// Version 2.0 has `{"basic": {"username": "x"}}`; 2.1, a list of `{key, value, type}`.
fn upgrade_auth(auth: Option<&mut Value>) {
    for (name, value) in auth.and_then(Value::as_object_mut).into_iter().flatten() {
        if let Value::Object(params) = value
            && name != "type"
        {
            let params = std::mem::take(params);
            *value = params
                .into_iter()
                .map(|(key, value)| json!({"key": key, "value": value, "type": "any"}))
                .collect();
        }
    }
}

fn downgrade_auth(auth: Option<&mut Value>) {
    for value in auth
        .and_then(Value::as_object_mut)
        .into_iter()
        .flat_map(|m| m.values_mut())
    {
        if let Value::Array(params) = value {
            let pair = |p: &mut Value| {
                let map = p.as_object_mut()?;
                Some((
                    map.get("key")?.as_str()?.to_owned(),
                    map.get_mut("value").map(Value::take).unwrap_or_default(),
                ))
            };
            *value = Value::Object(params.iter_mut().filter_map(pair).collect());
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------------------------

fn put_text(map: &mut Map<String, Value>, key: &str, text: &str) {
    if !text.is_empty() {
        map.insert(key.into(), text.into());
    }
}

fn put_list(map: &mut Map<String, Value>, key: &str, list: Vec<Value>) {
    if !list.is_empty() {
        map.insert(key.into(), list.into());
    }
}

/// `event`, `auth`, `variable` and behaviour, which collections and folders share.
fn scope_out(
    map: &mut Map<String, Value>,
    (auth, scripts, settings, variables): (&ApiAuth, &ApiScripts, &ApiSettings, &[ApiVariable]),
    options: &WriteOptions,
    notes: &mut Notes,
) {
    if let Some(auth) = auth_out(auth, options, notes) {
        map.insert("auth".into(), auth);
    }
    put_list(map, "event", events_out(scripts));
    let variables = variables.iter().map(|v| {
        let mut out = Map::new();
        out.insert("key".into(), v.key.clone().into());
        out.insert("value".into(), variable_out(v, options, notes).into());
        if v.secret {
            out.insert("type".into(), "secret".into());
        }
        if !v.enabled {
            out.insert("disabled".into(), true.into());
        }
        put_text(&mut out, "description", &v.description);
        Value::Object(out)
    });
    put_list(map, "variable", variables.collect());
    let settings = settings_out(settings, notes);
    if !settings.is_empty() {
        map.insert("protocolProfileBehavior".into(), settings.into());
    }
}

fn collection_out(c: &ApiCollection, options: &WriteOptions, notes: &mut Notes) -> Value {
    let mut info = Map::new();
    info.insert("name".into(), c.name.clone().into());
    put_text(&mut info, "description", &c.description);
    info.insert("schema".into(), SCHEMA.into());
    let mut out = Map::new();
    out.insert("info".into(), info.into());
    out.insert("item".into(), json!([]));
    let scope = (&c.auth, &c.scripts, &c.settings, c.variables.as_slice());
    scope_out(&mut out, scope, options, notes);
    Value::Object(out)
}

fn folder_out(f: &ApiFolder, options: &WriteOptions, notes: &mut Notes) -> Value {
    let mut out = Map::new();
    out.insert("name".into(), f.name.clone().into());
    out.insert("item".into(), json!([]));
    put_text(&mut out, "description", &f.description);
    let scope = (&f.auth, &f.scripts, &f.settings, f.variables.as_slice());
    scope_out(&mut out, scope, options, notes);
    Value::Object(out)
}

fn auth_out(auth: &ApiAuth, options: &WriteOptions, notes: &mut Notes) -> Option<Value> {
    if auth.kind == ApiAuthKind::Inherit {
        return None;
    }
    let Some(name) = auth_name(auth) else {
        notes.skipped(ApiNoteCode::UnsupportedAuth, "");
        return None;
    };
    let mut out = Map::new();
    out.insert("type".into(), name.clone().into());
    let params: Vec<Value> = auth_params(auth, options, notes)
        .into_iter()
        .map(|mut p| {
            p["type"] = "string".into();
            p
        })
        .collect();
    if !params.is_empty() {
        out.insert(name, params.into());
    }
    Some(Value::Object(out))
}

fn events_out(scripts: &ApiScripts) -> Vec<Value> {
    [
        ("prerequest", &scripts.pre_request),
        ("test", &scripts.test),
    ]
    .into_iter()
    .filter(|(_, code)| !code.is_empty())
    .map(|(listen, code)| {
        let lines: Vec<&str> = code.split('\n').collect();
        json!({"listen": listen, "script": {"exec": lines, "type": "text/javascript"}})
    })
    .collect()
}

fn param_out(p: &ApiParam) -> Value {
    let mut out = Map::new();
    out.insert("key".into(), p.key.clone().into());
    out.insert("value".into(), p.value.clone().into());
    put_text(&mut out, "description", &p.description);
    if !p.enabled {
        out.insert("disabled".into(), true.into());
    }
    Value::Object(out)
}

fn params_out(list: &[ApiParam]) -> Vec<Value> {
    list.iter().map(param_out).collect()
}

fn url_out(r: &ApiRequest) -> Value {
    let mut out = Map::new();
    out.insert("raw".into(), join_query(&r.url, &r.query).into());
    let mut rest = r.url.as_str();
    if let Some((protocol, after)) = rest.split_once("://")
        && !protocol.is_empty()
        && !protocol.contains(['/', '.'])
    {
        out.insert("protocol".into(), protocol.into());
        rest = after;
    }
    let (address, path) = match find_outside(rest, &['/']) {
        Some(at) => (&rest[..at], Some(&rest[at + 1..])),
        None => (rest, None),
    };
    let (host, port) = match split_outside(address, ':').as_slice() {
        [host, port] => (*host, Some(*port)),
        _ => (address, None),
    };
    if !host.is_empty() {
        out.insert("host".into(), split_outside(host, '.').into());
    }
    if let Some(port) = port {
        out.insert("port".into(), port.into());
    }
    if let Some(path) = path {
        out.insert("path".into(), split_outside(path, '/').into());
    }
    put_list(&mut out, "query", params_out(&r.query));
    put_list(&mut out, "variable", params_out(&r.path_vars));
    Value::Object(out)
}

fn body_out(body: &ApiBody) -> Option<Value> {
    let mode = match body.mode {
        ApiBodyMode::None => None,
        ApiBodyMode::Raw => Some("raw"),
        ApiBodyMode::UrlEncoded => Some("urlencoded"),
        ApiBodyMode::FormData => Some("formdata"),
        ApiBodyMode::File => Some("file"),
        ApiBodyMode::Graphql => Some("graphql"),
    };
    let mut out = Map::new();
    if let Some(mode) = mode {
        out.insert("mode".into(), mode.into());
    }
    if !body.raw.is_empty() || mode == Some("raw") {
        out.insert("raw".into(), body.raw.clone().into());
        if body.language != ApiLanguage::Text {
            let name = language_name(body.language);
            out.insert("options".into(), json!({"raw": {"language": name}}));
        }
    }
    if !body.url_encoded.is_empty() || mode == Some("urlencoded") {
        out.insert("urlencoded".into(), params_out(&body.url_encoded).into());
    }
    if !body.form.is_empty() || mode == Some("formdata") {
        out.insert("formdata".into(), body.form.iter().map(field_out).collect());
    }
    if body.file_path.is_some() || mode == Some("file") {
        let file = match &body.file_path {
            Some(path) => json!({ "src": path }),
            None => json!({}),
        };
        out.insert("file".into(), file);
    }
    if !body.graphql_query.is_empty() || mode == Some("graphql") {
        let mut graphql = Map::new();
        graphql.insert("query".into(), body.graphql_query.clone().into());
        graphql.insert("variables".into(), body.graphql_variables.clone().into());
        put_text(&mut graphql, "operationName", &body.graphql_operation);
        out.insert("graphql".into(), graphql.into());
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

fn field_out(f: &ApiFormField) -> Value {
    let mut out = Map::new();
    out.insert("key".into(), f.key.clone().into());
    if f.file {
        out.insert("type".into(), "file".into());
        let src = match f.files.as_slice() {
            [one] => json!(one),
            many => json!(many),
        };
        out.insert("src".into(), src);
    } else {
        out.insert("value".into(), f.value.clone().into());
        out.insert("type".into(), "text".into());
    }
    if let Some(kind) = &f.content_type {
        out.insert("contentType".into(), kind.clone().into());
    }
    put_text(&mut out, "description", &f.description);
    if !f.enabled {
        out.insert("disabled".into(), true.into());
    }
    Value::Object(out)
}

/// The inside of `request`, which an example also has as `originalRequest`.
fn call_out(r: &ApiRequest, options: &WriteOptions, notes: &mut Notes) -> Value {
    let mut out = Map::new();
    if let Some(auth) = auth_out(&r.auth, options, notes) {
        out.insert("auth".into(), auth);
    }
    let method = if r.method.is_empty() {
        "GET"
    } else {
        &r.method
    };
    out.insert("method".into(), method.into());
    out.insert("header".into(), params_out(&r.headers).into());
    if let Some(body) = body_out(&r.body) {
        out.insert("body".into(), body);
    }
    out.insert("url".into(), url_out(r));
    put_text(&mut out, "description", &r.description);
    Value::Object(out)
}

fn request_out(r: &ApiRequest, options: &WriteOptions, notes: &mut Notes) -> Value {
    let mut out = Map::new();
    out.insert("name".into(), r.name.clone().into());
    put_list(&mut out, "event", events_out(&r.scripts));
    let settings = settings_out(&r.settings, notes);
    if !settings.is_empty() {
        out.insert("protocolProfileBehavior".into(), settings.into());
    }
    out.insert("request".into(), call_out(r, options, notes));
    out.insert("response".into(), json!([]));
    Value::Object(out)
}

fn example_out(e: &ApiExample) -> Value {
    let mut out = Map::new();
    out.insert("name".into(), e.name.clone().into());
    put_text(&mut out, "status", &e.status_text);
    if e.status != 0 {
        out.insert("code".into(), e.status.into());
    }
    out.insert(
        "_postman_previewlanguage".into(),
        language_name(e.language).into(),
    );
    out.insert("header".into(), params_out(&e.headers).into());
    out.insert("body".into(), e.body.clone().into());
    Value::Object(out)
}

fn restored(ours: Value, extra: &ApiExtra) -> Value {
    match extra.get(EXTRA) {
        Some(patch) => patch::apply(ours, patch),
        None => ours,
    }
}

enum Node<'a> {
    Folder(&'a ApiFolder),
    Request(&'a ApiRequest),
}

/// Children by the id of their folder, `None` for the root, in order.
fn children(doc: &Document) -> BTreeMap<Option<&str>, Vec<Node<'_>>> {
    let ids: HashSet<&str> = doc.folders.iter().map(|f| f.id.as_str()).collect();
    // Of a folder that no longer exists: to the root, as in the tree of the app.
    fn known<'a>(id: &'a Option<String>, ids: &HashSet<&str>) -> Option<&'a str> {
        id.as_deref().filter(|id| ids.contains(id))
    }
    let mut out: BTreeMap<Option<&str>, Vec<(f64, Node<'_>)>> = BTreeMap::new();
    for f in &doc.folders {
        let entry = (f.sort, Node::Folder(f));
        out.entry(known(&f.parent_id, &ids))
            .or_default()
            .push(entry);
    }
    for r in &doc.requests {
        let entry = (r.sort, Node::Request(r));
        out.entry(known(&r.folder_id, &ids))
            .or_default()
            .push(entry);
    }
    out.into_iter()
        .map(|(id, mut nodes)| {
            nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
            (id, nodes.into_iter().map(|n| n.1).collect())
        })
        .collect()
}

struct Writer<'a> {
    options: &'a WriteOptions,
    children: BTreeMap<Option<&'a str>, Vec<Node<'a>>>,
    examples: BTreeMap<&'a str, Vec<&'a ApiExample>>,
    notes: Notes,
}

impl<'a> Writer<'a> {
    /// Takes the children out, so that a cycle of folders ends.
    fn items(&mut self, parent: Option<&'a str>, depth: usize) -> Vec<Value> {
        let nodes = self.children.remove(&parent).unwrap_or_default();
        if depth > MAX_FOLDER_DEPTH {
            self.notes.skipped(ApiNoteCode::InvalidPart, "item");
            return Vec::new();
        }
        nodes
            .into_iter()
            .map(|node| match node {
                Node::Folder(f) => {
                    self.notes.enter(&f.name);
                    let mut out = restored(folder_out(f, self.options, &mut self.notes), &f.extra);
                    out["item"] = self.items(Some(&f.id), depth + 1).into();
                    self.notes.leave();
                    out
                }
                Node::Request(r) => {
                    self.notes.enter(&r.name);
                    let out = self.request(r);
                    self.notes.leave();
                    out
                }
            })
            .collect()
    }

    fn request(&mut self, r: &ApiRequest) -> Value {
        if r.kind != ApiRequestKind::Http {
            self.notes.lossy(ApiNoteCode::UnsupportedRequest, &r.name);
        }
        let mut out = restored(request_out(r, self.options, &mut self.notes), &r.extra);
        let examples = match self.options.examples {
            true => self.examples.remove(r.id.as_str()).unwrap_or_default(),
            false => Vec::new(),
        };
        if !examples.is_empty() {
            out["response"] = examples
                .into_iter()
                .map(|e| {
                    let mut out = restored(example_out(e), &e.extra);
                    // Postman shows an example with the request it came from.
                    if !e.extra.contains_key(EXTRA)
                        && let Some(map) = out.as_object_mut()
                    {
                        let options = WriteOptions::default();
                        let call = call_out(r, &options, &mut Notes::default());
                        map.insert("originalRequest".into(), call);
                    }
                    out
                })
                .collect();
        }
        out
    }
}

pub(super) fn write_collection(
    doc: &Document,
    options: &WriteOptions,
    old: bool,
) -> Result<(Vec<OutFile>, Vec<ApiConversionNote>)> {
    let c = doc
        .collection
        .as_ref()
        .ok_or_else(|| Error::invalid("there is no collection to export"))?;
    let mut examples: BTreeMap<&str, Vec<&ApiExample>> = BTreeMap::new();
    for e in &doc.examples {
        examples.entry(&e.request_id).or_default().push(e);
    }
    for list in examples.values_mut() {
        list.sort_by(|a, b| a.sort.total_cmp(&b.sort));
    }
    let mut writer = Writer {
        options,
        children: children(doc),
        examples,
        notes: Notes::default(),
    };
    let mut out = restored(collection_out(c, options, &mut writer.notes), &c.extra);
    out["info"]["schema"] = schema_of(&out, old);
    let items = writer.items(None, 0);
    out["item"] = items.into();
    for (used, name) in [
        (!c.proxy.is_empty(), "proxy"),
        (!c.ca_certs.is_empty(), "caCerts"),
        (!c.client_certs.is_empty(), "clientCerts"),
    ] {
        if used {
            writer.notes.skipped(ApiNoteCode::UnsupportedField, name);
        }
    }
    if old {
        downgrade(&mut out, 0);
    }
    let file = OutFile {
        path: format!("{}.postman_collection.json", super::names::safe(&c.name)),
        data: to_json(&out)?,
    };
    Ok((vec![file], writer.notes.into_list()))
}

/// The one of the original, if it is of this version: Postman has used several addresses.
fn schema_of(out: &Value, old: bool) -> Value {
    let (version, usual) = match old {
        true => ("/v2.0.0/", SCHEMA_20),
        false => ("/v2.1.0/", SCHEMA),
    };
    match out["info"]["schema"].as_str() {
        Some(s) if s.contains(version) => s.into(),
        _ => usual.into(),
    }
}

fn downgrade(value: &mut Value, depth: usize) {
    if depth > MAX_FOLDER_DEPTH * 2 {
        return;
    }
    let Some(map) = value.as_object_mut() else {
        return;
    };
    downgrade_auth(map.get_mut("auth"));
    for key in ["request", "originalRequest"] {
        if let Some(inner) = map.get_mut(key) {
            downgrade(inner, depth + 1);
        }
    }
    for key in ["item", "response"] {
        for inner in map
            .get_mut(key)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            downgrade(inner, depth + 1);
        }
    }
}

/// Indented with tabs, as Postman does.
fn to_json(value: &Value) -> Result<Vec<u8>> {
    use serde::Serialize;
    let mut out = Vec::new();
    let format = serde_json::ser::PrettyFormatter::with_indent(b"\t");
    value.serialize(&mut serde_json::Serializer::with_formatter(
        &mut out, format,
    ))?;
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Environments
// ---------------------------------------------------------------------------------------------

pub(super) fn read_environment(value: &Value, format: ApiFormat) -> Result<Document> {
    let root = unwrap_envelope(value)
        .as_object()
        .ok_or_else(|| Error::invalid("the environment is not an object"))?;
    let global = format == ApiFormat::PostmanGlobals;
    let mut notes = Notes::default();
    let variables: Vec<ApiVariable> = list(root.get("values"))
        .filter_map(Value::as_object)
        .take(MAX_ITEMS)
        .map(|v| {
            let off = v.get("enabled") == Some(&Value::Bool(false))
                || v.get("disabled") == Some(&Value::Bool(true));
            variable_in(v, !off)
        })
        .collect();
    notes.enter(str_field(root, "name"));
    plain_variable_secrets(&variables, &mut notes);
    let mut env = ApiEnvironment {
        id: match global {
            true => GLOBALS_ID.into(),
            false => new_id(),
        },
        name: str_field(root, "name").into(),
        global,
        sort: sort_at(0),
        variables,
        ..ApiEnvironment::default()
    };
    let mut differ = Differ::default();
    let ours = environment_out(&env, &ALL, &mut Notes::default());
    if let Some(patch) = patch::diff(&mut differ, &ours, &Value::Object(root.clone())) {
        env.extra.insert(EXTRA.into(), patch);
    }
    for name in differ.secrets {
        notes.lossy(ApiNoteCode::SecretLeftOut, name);
    }
    Ok(Document {
        format,
        environments: vec![env],
        notes: notes.into_list(),
        ..Document::default()
    })
}

fn environment_out(env: &ApiEnvironment, options: &WriteOptions, notes: &mut Notes) -> Value {
    let values: Vec<Value> = env
        .variables
        .iter()
        .map(|v| {
            let mut out = Map::new();
            out.insert("key".into(), v.key.clone().into());
            out.insert("value".into(), variable_out(v, options, notes).into());
            let kind = if v.secret { "secret" } else { "default" };
            out.insert("type".into(), kind.into());
            out.insert("enabled".into(), v.enabled.into());
            put_text(&mut out, "description", &v.description);
            Value::Object(out)
        })
        .collect();
    let scope = if env.global { "globals" } else { "environment" };
    json!({"name": env.name, "values": values, "_postman_variable_scope": scope})
}

pub(super) fn write_environments(
    doc: &Document,
    global: bool,
    options: &WriteOptions,
) -> Result<(Vec<OutFile>, Vec<ApiConversionNote>)> {
    let mut notes = Notes::default();
    let mut names = super::names::Names::default();
    let mut files = Vec::new();
    for env in doc.environments.iter().filter(|e| e.global == global) {
        notes.enter(&env.name);
        let mut out = restored(environment_out(env, options, &mut notes), &env.extra);
        notes.leave();
        if out.get("id").is_none() {
            out["id"] = env.id.clone().into();
        }
        let suffix = match global {
            true => ".postman_globals.json",
            false => ".postman_environment.json",
        };
        files.push(OutFile {
            path: format!("{}{suffix}", names.unique(&env.name)),
            data: to_json(&out)?,
        });
    }
    if files.is_empty() {
        return Err(Error::invalid("there is no environment to export"));
    }
    Ok((files, notes.into_list()))
}
