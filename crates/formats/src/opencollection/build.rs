use super::{EXTRA, auth};
use crate::Document;
use crate::assemble::{
    Assembly, essence, flag, foreign_script, has_header, header, inherit_headers, list, path_names,
    reason, row, scalar, split_url, stack_headers, text, variable,
};
use crate::common::{
    Budget, MAX_FOLDER_DEPTH, Notes, cut_example, guess_language, keep, language_named,
    language_of, looks_like_secret, secret_name,
};
use hostdeck_core::Result;
use hostdeck_core::api::{
    ApiAuthKind, ApiBody, ApiBodyMode, ApiExample, ApiFormField, ApiFormat, ApiGrpc,
    ApiHttpVersion, ApiLanguage, ApiNoteCode, ApiParam, ApiRequest, ApiRequestKind, ApiScripts,
    ApiSettings, ApiVariable,
};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

const NOTHING: &Value = &Value::Null;

struct Reader {
    out: Assembly,
    notes: Notes,
    budget: Budget,
    /// Who the scripts are of.
    program: &'static str,
}

/// `broken`: names of files that could not be read.
pub fn collection(format: ApiFormat, root: &Value, broken: Vec<String>) -> Result<Document> {
    let info = root.get("info").unwrap_or(NOTHING);
    let mut r = Reader {
        out: Assembly::new(format, text(info, "name")),
        notes: Notes::default(),
        budget: Budget::default(),
        program: "Bruno",
    };
    for name in broken {
        r.notes.skipped(ApiNoteCode::InvalidPart, name);
    }
    let docs = root.get("docs").map(about).unwrap_or_default();
    r.out.collection.description = match docs.is_empty() {
        true => text(info, "summary").to_owned(),
        false => docs,
    };
    let request = root.get("request").unwrap_or(NOTHING);
    let mut extra = Map::new();
    for key in ["version", "authors"] {
        if let Some(v) = info.get(key) {
            extra.insert(key.into(), v.clone());
        }
    }
    if let Some(v) = root.get("extensions") {
        extra.insert("extensions".into(), v.clone());
    }
    let defaults = r.defaults(request, &mut extra);
    for v in defaults.variables {
        r.out.variable(v);
    }
    r.out.collection.auth = auth::read(request.get("auth"), &mut r.notes);
    if r.out.collection.auth.kind == ApiAuthKind::Inherit {
        r.out.collection.auth.kind = ApiAuthKind::None;
    }
    r.out.collection.scripts = defaults.scripts;
    r.out.collection.settings = defaults.settings;
    keep(&mut r.out.collection.extra, EXTRA, extra);
    r.config(root.get("config").unwrap_or(NOTHING))?;
    r.items(list(root, "items"), None, &defaults.headers, 0)?;
    let notes = r.notes.into_list();
    let mut out = r.out.finish();
    out.notes.splice(0..0, notes);
    Ok(out)
}

pub fn environment(format: ApiFormat, raw: &Value) -> Result<Document> {
    let mut r = Reader {
        out: Assembly::new(format, ""),
        notes: Notes::default(),
        budget: Budget::default(),
        program: "Bruno",
    };
    r.environments(std::slice::from_ref(raw))?;
    let notes = r.notes.into_list();
    let mut out = r.out.finish_environments();
    out.notes.extend(notes);
    Ok(out)
}

/// A description may be a text or `{content, type}`.
fn about(v: &Value) -> String {
    match v {
        Value::Object(_) => text(v, "content").to_owned(),
        v => scalar(v),
    }
}
fn description(v: &Value) -> String {
    v.get("description").map(about).unwrap_or_default()
}

/// Of several variants, the one marked, or the first.
fn chosen<'a>(v: &'a Value, key: &str) -> &'a Value {
    match v {
        Value::Array(all) => {
            let one = all.iter().find(|x| flag(x, "selected"));
            let one = one.or(all.first()).unwrap_or(NOTHING);
            one.get(key).unwrap_or(NOTHING)
        }
        v => v,
    }
}

#[derive(Default)]
struct Defaults {
    headers: Vec<ApiParam>,
    variables: Vec<ApiVariable>,
    scripts: ApiScripts,
    settings: ApiSettings,
}

/// The scripts as they are kept here, to know on export if they changed.
pub fn scripts(raw: &[Value], program: &str) -> ApiScripts {
    let join = |kinds: &[&str]| {
        let all = raw.iter().filter(|s| kinds.contains(&text(s, "type")));
        let all: Vec<&str> = all
            .map(|s| text(s, "code"))
            .filter(|c| !c.trim().is_empty())
            .collect();
        match all.is_empty() {
            true => String::new(),
            false => foreign_script(program, &all.join("\n\n")),
        }
    };
    ApiScripts {
        pre_request: join(&[
            "before-request",
            "hooks",
            "grpc:before-call-start",
            "grpc:before-message-send",
        ]),
        test: join(&[
            "after-response",
            "tests",
            "grpc:after-message-receive",
            "grpc:after-call-end",
        ]),
    }
}

impl Reader {
    fn rows(&mut self, raw: &[Value]) -> Vec<ApiParam> {
        raw.iter()
            .filter(|p| !text(p, "name").is_empty())
            .map(|p| ApiParam {
                key: text(p, "name").to_owned(),
                value: p.get("value").map(scalar).unwrap_or_default(),
                enabled: !flag(p, "disabled"),
                description: description(p),
            })
            .collect()
    }

    fn variables(&mut self, raw: &[Value]) -> Vec<ApiVariable> {
        raw.iter()
            .filter(|v| !text(v, "name").is_empty())
            .take(10_000)
            .map(|v| {
                let name = text(v, "name");
                // `{type, data}`, or variants with one of them inside.
                let value = chosen(v.get("value").unwrap_or(NOTHING), "value");
                let value = match value {
                    Value::Object(_) => value.get("data").unwrap_or(NOTHING),
                    v => v,
                };
                let hidden = flag(v, "secret");
                if hidden {
                    self.notes.skipped(ApiNoteCode::SecretLeftOut, name);
                }
                let value = if hidden { String::new() } else { scalar(value) };
                ApiVariable {
                    secret: hidden || secret_name(name) || looks_like_secret(name, &value),
                    enabled: !flag(v, "disabled"),
                    description: description(v),
                    ..variable(name, value)
                }
            })
            .collect()
    }

    /// What the collection, folders and requests have in common, except the authentication.
    fn defaults(&mut self, raw: &Value, extra: &mut Map<String, Value>) -> Defaults {
        for (key, code) in [
            ("actions", ApiNoteCode::UnsupportedField),
            ("assertions", ApiNoteCode::UnsupportedField),
        ] {
            let all = list(raw, key);
            if !all.is_empty() {
                self.notes.lossy(code, key);
                extra.insert(key.into(), all.into());
            }
        }
        let source = list(raw, "scripts");
        let own = scripts(source, self.program);
        if !own.pre_request.is_empty() {
            self.notes.lossy(ApiNoteCode::ForeignScript, "pre-request");
        }
        if !own.test.is_empty() {
            self.notes.lossy(ApiNoteCode::ForeignScript, "response");
        }
        if own != ApiScripts::default() {
            extra.insert("scripts".into(), source.into());
        }
        let common = raw.get("settings").unwrap_or(NOTHING);
        Defaults {
            headers: self.rows(list(raw, "headers")),
            variables: self.variables(list(raw, "variables")),
            scripts: own,
            settings: settings(common.get("http").unwrap_or(NOTHING)),
        }
    }

    fn config(&mut self, raw: &Value) -> Result<()> {
        self.environments(list(raw, "environments"))?;
        for c in list(raw, "clientCertificates") {
            // The files are of another computer.
            let detail = format!("certificate: {}", text(c, "domain"));
            self.notes.skipped(ApiNoteCode::LocalFile, detail);
        }
        let protobuf = raw.get("protobuf").unwrap_or(NOTHING);
        if !list(protobuf, "protoFiles").is_empty() {
            self.notes.skipped(ApiNoteCode::LocalFile, ".proto");
        }
        let proxy = raw.get("proxy").unwrap_or(NOTHING);
        let c = proxy.get("config").unwrap_or(NOTHING);
        let host = text(c, "hostname");
        if flag(proxy, "disabled") || flag(proxy, "inherit") || host.is_empty() {
            return Ok(());
        }
        let port = c.get("port").map(scalar).unwrap_or_default();
        let port = if port.is_empty() {
            port
        } else {
            format!(":{port}")
        };
        let protocol = match text(c, "protocol") {
            "" => "http",
            p => p,
        };
        self.out.collection.proxy = format!("{protocol}://{host}{port}");
        let auth = c.get("auth").unwrap_or(NOTHING);
        if !text(auth, "username").is_empty() && !flag(auth, "disabled") {
            self.notes.skipped(ApiNoteCode::SecretLeftOut, "proxy");
        }
        if !text(c, "bypassProxy").is_empty() {
            self.notes
                .lossy(ApiNoteCode::UnsupportedField, "proxy: bypassProxy");
        }
        Ok(())
    }

    fn environments(&mut self, raw: &[Value]) -> Result<()> {
        let named: HashMap<&str, &Value> = raw.iter().map(|e| (text(e, "name"), e)).collect();
        for e in raw {
            self.budget.take()?;
            self.notes.enter(text(e, "name"));
            let mut rows = self.variables(list(e, "variables"));
            // The ones it is based on, from the nearest.
            let mut pending = bases(e);
            let mut seen = vec![text(e, "name")];
            let mut keys: HashSet<String> = rows.iter().map(|r| r.key.clone()).collect();
            while let Some(name) = pending.pop() {
                let base = named.get(name);
                let Some(base) = base.filter(|_| !seen.contains(&name) && seen.len() < 16) else {
                    continue;
                };
                seen.push(name);
                for v in self.variables(list(base, "variables")) {
                    // A large one, used by many, would grow without end.
                    self.budget.take()?;
                    if keys.insert(v.key.clone()) {
                        rows.push(v);
                    }
                }
                pending.extend(bases(base));
            }
            for (key, code) in [
                ("externalSecrets", ApiNoteCode::SecretLeftOut),
                ("dotEnvFilePath", ApiNoteCode::LocalFile),
            ] {
                if e.get(key).is_some_and(|v| !v.is_null()) {
                    self.notes.skipped(code, key);
                }
            }
            let color = Some(text(e, "color")).filter(|c| !c.is_empty());
            self.out.environment(text(e, "name"), rows).color = color.map(str::to_owned);
            self.notes.leave();
        }
        Ok(())
    }

    fn items(
        &mut self,
        items: &[Value],
        parent: Option<String>,
        headers: &[ApiParam],
        depth: usize,
    ) -> Result<()> {
        for item in items {
            self.budget.take()?;
            let info = item.get("info").unwrap_or(NOTHING);
            let kind = match (text(info, "type"), text(item, "type")) {
                ("", k) => k,
                (k, _) => k,
            };
            let name = text(info, "name");
            self.notes.enter(name);
            if kind == "folder" || item.get("items").is_some() {
                if depth >= MAX_FOLDER_DEPTH {
                    self.notes.skipped(ApiNoteCode::InvalidPart, "folders");
                } else {
                    self.folder(item, name, parent.clone(), headers, depth)?;
                }
            } else {
                let key = ["http", "graphql", "grpc", "websocket"];
                let key = key.iter().find(|k| item.get(**k).is_some());
                match (kind, key) {
                    ("script", _) => self.notes.skipped(ApiNoteCode::ForeignScript, "script"),
                    ("app", _) => self.notes.skipped(ApiNoteCode::UnsupportedRequest, "app"),
                    (_, Some(key)) => self.request(item, key, parent.clone(), headers),
                    _ => self.notes.skipped(ApiNoteCode::InvalidPart, name),
                }
            }
            self.notes.leave();
        }
        Ok(())
    }

    fn folder(
        &mut self,
        raw: &Value,
        name: &str,
        parent: Option<String>,
        headers: &[ApiParam],
        depth: usize,
    ) -> Result<()> {
        let request = raw.get("request").unwrap_or(NOTHING);
        let mut extra = Map::new();
        let defaults = self.defaults(request, &mut extra);
        tags(raw, &mut extra);
        // A folder without one lets the outer one through.
        let auth = match request.get("auth") {
            None | Some(Value::Null) => Default::default(),
            some => auth::read(some, &mut self.notes),
        };
        let folder = self.out.folder(parent, name);
        folder.description = raw.get("docs").map(about).unwrap_or_default();
        folder.auth = auth;
        folder.variables = defaults.variables;
        folder.scripts = defaults.scripts;
        folder.settings = defaults.settings;
        keep(&mut folder.extra, EXTRA, extra);
        let id = folder.id.clone();
        let all = stack_headers(headers, defaults.headers);
        self.items(list(raw, "items"), Some(id), &all, depth + 1)
    }

    fn request(&mut self, item: &Value, key: &str, folder: Option<String>, headers: &[ApiParam]) {
        let raw = item.get(key).unwrap_or(NOTHING);
        let info = item.get("info").unwrap_or(NOTHING);
        let (url, mut query) = split_url(text(raw, "url"));
        let params = list(raw, "params");
        let of = |kind: &str| -> Vec<Value> {
            let same = params.iter().filter(|p| match text(p, "type") {
                "" => kind == "query",
                k => k == kind,
            });
            same.cloned().collect()
        };
        // The address repeats the ones in effect; the list also has the others.
        let listed = self.rows(&of("query"));
        if !listed.is_empty() {
            query = listed;
        }
        let mut request = ApiRequest {
            name: match text(info, "name") {
                "" => url.clone(),
                n => n.to_owned(),
            },
            description: match item.get("docs").map(about).unwrap_or_default() {
                d if d.is_empty() => description(info),
                d => d,
            },
            method: text(raw, "method").to_owned(),
            query,
            headers: self.rows(list(raw, "headers")),
            auth: auth::read(raw.get("auth"), &mut self.notes),
            settings: settings(item.get("settings").unwrap_or(NOTHING)),
            ..ApiRequest::default()
        };
        let given = self.rows(&of("path"));
        for name in path_names(&url) {
            if !request.path_vars.iter().any(|p| p.key == name) {
                let found = given.iter().find(|p| p.key == name).cloned();
                let found = found.unwrap_or_else(|| row(name, "", true));
                request.path_vars.push(ApiParam {
                    enabled: true,
                    ..found
                });
            }
        }
        request.url = url;
        inherit_headers(&mut request.headers, headers);
        match key {
            "grpc" => self.grpc(raw, &mut request),
            "websocket" => self.socket(raw, &mut request),
            "graphql" => {
                self.variants(raw.get("body"));
                let body = raw.get("body").map_or(NOTHING, |b| chosen(b, "body"));
                request.body = ApiBody {
                    mode: ApiBodyMode::Graphql,
                    graphql_query: text(body, "query").to_owned(),
                    graphql_variables: text(body, "variables").to_owned(),
                    ..ApiBody::default()
                };
            }
            _ => {
                self.variants(raw.get("body"));
                let body = raw.get("body").map_or(NOTHING, |b| chosen(b, "body"));
                self.body(body, &mut request);
            }
        }
        let mut extra = Map::new();
        let runtime = item.get("runtime").unwrap_or(NOTHING);
        request.scripts = self.defaults(runtime, &mut extra).scripts;
        // Our requests have no variables of their own.
        let mut own = list(runtime, "variables").to_vec();
        if !own.is_empty() {
            self.notes
                .lossy(ApiNoteCode::UnsupportedField, "variables of the request");
            for v in &mut own {
                let (name, value) = (text(v, "name"), scalar(v.get("value").unwrap_or(NOTHING)));
                if !value.contains("{{") && (secret_name(name) || looks_like_secret(name, &value)) {
                    self.notes.skipped(ApiNoteCode::SecretLeftOut, name);
                    v["value"] = "".into();
                }
            }
            extra.insert("variables".into(), own.into());
        }
        tags(item, &mut extra);
        if let Some(app) = item.get("app") {
            self.notes.skipped(ApiNoteCode::UnsupportedField, "app");
            extra.insert("app".into(), app.clone());
        }
        let more = item.get("settings").and_then(Value::as_object);
        let more: Map<String, Value> = more
            .into_iter()
            .flatten()
            .filter(|(k, _)| {
                [
                    "omitHeaders",
                    "forwardAuthorizationHeader",
                    "keepAliveInterval",
                ]
                .contains(&k.as_str())
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if more.contains_key("omitHeaders") {
            self.notes
                .lossy(ApiNoteCode::UnsupportedField, "omitHeaders");
        }
        if !more.is_empty() {
            extra.insert("settings".into(), more.into());
        }
        keep(&mut request.extra, EXTRA, extra);
        self.notes.plain_secrets(&request.headers);
        self.notes.plain_secrets(&request.query);
        // Values that only exist in the program.
        let all = raw.to_string();
        for (mark, name) in [("{{process.env.", "process.env"), ("{{?", "{{?")] {
            if all.contains(mark) {
                self.notes.lossy(ApiNoteCode::UnsupportedField, name);
            }
        }
        let id = self.out.request(folder, request);
        for e in list(item, "examples") {
            self.example(e, &id);
        }
    }

    /// Only the chosen one is brought in.
    fn variants(&mut self, raw: Option<&Value>) {
        let others = raw.and_then(Value::as_array).map_or(0, Vec::len);
        if others > 1 {
            self.notes
                .lossy(ApiNoteCode::UnsupportedBody, format!("1 / {others}"));
        }
    }

    fn grpc(&mut self, raw: &Value, request: &mut ApiRequest) {
        request.kind = ApiRequestKind::Grpc;
        request.method.clear();
        let metadata = self.rows(list(raw, "metadata"));
        request.headers.splice(0..0, metadata);
        let full = text(raw, "method").trim_start_matches('/');
        let (service, method) = full.split_once('/').unwrap_or(("", full));
        let proto = !text(raw, "protoFilePath").is_empty();
        if proto {
            self.notes.lossy(ApiNoteCode::LocalFile, ".proto");
        }
        let message = raw.get("message").unwrap_or(NOTHING);
        let streams = matches!(
            text(raw, "methodType"),
            "client-streaming" | "bidi-streaming"
        );
        // A stream sends all of them.
        let message = match message {
            Value::Array(all) if streams => {
                let all: Vec<&str> = all.iter().map(|m| text(m, "message")).collect();
                all.join("\n")
            }
            m => {
                self.variants(Some(m));
                scalar(chosen(m, "message"))
            }
        };
        request.grpc = ApiGrpc {
            service: service.to_owned(),
            method: method.to_owned(),
            reflection: !proto,
            message,
            tls: request.url.starts_with("grpcs://"),
            ..ApiGrpc::default()
        };
        for scheme in ["grpcs://", "grpc://"] {
            if let Some(rest) = request.url.strip_prefix(scheme) {
                request.url = rest.to_owned();
            }
        }
    }

    fn socket(&mut self, raw: &Value, request: &mut ApiRequest) {
        request.kind = ApiRequestKind::WebSocket;
        request.method = "GET".into();
        self.variants(raw.get("message"));
        let message = raw.get("message").map_or(NOTHING, |m| chosen(m, "message"));
        if text(message, "type") == "binary" {
            self.notes.lossy(ApiNoteCode::UnsupportedBody, "binary");
        }
        if !text(message, "data").is_empty() {
            request.body = ApiBody {
                mode: ApiBodyMode::Raw,
                raw: text(message, "data").to_owned(),
                language: language_named(text(message, "type")).unwrap_or_default(),
                ..ApiBody::default()
            };
        }
    }

    fn body(&mut self, raw: &Value, request: &mut ApiRequest) {
        let data = raw.get("data").unwrap_or(NOTHING);
        let mut media = "";
        match text(raw, "type") {
            "" => {}
            "form-urlencoded" => {
                request.body.mode = ApiBodyMode::UrlEncoded;
                request.body.url_encoded = self.rows(list(raw, "data"));
                self.notes.plain_secrets(&request.body.url_encoded);
            }
            "multipart-form" => {
                request.body.mode = ApiBodyMode::FormData;
                for p in list(raw, "data") {
                    let name = text(p, "name");
                    let file = text(p, "type") == "file";
                    // The path is of another computer: it has to be chosen again.
                    if file {
                        self.notes.lossy(ApiNoteCode::LocalFile, name);
                    }
                    let value = p.get("value").map(scalar).unwrap_or_default();
                    let content_type = Some(text(p, "contentType")).filter(|c| !c.is_empty());
                    request.body.form.push(ApiFormField {
                        key: name.to_owned(),
                        value: if file { String::new() } else { value },
                        file,
                        content_type: content_type.map(str::to_owned),
                        enabled: !flag(p, "disabled"),
                        description: description(p),
                        ..ApiFormField::default()
                    });
                }
            }
            "file" => {
                request.body.mode = ApiBodyMode::File;
                self.notes.lossy(ApiNoteCode::LocalFile, "body");
                let all = list(raw, "data");
                let one = all.iter().find(|f| flag(f, "selected")).or(all.first());
                media = one.map(|f| text(f, "contentType")).unwrap_or_default();
            }
            kind => {
                request.body.mode = ApiBodyMode::Raw;
                request.body.raw = scalar(data);
                request.body.language = language_named(kind).unwrap_or_default();
                match kind {
                    "sparql" => media = "application/sparql-query",
                    "json" | "xml" | "text" => {}
                    k => self.notes.lossy(ApiNoteCode::UnsupportedBody, k),
                }
            }
        }
        if !media.is_empty() && !has_header(&request.headers, "content-type") {
            request.headers.push(row("Content-Type", media, true));
        }
    }

    fn example(&mut self, raw: &Value, request: &str) {
        let r = raw.get("response").unwrap_or(NOTHING);
        let headers = self.rows(list(r, "headers"));
        let body = r.get("body").unwrap_or(NOTHING);
        let kind = text(body, "type");
        let content = cut_example(
            body.get("data").map(scalar).unwrap_or_default(),
            &mut self.notes,
        );
        let status = r.get("status").and_then(Value::as_u64);
        let status = status.and_then(|n| u16::try_from(n).ok()).unwrap_or(200);
        let media = header(&headers, "content-type").to_owned();
        let mut extra = Map::new();
        // What was sent is not in our examples.
        for key in ["request", "description"] {
            if let Some(v) = raw.get(key).filter(|v| !v.is_null() && *v != "") {
                extra.insert(key.into(), v.clone());
            }
        }
        let mut example = ApiExample {
            name: text(raw, "name").to_owned(),
            status,
            status_text: match text(r, "statusText") {
                "" => reason(status).to_owned(),
                t => t.to_owned(),
            },
            language: match (language_named(kind), essence(&media).is_empty()) {
                (Some(l), _) => l,
                (None, false) => language_of(&media),
                (None, true) => guess_language(&content),
            },
            headers,
            body: content,
            ..ApiExample::default()
        };
        if kind == "binary" {
            self.notes.info(ApiNoteCode::UnsupportedBody, "binary");
            example.language = ApiLanguage::Text;
        }
        keep(&mut example.extra, EXTRA, extra);
        self.out.example(request, "", example);
    }
}

fn bases(e: &Value) -> Vec<&str> {
    match e.get("extends") {
        Some(Value::String(s)) => vec![s],
        // The last one wins, and is taken first.
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

fn tags(raw: &Value, extra: &mut Map<String, Value>) {
    let info = raw.get("info").unwrap_or(NOTHING);
    let all = list(info, "tags");
    if !all.is_empty() {
        extra.insert("tags".into(), json!(all));
    }
}

/// `inherit`, which is what `None` means here, is not a value of any of these types.
fn settings(raw: &Value) -> ApiSettings {
    let number = |k: &str| {
        let n = raw.get(k).and_then(Value::as_f64).filter(|n| *n >= 0.0);
        n.map(|n| n.min(f64::from(u32::MAX)) as u32)
    };
    let flag = |k: &str| raw.get(k).and_then(Value::as_bool);
    ApiSettings {
        follow_redirects: flag("followRedirects"),
        max_redirects: number("maxRedirects"),
        timeout_ms: number("timeout"),
        encode_url: flag("encodeUrl"),
        http_version: match raw.get("httpVersion").map(scalar).as_deref() {
            Some("1.1") => Some(ApiHttpVersion::Http1),
            Some("2") => Some(ApiHttpVersion::Http2),
            Some("auto") => Some(ApiHttpVersion::Auto),
            _ => None,
        },
        ..ApiSettings::default()
    }
}
