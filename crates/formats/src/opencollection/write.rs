use super::{EXTRA, auth, build};
use crate::assemble::{foreign_script, join_url, row};
use crate::common::{
    Notes, content_type_of, language_name, looks_like_secret, secret_out, unsupported,
};
use crate::fill::Tree;
use crate::postman::names::{Names, safe};
use crate::{Document, OutFile, WriteOptions, yaml};
use portopus_core::Result;
use portopus_core::api::{
    ApiAuth, ApiAuthKind, ApiBodyMode, ApiConversionNote, ApiEnvironment, ApiExtra, ApiFolder,
    ApiHttpVersion, ApiLanguage, ApiNoteCode, ApiParam, ApiRequest, ApiRequestKind, ApiScripts,
    ApiSettings, ApiVariable,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

type Written = Result<(Vec<OutFile>, Vec<ApiConversionNote>)>;

/// A folder, with a file for each request, as Bruno keeps it.
pub fn write(doc: &Document, options: &WriteOptions) -> Written {
    let (mut root, notes) = bundle(doc, options)?;
    root.insert("bundled".into(), false.into());
    let mut files = Vec::new();
    let items = take_list(&mut root, "items");
    let environments = match root.get_mut("config").and_then(Value::as_object_mut) {
        Some(config) => take_list(config, "environments"),
        None => Vec::new(),
    };
    if root.get("config").is_some_and(|c| *c == json!({})) {
        root.shift_remove("config");
    }
    files.push(file("opencollection.yml".into(), &root.into()));
    let mut used = Names::default();
    for e in environments {
        let name = used.unique(crate::assemble::text(&e, "name"));
        files.push(file(format!("environments/{name}.yml"), &e));
    }
    let mut used = Names::default();
    used.taken("opencollection");
    used.taken("environments");
    split(items, "", &mut used, &mut files);
    Ok((files, notes))
}

/// Everything in one file.
pub fn write_bundled(doc: &Document, options: &WriteOptions) -> Written {
    let (root, notes) = bundle(doc, options)?;
    let name = doc.collection.as_ref().map(|c| c.name.as_str());
    let path = format!("{}.yml", safe(name.unwrap_or_default()));
    Ok((vec![file(path, &root.into())], notes))
}

fn file(path: String, value: &Value) -> OutFile {
    OutFile {
        path,
        data: yaml::to_string(value).into_bytes(),
    }
}

fn take_list(map: &mut Map<String, Value>, key: &str) -> Vec<Value> {
    match map.shift_remove(key) {
        Some(Value::Array(a)) => a,
        _ => Vec::new(),
    }
}

fn split(items: Vec<Value>, folder: &str, used: &mut Names, files: &mut Vec<OutFile>) {
    for mut item in items {
        let name = used.unique(crate::assemble::text(&item["info"], "name"));
        let path = format!("{folder}{name}");
        match item.as_object_mut() {
            Some(map) if map.contains_key("items") => {
                let inner = take_list(map, "items");
                files.push(file(format!("{path}/folder.yml"), &item));
                let mut used = Names::default();
                used.taken("folder");
                split(inner, &format!("{path}/"), &mut used, files);
            }
            _ => files.push(file(format!("{path}.yml"), &item)),
        }
    }
}

fn put(map: &mut Map<String, Value>, key: &str, value: Value) {
    let empty = match &value {
        Value::Null => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        Value::String(s) => s.is_empty(),
        _ => false,
    };
    if !empty {
        map.insert(key.into(), value);
    }
}

/// What the file this came from had, with no equivalent here.
fn kept<'a>(extra: &'a ApiExtra, key: &str) -> Option<&'a Value> {
    extra.get(EXTRA)?.get(key)
}

/// Folders and requests inside a folder.
type Children<'a> = (Vec<&'a ApiFolder>, Vec<&'a ApiRequest>);

struct Writer<'a> {
    children: HashMap<Option<&'a str>, Children<'a>>,
    tree: Tree<'a>,
    options: &'a WriteOptions,
    notes: Notes,
}

fn bundle(
    doc: &Document,
    options: &WriteOptions,
) -> Result<(Map<String, Value>, Vec<ApiConversionNote>)> {
    let c = doc
        .collection
        .as_ref()
        .ok_or_else(|| unsupported("only a collection can be written as OpenCollection"))?;
    let tree = Tree::new(doc);
    let mut children: HashMap<Option<&str>, Children> = HashMap::new();
    for f in &doc.folders {
        let parent = children.entry(f.parent_id.as_deref()).or_default();
        parent.0.push(f);
    }
    for r in &doc.requests {
        // One whose folder does not exist goes to the root.
        let parent = tree.parent(r).map(|f| f.id.as_str());
        children.entry(parent).or_default().1.push(r);
    }
    let mut w = Writer {
        children,
        tree,
        options,
        notes: Notes::default(),
    };
    let mut info = json!({"name": c.name});
    for key in ["version", "authors"] {
        if let Some(v) = kept(&c.extra, key) {
            info[key] = v.clone();
        }
    }
    let mut config = Map::new();
    let environments = doc.environments.iter().filter(|e| !e.global);
    let environments: Vec<Value> = environments.map(|e| w.environment(e)).collect();
    put(&mut config, "environments", environments.into());
    put(&mut config, "proxy", w.proxy(&c.proxy));
    if !c.ca_certs.is_empty() {
        w.notes.skipped(ApiNoteCode::UnsupportedField, "CA");
    }
    for cert in &c.client_certs {
        let detail = format!("certificate: {}", cert.host);
        w.notes.skipped(ApiNoteCode::LocalFile, detail);
    }
    let mut request = Map::new();
    put(&mut request, "auth", w.auth(&c.auth));
    w.common(
        &mut request,
        &c.variables,
        &c.scripts,
        &c.settings,
        &c.extra,
    );

    let mut out = Map::new();
    out.insert("opencollection".into(), "1.0.0".into());
    out.insert("info".into(), info);
    put(&mut out, "config", config.into());
    put(&mut out, "request", request.into());
    if !c.description.is_empty() {
        let docs = json!({"content": c.description, "type": "text/markdown"});
        out.insert("docs".into(), docs);
    }
    out.insert("items".into(), w.items(None, 0).into());
    out.insert("bundled".into(), true.into());
    if let Some(e @ Value::Object(_)) = kept(&c.extra, "extensions") {
        out.insert("extensions".into(), e.clone());
    }
    Ok((out, w.notes.into_list()))
}

impl<'a> Writer<'a> {
    fn value(&mut self, v: &ApiVariable) -> String {
        match v.secret {
            true => secret_out(&v.value, self.options, &v.key, &mut self.notes),
            false => v.value.value.clone(),
        }
    }

    fn environment(&mut self, e: &ApiEnvironment) -> Value {
        self.notes.enter(&e.name);
        let mut rows = Vec::new();
        for v in &e.variables {
            let value = self.value(v);
            // Marked as secret, the value has no place: each person types it.
            let mut out = match v.secret && value.is_empty() {
                true => json!({"secret": true, "name": v.key}),
                false => json!({"name": v.key, "value": value}),
            };
            details(&mut out, v.enabled, &v.description);
            rows.push(out);
        }
        self.notes.leave();
        let mut out = json!({"name": e.name, "variables": rows});
        if let Some(c) = &e.color {
            out["color"] = c.as_str().into();
        }
        out
    }

    fn proxy(&mut self, address: &str) -> Value {
        let Some((protocol, rest)) = address.split_once("://") else {
            return Value::Null;
        };
        let host = match rest.rsplit_once('@') {
            Some((_, host)) => {
                self.notes.skipped(ApiNoteCode::SecretLeftOut, "proxy");
                host
            }
            None => rest,
        };
        let host = host.trim_end_matches('/');
        let mut config = json!({"protocol": protocol});
        match host.rsplit_once(':') {
            Some((h, port)) if port.parse::<u16>().is_ok() => {
                config["hostname"] = h.into();
                config["port"] = port.parse::<u16>().unwrap_or_default().into();
            }
            _ => config["hostname"] = host.into(),
        }
        json!({"inherit": false, "config": config})
    }

    /// Null when nothing is sent.
    fn auth(&mut self, a: &ApiAuth) -> Value {
        let options = self.options;
        let mut hidden = Notes::default();
        let mut secret =
            |name: &str, v: &_| secret_out(v, options, &format!("auth: {name}"), &mut hidden);
        let out = auth::write(a, &mut secret, &mut self.notes);
        for n in hidden.into_list() {
            self.notes.add(n.level, n.code, n.detail);
        }
        out.unwrap_or_default()
    }

    /// Scripts, variables, settings and what was kept.
    fn common(
        &mut self,
        out: &mut Map<String, Value>,
        variables: &[ApiVariable],
        scripts: &ApiScripts,
        settings: &ApiSettings,
        extra: &ApiExtra,
    ) {
        let mut rows = Vec::new();
        for v in variables {
            let mut row = json!({"name": v.key, "value": self.value(v)});
            details(&mut row, v.enabled, &v.description);
            rows.push(row);
        }
        put(out, "variables", rows.into());
        put(out, "scripts", self.scripts(scripts, extra));
        let settings = self.settings(settings);
        if !settings.is_empty() {
            out.insert("settings".into(), json!({"http": settings}));
        }
    }

    /// The ones it had, while nobody changes them here.
    fn scripts(&mut self, own: &ApiScripts, extra: &ApiExtra) -> Value {
        let source = kept(extra, "scripts").and_then(Value::as_array);
        let source = source.map(Vec::as_slice).unwrap_or_default();
        let before = build::scripts(source, "Bruno");
        let mut out = Vec::new();
        for (text, old, kind) in [
            (&own.pre_request, &before.pre_request, "before-request"),
            (&own.test, &before.test, "after-response"),
        ] {
            if text.is_empty() {
                continue;
            }
            if text == old {
                let same = source.iter().filter(|s| {
                    let one = build::scripts(std::slice::from_ref(s), "Bruno");
                    match kind {
                        "before-request" => !one.pre_request.is_empty(),
                        _ => !one.test.is_empty(),
                    }
                });
                out.extend(same.cloned());
                continue;
            }
            self.notes.lossy(ApiNoteCode::ForeignScript, "Postman");
            out.push(json!({"type": kind, "code": foreign_script("Postman", text)}));
        }
        out.into()
    }

    fn settings(&mut self, s: &ApiSettings) -> Map<String, Value> {
        let mut out = Map::new();
        if let Some(v) = s.encode_url {
            out.insert("encodeUrl".into(), v.into());
        }
        if let Some(v) = s.timeout_ms {
            out.insert("timeout".into(), v.into());
        }
        if let Some(v) = s.follow_redirects {
            out.insert("followRedirects".into(), v.into());
        }
        if let Some(v) = s.max_redirects {
            out.insert("maxRedirects".into(), v.into());
        }
        if let Some(v) = s.http_version {
            let v = match v {
                ApiHttpVersion::Auto => "auto",
                ApiHttpVersion::Http1 => "1.1",
                ApiHttpVersion::Http2 => "2",
            };
            out.insert("httpVersion".into(), v.into());
        }
        if s.cookies.is_some() || s.keep_method.is_some() {
            self.notes.info(ApiNoteCode::UnsupportedField, "settings");
        }
        out
    }

    fn items(&mut self, parent: Option<&'a str>, depth: usize) -> Vec<Value> {
        // A cycle in broken data would never end.
        if depth > crate::common::MAX_FOLDER_DEPTH {
            return Vec::new();
        }
        let mut found: Vec<(f64, Value)> = Vec::new();
        let (folders, requests) = self.children.remove(&parent).unwrap_or_default();
        for f in folders {
            self.notes.enter(&f.name);
            let mut request = Map::new();
            put(
                &mut request,
                "auth",
                match f.auth.kind {
                    // Said in each request inside.
                    ApiAuthKind::None => Value::Null,
                    _ => self.auth(&f.auth),
                },
            );
            self.common(
                &mut request,
                &f.variables,
                &f.scripts,
                &f.settings,
                &f.extra,
            );
            let mut info = json!({"name": f.name, "type": "folder"});
            if let Some(t) = kept(&f.extra, "tags") {
                info["tags"] = t.clone();
            }
            let mut out = Map::new();
            out.insert("info".into(), info);
            put(&mut out, "request", request.into());
            if !f.description.is_empty() {
                let docs = json!({"content": f.description, "type": "text/markdown"});
                out.insert("docs".into(), docs);
            }
            out.insert("items".into(), self.items(Some(&f.id), depth + 1).into());
            found.push((f.sort, out.into()));
            self.notes.leave();
        }
        for r in requests {
            self.notes.enter(&r.name);
            let out = self.request(r);
            found.push((r.sort, out));
            self.notes.leave();
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out: Vec<Value> = found.into_iter().map(|(_, v)| v).collect();
        for (i, v) in out.iter_mut().enumerate() {
            v["info"]["seq"] = (i + 1).into();
        }
        out
    }

    fn rows(&mut self, rows: &[ApiParam], kind: Option<&str>) -> Vec<Value> {
        let mut out = Vec::new();
        for r in rows {
            let r = self.hide(r);
            let mut v = json!({"name": r.key, "value": r.value});
            if let Some(k) = kind {
                v["type"] = k.into();
            }
            details(&mut v, r.enabled, &r.description);
            out.push(v);
        }
        out
    }

    fn hide(&mut self, p: &ApiParam) -> ApiParam {
        let mut p = p.clone();
        if !self.options.secrets && looks_like_secret(&p.key, &p.value) {
            self.notes
                .skipped(ApiNoteCode::SecretLeftOut, p.key.clone());
            p.value.clear();
        }
        p
    }

    fn request(&mut self, r: &'a ApiRequest) -> Value {
        let mut d = Map::new();
        let graphql = r.body.mode == ApiBodyMode::Graphql;
        let kind = match r.kind {
            ApiRequestKind::Grpc => "grpc",
            ApiRequestKind::WebSocket => "websocket",
            ApiRequestKind::Http if graphql => "graphql",
            ApiRequestKind::Http => "http",
        };
        let shown: Vec<ApiParam> = r.query.iter().map(|q| self.hide(q)).collect();
        let url = join_url(&r.url, &shown);
        let headers = self.rows(&r.headers, None);
        match kind {
            "grpc" => {
                // Said always, as each program assumes something else without it.
                let scheme = match (url.contains("://") || url.starts_with("{{"), r.grpc.tls) {
                    (true, _) => "",
                    (_, true) => "grpcs://",
                    _ => "grpc://",
                };
                d.insert("url".into(), format!("{scheme}{url}").into());
                let method = format!("/{}/{}", r.grpc.service, r.grpc.method);
                d.insert("method".into(), method.into());
                put(&mut d, "metadata", headers.into());
                put(&mut d, "message", r.grpc.message.as_str().into());
                if !r.grpc.proto_paths.is_empty() {
                    self.notes.skipped(ApiNoteCode::LocalFile, ".proto");
                }
            }
            "websocket" => {
                d.insert("url".into(), url.into());
                put(&mut d, "headers", headers.into());
                if r.body.mode == ApiBodyMode::Raw && !r.body.raw.is_empty() {
                    let kind = match r.body.language {
                        ApiLanguage::Json => "json",
                        ApiLanguage::Xml => "xml",
                        _ => "text",
                    };
                    d.insert("message".into(), json!({"type": kind, "data": r.body.raw}));
                }
            }
            _ => {
                let method = if r.method.is_empty() {
                    "GET"
                } else {
                    &r.method
                };
                d.insert("method".into(), method.into());
                d.insert("url".into(), url.into());
                let mut params = self.rows(&shown, Some("query"));
                params.extend(self.rows(&r.path_vars, Some("path")));
                let mut headers = headers;
                let body = self.body(r, &mut headers);
                put(&mut d, "headers", headers.into());
                put(&mut d, "params", params.into());
                put(&mut d, "body", body);
            }
        }
        // A folder cannot stop the authentication of an outer one, but the request can.
        let stopped = r.auth.kind == ApiAuthKind::Inherit
            && (self.tree.own_auth(r)).is_some_and(|a| a.kind == ApiAuthKind::None);
        if !stopped {
            put(&mut d, "auth", self.auth(&r.auth));
        }

        let mut info = json!({"name": r.name, "type": kind});
        if let Some(t) = kept(&r.extra, "tags") {
            info["tags"] = t.clone();
        }
        let mut out = Map::new();
        out.insert("info".into(), info);
        out.insert(kind.into(), d.into());
        let mut runtime = Map::new();
        for key in ["variables", "assertions", "actions"] {
            let allowed = key == "variables"
                || key == "assertions" && kind != "websocket"
                || matches!(kind, "http" | "graphql");
            if let Some(v) = kept(&r.extra, key).filter(|_| allowed) {
                put(&mut runtime, key, v.clone());
            }
        }
        put(&mut runtime, "scripts", self.scripts(&r.scripts, &r.extra));
        put(&mut out, "runtime", runtime.into());
        let mut settings = self.settings(&r.settings);
        if let Some(Value::Object(more)) = kept(&r.extra, "settings") {
            settings.extend(more.clone());
        }
        settings.retain(|k, _| match kind {
            "http" => k != "keepAliveInterval",
            "graphql" => k != "keepAliveInterval" && k != "omitHeaders",
            "websocket" => k == "timeout" || k == "keepAliveInterval",
            _ => false,
        });
        put(&mut out, "settings", settings.into());
        if let Some(app) = kept(&r.extra, "app").filter(|_| kind == "http") {
            out.insert("app".into(), app.clone());
        }
        let examples = self.examples(r);
        if kind == "http" {
            put(&mut out, "examples", examples.into());
        } else if !examples.is_empty() {
            self.notes
                .skipped(ApiNoteCode::UnsupportedField, "examples");
        }
        put(&mut out, "docs", r.description.as_str().into());
        out.into()
    }

    fn body(&mut self, r: &ApiRequest, headers: &mut Vec<Value>) -> Value {
        let b = &r.body;
        match b.mode {
            ApiBodyMode::None => Value::Null,
            ApiBodyMode::Raw => {
                let sparql = crate::assemble::header(&r.headers, "content-type");
                let kind = match b.language {
                    _ if sparql == "application/sparql-query" => "sparql",
                    ApiLanguage::Json => "json",
                    ApiLanguage::Xml => "xml",
                    _ => "text",
                };
                // The other languages go out as text, with the header that says what they are.
                let has = crate::assemble::has_header(&r.headers, "content-type");
                if !has
                    && matches!(b.language, ApiLanguage::Html | ApiLanguage::Javascript)
                    && let Some(m) = content_type_of(b.language)
                {
                    headers.push(json!({"name": "Content-Type", "value": m}));
                }
                json!({"type": kind, "data": b.raw})
            }
            ApiBodyMode::UrlEncoded => {
                let rows = self.rows(&b.url_encoded, None);
                json!({"type": "form-urlencoded", "data": rows})
            }
            ApiBodyMode::FormData => {
                let mut rows = Vec::new();
                for f in &b.form {
                    let mut v = json!({"name": f.key, "type": "text", "value": ""});
                    if f.file {
                        self.notes.info(ApiNoteCode::LocalFile, f.key.clone());
                        v["type"] = "file".into();
                        v["value"] = json!([]);
                    } else {
                        let p = self.hide(&row(f.key.as_str(), f.value.as_str(), true));
                        v["value"] = p.value.into();
                    }
                    if let Some(c) = &f.content_type {
                        v["contentType"] = c.as_str().into();
                    }
                    details(&mut v, f.enabled, &f.description);
                    rows.push(v);
                }
                json!({"type": "multipart-form", "data": rows})
            }
            ApiBodyMode::File => {
                self.notes.info(ApiNoteCode::LocalFile, "body");
                let media = match crate::assemble::header(&r.headers, "content-type") {
                    "" => "application/octet-stream",
                    m => m,
                };
                let one = json!({"filePath": "", "contentType": media, "selected": true});
                json!({"type": "file", "data": [one]})
            }
            ApiBodyMode::Graphql => {
                if !b.graphql_operation.is_empty() {
                    self.notes
                        .lossy(ApiNoteCode::UnsupportedField, "operationName");
                }
                json!({"query": b.graphql_query, "variables": b.graphql_variables})
            }
        }
    }

    fn examples(&mut self, r: &ApiRequest) -> Vec<Value> {
        if !self.options.examples {
            return Vec::new();
        }
        let all = self.tree.examples(r).to_vec();
        let mut out = Vec::new();
        for e in all {
            let mut v = json!({"name": e.name});
            for key in ["description", "request"] {
                if let Some(k) = kept(&e.extra, key) {
                    v[key] = k.clone();
                }
            }
            // The response only has names and values.
            let headers: Vec<Value> = e
                .headers
                .iter()
                .filter(|h| h.enabled)
                .filter(|h| self.options.secrets || !h.key.eq_ignore_ascii_case("set-cookie"))
                .map(|h| json!({"name": h.key, "value": h.value}))
                .collect();
            let kind = match e.language {
                ApiLanguage::Javascript => "text",
                l => language_name(l),
            };
            v["response"] = json!({
                "status": e.status,
                "statusText": e.status_text,
                "headers": headers,
                "body": {"type": kind, "data": e.body},
            });
            out.push(v);
        }
        out
    }
}

fn details(v: &mut Value, enabled: bool, description: &str) {
    if !enabled {
        v["disabled"] = true.into();
    }
    if !description.is_empty() {
        v["description"] = description.into();
    }
}
