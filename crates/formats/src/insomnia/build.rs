use super::{auth, template};
use crate::Document;
use crate::assemble::{
    Assembly, essence, fields, flag, foreign_script, has_header, inherit_headers, list, path_names,
    row, scalar, split_url, stack_headers, text, variable,
};
use crate::common::{
    Budget, MAX_FOLDER_DEPTH, Notes, content_type_of, cut_example, guess_language, language_of,
    looks_like_secret, secret_name,
};
use portopus_core::Result;
use portopus_core::api::{
    ApiAuth, ApiBody, ApiBodyMode, ApiExample, ApiFormField, ApiFormat, ApiGrpc, ApiLanguage,
    ApiNoteCode, ApiParam, ApiRequest, ApiRequestKind, ApiScripts, ApiSettings, ApiVariable,
};
use serde_json::Value;

struct Reader {
    out: Assembly,
    notes: Notes,
    budget: Budget,
}

pub(super) fn collection(format: ApiFormat, root: &Value) -> Result<Document> {
    let mut r = Reader {
        out: Assembly::new(format, text(root, "name")),
        notes: Notes::default(),
        budget: Budget::default(),
    };
    r.out.collection.description = about(root).to_owned();
    r.out.collection.auth = auth::read(auth_of(root), &mut r.notes);
    r.out.collection.scripts = r.scripts(root);
    let headers = r.rows(list(root, "headers"));
    let items = ["collection", "collections"]
        .iter()
        .map(|k| list(root, k))
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    r.items(items, None, &headers, 0)?;
    environments(
        root.get("environments").unwrap_or(&Value::Null),
        "",
        false,
        &mut r.out,
    );
    if !list(root.get("cookieJar").unwrap_or(&Value::Null), "cookies").is_empty() {
        r.notes.skipped(ApiNoteCode::UnsupportedField, "cookies");
    }
    for suite in list(root, "testSuites") {
        r.notes
            .skipped(ApiNoteCode::ForeignScript, text(suite, "name"));
    }
    if root
        .get("spec")
        .is_some_and(|s| s.get("contents").is_some())
    {
        r.notes.skipped(
            ApiNoteCode::UnsupportedField,
            "specification of the document",
        );
    }
    if !list(root, "certificates").is_empty() {
        r.notes.skipped(ApiNoteCode::LocalFile, "certificates");
    }
    let notes = r.notes.into_list();
    let mut out = r.out.finish();
    out.notes.splice(0..0, notes);
    Ok(out)
}

fn about(v: &Value) -> &str {
    match text(v.get("meta").unwrap_or(&Value::Null), "description") {
        "" => text(v, "description"),
        d => d,
    }
}
fn auth_of(v: &Value) -> &Value {
    v.get("authentication").unwrap_or(&Value::Null)
}

/// Nested values take names with dots, as they are used: `{{ _.db.host }}`.
fn flatten(name: &str, value: &Value, depth: usize, out: &mut Vec<(String, String)>) {
    let inner = |k: &str| match name {
        "" => k.to_owned(),
        n => format!("{n}.{k}"),
    };
    // One environment is not a place for a million variables.
    if out.len() >= 10_000 {
        return;
    }
    match value {
        Value::Object(o) if depth < 16 => {
            for (k, v) in o {
                flatten(&inner(k), v, depth + 1, out);
            }
        }
        Value::Array(a) if depth < 16 => {
            out.push((name.to_owned(), value.to_string()));
            for (i, v) in a.iter().enumerate() {
                flatten(&inner(&i.to_string()), v, depth + 1, out);
            }
        }
        v => out.push((name.to_owned(), scalar(v))),
    }
}

fn variables(raw: &Value, notes: &mut Notes) -> Vec<ApiVariable> {
    let hidden: Vec<&str> = list(raw, "confidentialKeys")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let pairs = list(raw, "kvPairData");
    let mut out: Vec<ApiVariable> = Vec::new();
    if pairs.is_empty() {
        let mut flat = Vec::new();
        for key in ["data", "environment"] {
            for (k, v) in fields(raw, key) {
                // Where the encrypted ones are: only the computer that made them can read them.
                if k == "__insomnia_vault" {
                    for name in v.as_object().into_iter().flatten().map(|(k, _)| k) {
                        notes.skipped(ApiNoteCode::SecretLeftOut, name);
                        out.push(ApiVariable {
                            secret: true,
                            ..variable(format!("vault.{name}"), "")
                        });
                    }
                    continue;
                }
                flatten(k, v, 0, &mut flat);
            }
        }
        for (k, v) in flat {
            let top = k.split('.').next().unwrap_or_default();
            let mut row = variable(k.clone(), template::convert(&v, notes));
            row.secret =
                hidden.contains(&top) || secret_name(&k) || looks_like_secret(&k, &row.value.value);
            out.push(row);
        }
        return out;
    }
    for p in pairs {
        let name = text(p, "name");
        let secret = text(p, "type") == "secret";
        if secret {
            notes.skipped(ApiNoteCode::SecretLeftOut, name);
        }
        let mut row = match secret {
            true => variable(format!("vault.{name}"), ""),
            false => variable(name, template::convert(text(p, "value"), notes)),
        };
        row.enabled = p.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        row.secret =
            secret || flag(p, "isConfidential") || hidden.contains(&name) || secret_name(name);
        out.push(row);
    }
    out
}

/// The base goes to the collection, as all the others inherit from it; `alone`, to an environment.
pub(super) fn environments(raw: &Value, name: &str, alone: bool, out: &mut Assembly) {
    let mut notes = Notes::default();
    let base = variables(raw, &mut notes);
    if alone {
        let name = match (text(raw, "name"), name) {
            ("" | "Base Environment", n) if !n.is_empty() => n,
            ("", _) => "Insomnia",
            (n, _) => n,
        };
        out.environment(name, base);
    } else {
        base.into_iter().for_each(|v| out.variable(v));
    }
    for e in list(raw, "subEnvironments") {
        let rows = variables(e, &mut notes);
        let color = Some(text(e, "color")).filter(|c| !c.is_empty());
        let color = color.map(str::to_owned);
        out.environment(text(e, "name"), rows).color = color;
    }
    for n in notes.into_list() {
        out.note(n.level, n.code, n.place, n.detail);
    }
}

/// `insomnia.` members that `pm` has with the same meaning.
const SAME: [&str; 12] = [
    "test",
    "expect",
    "response",
    "request",
    "environment",
    "variables",
    "collectionVariables",
    "globals",
    "iterationData",
    "sendRequest",
    "cookies",
    "info",
];

/// The API of Insomnia copies the one of Postman. `None` if the script uses something else.
fn compatible(source: &str) -> Option<String> {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find("insomnia") {
        let before = rest[..at].chars().next_back();
        let after = &rest[at + "insomnia".len()..];
        out.push_str(&rest[..at]);
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
        let inside = before.is_some_and(|c| word(c) || matches!(c, '.' | '\'' | '"' | '/' | '-'));
        if inside || after.starts_with(|c| word(c) || c == '-') {
            out.push_str("insomnia");
            rest = after;
            continue;
        }
        let member = after.trim_start().strip_prefix('.')?.trim_start();
        let end = member.find(|c| !word(c)).unwrap_or(member.len());
        if !SAME.contains(&&member[..end]) {
            return None;
        }
        out.push_str("pm");
        rest = after;
    }
    out.push_str(rest);
    // The other modules it offers have no equivalent.
    (!out.contains("require(")).then_some(out)
}

impl Reader {
    fn t(&mut self, text: &str) -> String {
        template::convert(text, &mut self.notes)
    }

    fn script(&mut self, source: &str, when: &str) -> String {
        if source.trim().is_empty() {
            return String::new();
        }
        compatible(source).unwrap_or_else(|| {
            self.notes.lossy(ApiNoteCode::ForeignScript, when);
            foreign_script("Insomnia", source)
        })
    }

    fn scripts(&mut self, raw: &Value) -> ApiScripts {
        let s = raw.get("scripts").unwrap_or(&Value::Null);
        ApiScripts {
            pre_request: self.script(text(s, "preRequest"), "pre-request"),
            test: self.script(text(s, "afterResponse"), "after-response"),
        }
    }

    fn rows(&mut self, raw: &[Value]) -> Vec<ApiParam> {
        raw.iter()
            .filter(|p| !text(p, "name").is_empty() || p.get("value").is_some_and(|v| v != ""))
            .map(|p| ApiParam {
                key: self.t(text(p, "name")),
                value: self.t(&scalar(p.get("value").unwrap_or(&Value::Null))),
                enabled: !flag(p, "disabled"),
                description: text(p, "description").to_owned(),
            })
            .collect()
    }

    fn items(
        &mut self,
        items: &[Value],
        parent: Option<String>,
        headers: &[ApiParam],
        depth: usize,
    ) -> Result<()> {
        // Not sorted here: version 5 writes the list in the order it shows.
        for item in items {
            self.budget.take()?;
            let name = text(item, "name");
            self.notes.enter(name);
            if item.get("children").is_some() && depth < MAX_FOLDER_DEPTH {
                let auth = auth::read(auth_of(item), &mut self.notes);
                let scripts = self.scripts(item);
                let own = self.rows(list(item, "headers"));
                let vars = variables(item, &mut self.notes);
                let folder = self.out.folder(parent.clone(), name);
                folder.description = about(item).to_owned();
                folder.auth = auth;
                folder.scripts = scripts;
                folder.variables = vars;
                let id = folder.id.clone();
                let all = stack_headers(headers, own);
                self.items(list(item, "children"), Some(id), &all, depth + 1)?;
            } else {
                self.request(item, parent.clone(), headers);
            }
            self.notes.leave();
        }
        Ok(())
    }

    fn request(&mut self, raw: &Value, folder: Option<String>, inherited: &[ApiParam]) {
        let id = text(raw.get("meta").unwrap_or(&Value::Null), "id");
        let kind = match (text(raw, "kind"), id) {
            ("socketio_request", _) => "Socket.IO",
            (_, i) if i.starts_with("socketio-req") => "Socket.IO",
            (_, i) if i.starts_with("mcp-req") => "MCP",
            _ => "",
        };
        if !kind.is_empty() {
            self.notes.skipped(ApiNoteCode::UnsupportedRequest, kind);
            return;
        }
        let grpc = text(raw, "kind") == "grpc_request"
            || id.starts_with("greq")
            || raw.get("protoMethodName").is_some();
        let socket = text(raw, "kind") == "websocket_request"
            || id.starts_with("ws-req")
            || (raw.get("method").is_none()
                && ["ws://", "wss://"]
                    .iter()
                    .any(|s| text(raw, "url").starts_with(s)));
        let full = self.t(text(raw, "url"));
        let (url, mut query) = split_url(&full);
        query.extend(self.rows(list(raw, "parameters")));
        let auth: ApiAuth = auth::read(auth_of(raw), &mut self.notes);
        let mut request = ApiRequest {
            name: match text(raw, "name") {
                "" => url.clone(),
                n => n.to_owned(),
            },
            description: about(raw).to_owned(),
            method: text(raw, "method").to_owned(),
            url,
            query,
            headers: self.rows(list(raw, "headers")),
            auth,
            scripts: self.scripts(raw),
            settings: settings(raw),
            ..ApiRequest::default()
        };
        let given = self.rows(list(raw, "pathParameters"));
        for name in path_names(&request.url) {
            if !request.path_vars.iter().any(|p| p.key == name) {
                let value = given.iter().find(|p| p.key == name);
                let value = value.map(|p| p.value.clone()).unwrap_or_default();
                request.path_vars.push(row(name, value, true));
            }
        }
        inherit_headers(&mut request.headers, inherited);
        let body = raw.get("body").unwrap_or(&Value::Null);
        if grpc {
            self.grpc(raw, body, &mut request);
        } else if socket {
            request.kind = ApiRequestKind::WebSocket;
            let message = self.t(text(body, "value"));
            request.body = raw_body(&message, guess_language(&message));
        } else {
            self.body(body, &mut request);
        }
        self.notes.plain_secrets(&request.headers);
        self.notes.plain_secrets(&request.query);
        let id = self.out.request(folder, request);
        for e in list(raw, "examples") {
            self.example(e, &id);
        }
    }

    fn example(&mut self, raw: &Value, request: &str) {
        let r = raw.get("response").unwrap_or(&Value::Null);
        let headers = self.rows(list(r, "headers"));
        let media = crate::assemble::header(&headers, "content-type").to_owned();
        let body = cut_example(text(r, "body").to_owned(), &mut self.notes);
        let status = r
            .get("statusCode")
            .and_then(Value::as_u64)
            .and_then(|n| u16::try_from(n).ok())
            .unwrap_or(200);
        self.out.example(
            request,
            "",
            ApiExample {
                name: text(raw, "name").to_owned(),
                status,
                status_text: text(r, "statusMessage").to_owned(),
                language: match media.is_empty() {
                    true => guess_language(&body),
                    false => language_of(&media),
                },
                headers,
                body,
                ..ApiExample::default()
            },
        );
    }

    fn grpc(&mut self, raw: &Value, body: &Value, request: &mut ApiRequest) {
        request.kind = ApiRequestKind::Grpc;
        request.method = String::new();
        let metadata = self.rows(list(raw, "metadata"));
        request.headers.splice(0..0, metadata);
        let full = text(raw, "protoMethodName").trim_start_matches('/');
        let (service, method) = full.split_once('/').unwrap_or(("", full));
        let reflection = raw.get("reflectionApi").is_some_and(|r| flag(r, "enabled"));
        let proto = !text(raw, "protoFileId").is_empty() && !reflection;
        if proto {
            self.notes.lossy(ApiNoteCode::LocalFile, ".proto");
        }
        request.grpc = ApiGrpc {
            service: service.to_owned(),
            method: method.to_owned(),
            reflection: !proto,
            message: self.t(text(body, "text")),
            tls: request.url.starts_with("grpcs://"),
            ..ApiGrpc::default()
        };
        for scheme in ["grpcs://", "grpc://"] {
            if let Some(rest) = request.url.strip_prefix(scheme) {
                request.url = rest.to_owned();
            }
        }
    }

    fn body(&mut self, raw: &Value, request: &mut ApiRequest) {
        let media = text(raw, "mimeType").to_owned();
        let kind = essence(&media);
        let file = text(raw, "fileName");
        match kind.as_str() {
            "application/x-www-form-urlencoded" if raw.get("params").is_some() => {
                request.body.mode = ApiBodyMode::UrlEncoded;
                request.body.url_encoded = self.rows(list(raw, "params"));
            }
            "multipart/form-data" => {
                request.body.mode = ApiBodyMode::FormData;
                for p in list(raw, "params") {
                    let name = self.t(text(p, "name"));
                    let is_file = text(p, "type") == "file";
                    if is_file && !text(p, "fileName").is_empty() {
                        self.notes.lossy(ApiNoteCode::LocalFile, name.clone());
                    }
                    let value = match is_file {
                        true => String::new(),
                        false => self.t(&scalar(p.get("value").unwrap_or(&Value::Null))),
                    };
                    // The path is of another computer: it has to be chosen again.
                    request.body.form.push(ApiFormField {
                        key: name,
                        value,
                        file: is_file,
                        enabled: !flag(p, "disabled"),
                        description: text(p, "description").to_owned(),
                        ..ApiFormField::default()
                    });
                }
            }
            "application/graphql" => self.graphql(text(raw, "text"), request),
            _ if !file.is_empty() => {
                request.body.mode = ApiBodyMode::File;
                self.notes.lossy(ApiNoteCode::LocalFile, "body");
            }
            _ => {
                let content = self.t(text(raw, "text"));
                if content.is_empty() && kind.is_empty() {
                    return;
                }
                let language = match media.is_empty() {
                    true => guess_language(&content),
                    false => language_of(&media),
                };
                request.body = raw_body(&content, language);
            }
        }
        let own = request.body.mode == ApiBodyMode::File
            || (request.body.mode == ApiBodyMode::Raw
                && content_type_of(request.body.language) != Some(kind.as_str()));
        if own && !media.is_empty() && !has_header(&request.headers, "content-type") {
            request.headers.push(row("Content-Type", media, true));
        }
    }

    /// The text is the JSON that is sent, but the templates in it may make it invalid.
    fn graphql(&mut self, raw: &str, request: &mut ApiRequest) {
        let Ok(v) = serde_json::from_str::<Value>(raw) else {
            let content = self.t(raw);
            request.body = raw_body(&content, ApiLanguage::Json);
            return;
        };
        let variables = match v.get("variables") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(other) => crate::assemble::pretty(other),
        };
        request.body.mode = ApiBodyMode::Graphql;
        request.body.graphql_query = self.t(text(&v, "query"));
        request.body.graphql_variables = self.t(&variables);
        request.body.graphql_operation = text(&v, "operationName").to_owned();
    }
}

fn raw_body(raw: &str, language: ApiLanguage) -> ApiBody {
    ApiBody {
        mode: ApiBodyMode::Raw,
        raw: raw.to_owned(),
        language,
        ..ApiBody::default()
    }
}

/// Only what is not the default, so that the rest is inherited.
fn settings(raw: &Value) -> ApiSettings {
    let s = raw.get("settings").unwrap_or(&Value::Null);
    let cookies = s.get("cookies").unwrap_or(&Value::Null);
    let off = |v: &Value, k: &str| v.get(k) == Some(&Value::Bool(false));
    ApiSettings {
        follow_redirects: match text(s, "followRedirects") {
            "on" => Some(true),
            "off" => Some(false),
            _ => None,
        },
        encode_url: off(s, "encodeUrl").then_some(false),
        cookies: (off(cookies, "send") && off(cookies, "store")).then_some(false),
        ..ApiSettings::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_with_the_same_api_run() {
        for (from, to) in [
            (
                "insomnia.test('a', () => insomnia.expect(insomnia.response.code).to.eql(200));",
                Some("pm.test('a', () => pm.expect(pm.response.code).to.eql(200));"),
            ),
            (
                "const s = 'insomnia rocks';",
                Some("const s = 'insomnia rocks';"),
            ),
            ("insomnia.baseEnvironment.set('a', 1)", None),
            ("const i = insomnia;", None),
            ("const c = require('crypto')", None),
        ] {
            assert_eq!(compatible(from).as_deref(), to);
        }
    }
}
