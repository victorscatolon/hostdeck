//! A collection as OpenAPI 3.1. What the collection does not say, such as types, comes from the
//! examples; when it came from a specification, what did not change comes from there.
use super::body::is_lines;
use super::diff::differences;
use super::refs::Resolver;
use super::secure::Schemes;
use super::target;
use super::{EXTRA, infer, load, modernise, operation_id, operation_key};
use crate::assemble::{body_media, essence, fields, is_json, list, object, text};
use crate::common::{Notes, looks_like_secret, unsupported};
use crate::detect::Source;
use crate::fill::{Tree, Values};
use crate::{Document, OutFile, ReadOptions, WriteOptions, yaml};
use portopus_core::Result;
use portopus_core::api::{
    ApiAuth, ApiAuthKind, ApiBodyMode, ApiConversionNote, ApiExample, ApiFormField, ApiFormat,
    ApiNoteCode, ApiParam, ApiRequest, ApiRequestKind,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

const METHODS: [&str; 8] = [
    "GET", "PUT", "POST", "DELETE", "OPTIONS", "HEAD", "PATCH", "TRACE",
];

/// `openapi.yaml`.
pub fn write(
    doc: &Document,
    options: &WriteOptions,
) -> Result<(Vec<OutFile>, Vec<ApiConversionNote>)> {
    write_as(doc, options, false)
}

/// `openapi.json` with `as_json`, and `openapi.yaml` otherwise.
pub fn write_as(
    doc: &Document,
    options: &WriteOptions,
    as_json: bool,
) -> Result<(Vec<OutFile>, Vec<ApiConversionNote>)> {
    let (value, notes) = document(doc, options)?;
    let (path, text) = match as_json {
        true => ("openapi.json", serde_json::to_string_pretty(&value)? + "\n"),
        false => ("openapi.yaml", yaml::to_string(&value)),
    };
    let file = OutFile {
        path: path.into(),
        data: text.into_bytes(),
    };
    Ok((vec![file], notes))
}

/// The specification the collection came from, and what it gives when read again.
struct Original {
    root: Value,
    given: Document,
}

fn original(doc: &Document) -> Option<Original> {
    let spec = doc.spec.as_ref()?;
    let (format, mut root) = load(&spec.text).ok()?;
    let source = Source::new(spec.source.clone(), spec.text.clone());
    let given = super::read(&source, &ReadOptions::default()).ok()?.pop()?;
    if matches!(format, ApiFormat::Openapi30 | ApiFormat::Swagger20) {
        modernise(&mut root);
    }
    if format == ApiFormat::Openapi32 {
        super::modern::downgrade(&mut root);
    }
    Some(Original { root, given })
}

struct Export<'a> {
    doc: &'a Document,
    options: &'a WriteOptions,
    values: Values<'a>,
    notes: Notes,
    tree: Tree<'a>,
    schemes: Schemes,
}

/// Requests with the same method and path, which OpenAPI only has once.
struct Group<'a> {
    method: String,
    path: String,
    base: String,
    requests: Vec<&'a ApiRequest>,
}

fn document(doc: &Document, options: &WriteOptions) -> Result<(Value, Vec<ApiConversionNote>)> {
    let collection = doc
        .collection
        .as_ref()
        .ok_or_else(|| unsupported("only a collection can be written as OpenAPI"))?;
    let original = original(doc);
    let source = original.as_ref().map(|o| &o.root);
    let components = source
        .and_then(|r| r.get("components"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut e = Export {
        doc,
        options,
        values: Values::new(doc),
        notes: Notes::default(),
        tree: Tree::new(doc),
        schemes: Schemes {
            all: components
                .get("securitySchemes")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        },
    };
    let groups = e.groups();
    // The base most requests use is the server of the document.
    let mut uses: BTreeMap<&str, usize> = BTreeMap::new();
    for g in &groups {
        *uses.entry(&g.base).or_default() += 1;
    }
    let main = uses
        .iter()
        .max_by_key(|(_, n)| **n)
        .map(|(b, _)| b.to_string())
        .unwrap_or_default();

    let mut out = Map::new();
    out.insert("openapi".into(), "3.1.1".into());
    let mut info = source
        .and_then(|r| r.get("info"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    info.insert("title".into(), collection.name.clone().into());
    let summary = info
        .get("summary")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // On reading, the summary went before the description.
    let about = collection
        .description
        .strip_prefix(summary)
        .unwrap_or(&collection.description)
        .trim();
    match about {
        "" => info.shift_remove("description"),
        d => info.insert("description".into(), d.into()),
    };
    info.entry("version").or_insert_with(|| "1.0.0".into());
    out.insert("info".into(), Value::Object(info));

    let given = original.as_ref().map(|o| &o.given);
    let variables = |d: &Document| -> Vec<(String, String)> {
        d.collection
            .iter()
            .flat_map(|c| &c.variables)
            .filter(|v| !v.secret)
            .map(|v| (v.key.clone(), v.value.value.clone()))
            .collect()
    };
    let same_servers = main == "{{baseUrl}}"
        && given.is_some_and(|g| {
            let now = variables(doc);
            variables(g).iter().all(|v| now.contains(v))
        });
    match source
        .and_then(|r| r.get("servers"))
        .filter(|_| same_servers)
    {
        Some(s) => {
            out.insert("servers".into(), s.clone());
        }
        None if !main.is_empty() => {
            let servers = target::servers(&main, doc, &e.values);
            out.insert("servers".into(), servers.into());
        }
        None => {}
    }

    let global = e.global_security(&collection.auth, given, source);
    let tags = e.tags(source);
    if !tags.is_empty() {
        out.insert("tags".into(), Value::Array(tags));
    }
    let mut paths = Map::new();
    let mut shapes: HashMap<String, String> = HashMap::new();
    for g in &groups {
        let known = shapes
            .entry(target::shape(&g.path))
            .or_insert_with(|| g.path.clone());
        // `/pets/{id}` and `/pets/{petId}` are the same path: the first names win.
        let names = renamed(&g.path, known);
        let path = known.clone();
        let mut op = e.operation(g, original.as_ref(), &global);
        rename(&mut op, &names);
        if g.base != main
            && let Value::Object(o) = &mut op
            && !o.contains_key("servers")
        {
            o.insert(
                "servers".into(),
                target::servers(&g.base, doc, &e.values).into(),
            );
        }
        let item = paths.entry(path.clone()).or_insert_with(|| {
            let shell = source
                .and_then(|r| r.get("paths"))
                .and_then(|p| p.get(&path))
                .map(|i| resolved_item(i, source));
            Value::Object(shell.unwrap_or_default())
        });
        if let Value::Object(item) = item {
            item.insert(g.method.to_ascii_lowercase(), op);
        }
    }
    out.insert("paths".into(), Value::Object(paths));
    if let Some(s) = global {
        out.insert("security".into(), s);
    }
    let mut components = components;
    if !e.schemes.all.is_empty() {
        components.insert(
            "securitySchemes".into(),
            Value::Object(std::mem::take(&mut e.schemes.all)),
        );
    }
    if !components.is_empty() {
        out.insert("components".into(), Value::Object(components));
    }
    for (k, v) in source.and_then(Value::as_object).into_iter().flatten() {
        if k.starts_with("x-")
            || matches!(
                k.as_str(),
                "webhooks" | "externalDocs" | "jsonSchemaDialect"
            )
        {
            out.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok((Value::Object(out), e.notes.into_list()))
}

/// Path Item without its operations.
fn resolved_item(item: &Value, root: Option<&Value>) -> Map<String, Value> {
    let item = match (super::reference(item), root) {
        (Some(_), Some(root)) => Resolver::new(root).at(item).clone(),
        _ => item.clone(),
    };
    let mut item = match item {
        Value::Object(o) => o,
        _ => Map::new(),
    };
    item.retain(|k, _| !METHODS.contains(&k.to_ascii_uppercase().as_str()));
    item
}

fn renamed(path: &str, known: &str) -> HashMap<String, String> {
    let names = |p: &str| -> Vec<String> {
        p.split('{')
            .skip(1)
            .filter_map(|s| s.split_once('}'))
            .map(|(n, _)| n.to_owned())
            .collect()
    };
    names(path)
        .into_iter()
        .zip(names(known))
        .filter(|(a, b)| a != b)
        .collect()
}
fn rename(op: &mut Value, names: &HashMap<String, String>) {
    for p in op
        .get_mut("parameters")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if text(p, "in") == "path"
            && let Some(new) = names.get(text(p, "name"))
        {
            p["name"] = new.clone().into();
        }
    }
}

/// "integer", "boolean"... of a value that only exists as text.
fn typed(value: &str) -> Value {
    let number = value.len() < 16
        && !(value.len() > 1 && value.starts_with('0') && !value.starts_with("0."))
        && !value.starts_with(['+', '.']);
    if matches!(value, "true" | "false") {
        return Value::Bool(value == "true");
    }
    if number && let Ok(n) = value.parse::<i64>() {
        return n.into();
    }
    if number
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-'))
        && let Some(n) = value.parse().ok().and_then(serde_json::Number::from_f64)
    {
        return Value::Number(n);
    }
    value.into()
}

/// Variables with a value replaced; the others, by something of the right shape for JSON.
fn parse_json(raw: &str, values: &Values) -> Option<Value> {
    let filled = values.fill(raw);
    if let Some(v) = filled.and_then(|t| serde_json::from_str(&t).ok()) {
        return Some(v);
    }
    if let Ok(v) = serde_json::from_str(raw) {
        return Some(v);
    }
    // `{"id": {{id}}}`
    let mut out = String::new();
    let mut rest = raw;
    let mut quoted = false;
    while let Some((before, after)) = rest.split_once("{{") {
        let mut escaped = false;
        for c in before.chars() {
            match c {
                '\\' if quoted => escaped = !escaped,
                '"' if !escaped => quoted = !quoted,
                _ => escaped = false,
            }
        }
        out.push_str(before);
        let (name, end) = after.split_once("}}")?;
        if quoted {
            out.push_str(&format!("{{{{{name}}}}}"));
        } else {
            let value = values.get(name.trim()).unwrap_or("null");
            out.push_str(if serde_json::from_str::<Value>(value).is_ok() {
                value
            } else {
                "null"
            });
        }
        rest = end;
    }
    out.push_str(rest);
    serde_json::from_str(&out).ok()
}

/// Value of a text body as the example of its media type.
fn body_value(media: &str, raw: &str, values: &Values) -> Value {
    if is_json(media) {
        return parse_json(raw, values).unwrap_or_else(|| raw.into());
    }
    raw.into()
}

/// Named examples need keys: "Not found" is `not_found`.
fn key_of(name: &str, used: &Map<String, Value>) -> String {
    let mut key: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    while key.contains("__") {
        key = key.replace("__", "_");
    }
    key = key.trim_matches('_').chars().take(60).collect();
    if key.is_empty() {
        key = "example".into();
    }
    let base = key.clone();
    let mut n = 2;
    while used.contains_key(&key) {
        key = format!("{base}_{n}");
        n += 1;
    }
    key
}

/// Media Type Object with the schema and the example, or examples, of the values.
fn media_object(media: &str, named: &[(String, Value)]) -> Value {
    let mut out = Map::new();
    let values: Vec<&Value> = named.iter().map(|(_, v)| v).collect();
    let schema = match is_json(media) {
        true => infer::schema(&values),
        false => Some(json!({"type": "string"})),
    };
    out.insert("schema".into(), schema.unwrap_or_else(|| json!({})));
    match named {
        [] => {}
        [(_, one)] => {
            out.insert("example".into(), one.clone());
        }
        many => {
            let mut examples = Map::new();
            for (name, v) in many {
                let key = key_of(name, &examples);
                examples.insert(key, json!({"summary": name, "value": v}));
            }
            out.insert("examples".into(), Value::Object(examples));
        }
    }
    Value::Object(out)
}

impl<'a> Export<'a> {
    /// Names from the root, the request included.
    fn enter(&mut self, request: &ApiRequest) -> usize {
        let path = self.tree.path(request);
        for f in &path {
            self.notes.enter(&f.name);
        }
        self.notes.enter(&request.name);
        path.len() + 1
    }
    fn leave(&mut self, depth: usize) {
        (0..depth).for_each(|_| self.notes.leave());
    }

    fn tag(&self, request: &ApiRequest) -> Option<String> {
        let path = self.tree.path(request);
        let names: Vec<&str> = path.iter().map(|f| f.name.as_str()).collect();
        (!names.is_empty()).then(|| names.join(" / "))
    }

    fn groups(&mut self) -> Vec<Group<'a>> {
        let mut out: Vec<Group> = Vec::new();
        let mut known: HashMap<(String, String), usize> = HashMap::new();
        for r in self.tree.requests() {
            let method = match r.method.trim() {
                "" => "GET".to_owned(),
                m => m.to_ascii_uppercase(),
            };
            let depth = self.enter(r);
            if r.kind != ApiRequestKind::Http || !METHODS.contains(&method.as_str()) {
                let what = match r.kind {
                    ApiRequestKind::WebSocket => "WebSocket",
                    ApiRequestKind::Grpc => "gRPC",
                    ApiRequestKind::Http => &method,
                };
                self.notes.skipped(ApiNoteCode::UnsupportedRequest, what);
                self.leave(depth);
                continue;
            }
            let (base, path) = target::split(&r.url);
            let (path, _) = target::template(&path);
            let id = (method.clone(), target::shape(&path));
            match known.get(&id) {
                Some(at) => {
                    self.notes
                        .lossy(ApiNoteCode::DuplicateName, format!("{method} {path}"));
                    out[*at].requests.push(r);
                }
                None => {
                    known.insert(id, out.len());
                    out.push(Group {
                        method,
                        path,
                        base,
                        requests: vec![r],
                    });
                }
            }
            self.leave(depth);
        }
        out
    }

    fn tags(&self, source: Option<&Value>) -> Vec<Value> {
        let mut out: Vec<Value> = source.map(|s| list(s, "tags").to_vec()).unwrap_or_default();
        let mut seen: HashSet<String> = out.iter().map(|t| text(t, "name").to_owned()).collect();
        for r in self.tree.requests() {
            let path = self.tree.path(r);
            let Some(name) = self.tag(r) else { continue };
            if !seen.insert(name.clone()) {
                continue;
            }
            let mut tag = object([("name", name.into())]);
            if let Some(f) = path.last().filter(|f| !f.description.is_empty()) {
                tag.insert("description".into(), f.description.clone().into());
            }
            out.push(Value::Object(tag));
        }
        out
    }

    fn security(&mut self, auth: &ApiAuth) -> Option<Value> {
        match self.schemes.security(auth, &self.values) {
            Ok(v) => Some(v),
            Err(name) => {
                self.notes.lossy(ApiNoteCode::UnsupportedAuth, name);
                None
            }
        }
    }

    fn global_security(
        &mut self,
        auth: &ApiAuth,
        given: Option<&Document>,
        source: Option<&Value>,
    ) -> Option<Value> {
        let same = given
            .and_then(|g| g.collection.as_ref())
            .is_some_and(|c| c.auth == *auth);
        if same {
            return source.and_then(|s| s.get("security")).cloned();
        }
        if matches!(auth.kind, ApiAuthKind::None | ApiAuthKind::Inherit) {
            return None;
        }
        self.security(auth)
    }

    fn operation(
        &mut self,
        group: &Group<'a>,
        original: Option<&Original>,
        global: &Option<Value>,
    ) -> Value {
        let first = group.requests[0];
        let depth = self.enter(first);
        let kept = original.and_then(|o| self.patched(group, o, global));
        let op = match kept {
            Some(op) => op,
            None => self.inferred(group, global),
        };
        self.leave(depth);
        op
    }

    fn secure(
        &mut self,
        request: &'a ApiRequest,
        global: &Option<Value>,
        op: &mut Map<String, Value>,
    ) {
        // A token typed in the header is an authentication for OpenAPI, which ignores the header.
        let header = crate::assemble::header(&request.headers, "authorization");
        let typed = (!header.is_empty()).then(|| {
            let scheme = header.split(' ').next().unwrap_or_default();
            ApiAuth {
                kind: match scheme.to_ascii_lowercase().as_str() {
                    "basic" => ApiAuthKind::Basic,
                    "digest" => ApiAuthKind::Digest,
                    _ => ApiAuthKind::Bearer,
                },
                ..ApiAuth::default()
            }
        });
        let auth = match (&typed, self.tree.own_auth(request)) {
            (Some(t), _) => t.clone(),
            (None, Some(a)) => a.clone(),
            (None, None) => return,
        };
        let secrets = auth.params.iter().any(|(k, v)| {
            portopus_core::api::secret_auth_param(k)
                && (v.secret_id.is_some()
                    || (!v.value.is_empty() && !crate::common::is_reference(&v.value)))
        });
        if secrets || (typed.is_some() && !crate::common::is_reference(header)) {
            self.notes
                .skipped(ApiNoteCode::SecretLeftOut, "authorization");
        }
        if auth.kind == ApiAuthKind::None {
            if global.is_some() {
                op.insert("security".into(), json!([]));
            }
            return;
        }
        if let Some(s) = self.security(&auth)
            && global.as_ref() != Some(&s)
        {
            op.insert("security".into(), s);
        }
    }

    /// Text of a value as an example, unless it is a secret or still has variables.
    fn example(&mut self, name: &str, value: &str) -> Option<String> {
        let value = self.values.fill(value)?;
        if value.is_empty() {
            return None;
        }
        if !self.options.secrets && looks_like_secret(name, &value) {
            self.notes.skipped(ApiNoteCode::SecretLeftOut, name);
            return None;
        }
        Some(value)
    }

    fn parameter(&mut self, place: &str, rows: &[&ApiParam]) -> Value {
        let first = rows[0];
        let examples: Vec<Value> = rows
            .iter()
            .filter_map(|r| self.example(&r.key, &r.value))
            .map(|v| typed(&v))
            .collect();
        let values: Vec<&Value> = examples.iter().collect();
        let mut schema = infer::schema(&values).unwrap_or_else(|| json!({"type": "string"}));
        let mut out = object([("name", first.key.as_str().into()), ("in", place.into())]);
        if let Some(r) = rows.iter().find(|r| !r.description.is_empty()) {
            out.insert("description".into(), r.description.clone().into());
        }
        if place == "path" || rows.iter().any(|r| r.enabled) {
            out.insert("required".into(), true.into());
        }
        // The same name more than once is a list.
        if rows.len() > 1 {
            schema = json!({"type": "array", "items": schema});
        }
        out.insert("schema".into(), schema);
        match (rows.len(), examples.as_slice()) {
            (_, []) => {}
            (1, [one]) => {
                out.insert("example".into(), one.clone());
            }
            (_, many) => {
                out.insert("example".into(), many.to_vec().into());
            }
        }
        Value::Object(out)
    }

    fn parameters(&mut self, group: &Group<'a>) -> Vec<Value> {
        let mut out = Vec::new();
        let (_, names) = target::template(&target::split(&group.requests[0].url).1);
        let variables: Vec<&ApiParam> = group.requests.iter().flat_map(|r| &r.path_vars).collect();
        let mut seen = HashSet::new();
        for name in names {
            if !seen.insert(name.clone()) {
                continue;
            }
            let row = variables.iter().find(|p| p.key == name);
            let made = ApiParam {
                key: name.clone(),
                value: row
                    .map(|p| p.value.clone())
                    .or_else(|| self.values.get(&name).map(str::to_owned))
                    .unwrap_or_default(),
                enabled: true,
                description: row.map(|p| p.description.clone()).unwrap_or_default(),
            };
            out.push(self.parameter("path", &[&made]));
        }
        for place in ["query", "header"] {
            let mut order: Vec<String> = Vec::new();
            let mut rows: HashMap<String, Vec<&ApiParam>> = HashMap::new();
            for r in &group.requests {
                let all = if place == "query" {
                    &r.query
                } else {
                    &r.headers
                };
                let mut own: HashMap<String, Vec<&ApiParam>> = HashMap::new();
                for p in all.iter().filter(|p| !p.key.is_empty()) {
                    let key = match place {
                        "header" => p.key.to_ascii_lowercase(),
                        _ => p.key.clone(),
                    };
                    // What OpenAPI describes in other places.
                    if place == "header"
                        && ["accept", "content-type", "authorization", "cookie"]
                            .contains(&key.as_str())
                    {
                        continue;
                    }
                    if !order.contains(&key) {
                        order.push(key.clone());
                    }
                    own.entry(key).or_default().push(p);
                }
                for (k, v) in own {
                    rows.entry(k).or_insert(v);
                }
            }
            for k in order {
                if let Some(r) = rows.get(&k) {
                    out.push(self.parameter(place, r));
                }
            }
        }
        let first = group.requests[0];
        let cookies = crate::assemble::header(&first.headers, "cookie").to_owned();
        for pair in cookies.split(';') {
            let Some((k, v)) = pair.trim().split_once('=') else {
                continue;
            };
            let literal = self.options.secrets || !looks_like_secret("cookie", v);
            if !literal {
                self.notes.skipped(ApiNoteCode::SecretLeftOut, k);
            }
            let row = crate::assemble::row(k, if literal { v } else { "" }, true);
            out.push(self.parameter("cookie", &[&row]));
        }
        out
    }

    fn form_media(&mut self, rows: &[ApiFormField]) -> Value {
        let mut names: Vec<&str> = Vec::new();
        for r in rows {
            if !r.key.is_empty() && !names.contains(&r.key.as_str()) {
                names.push(&r.key);
            }
        }
        let (mut properties, mut required) = (Map::new(), Vec::new());
        let (mut example, mut encoding) = (Map::new(), Map::new());
        for name in names {
            let own: Vec<&ApiFormField> = rows.iter().filter(|r| r.key == name).collect();
            let mut schema = if own.iter().any(|r| r.file) {
                json!({"type": "string", "contentMediaType": "application/octet-stream"})
            } else {
                let values: Vec<Value> = own
                    .iter()
                    .filter_map(|r| self.example(name, &r.value))
                    .map(|v| typed(&v))
                    .collect();
                let refs: Vec<&Value> = values.iter().collect();
                let one = infer::schema(&refs).unwrap_or_else(|| json!({"type": "string"}));
                match (own.len(), values.as_slice()) {
                    (1, [v]) => {
                        example.insert(name.into(), v.clone());
                    }
                    (n, many) if n > 1 && !many.is_empty() => {
                        example.insert(name.into(), many.to_vec().into());
                    }
                    _ => {}
                }
                one
            };
            if own.len() > 1 {
                schema = json!({"type": "array", "items": schema});
            }
            if let (Some(r), Value::Object(s)) =
                (own.iter().find(|r| !r.description.is_empty()), &mut schema)
            {
                s.insert("description".into(), r.description.clone().into());
            }
            if own.iter().any(|r| r.enabled) {
                required.push(Value::from(name));
            }
            if let Some(t) = own.iter().find_map(|r| r.content_type.clone()) {
                encoding.insert(name.into(), json!({"contentType": t}));
            }
            properties.insert(name.into(), schema);
        }
        let mut schema = object([
            ("type", "object".into()),
            ("properties", Value::Object(properties)),
        ]);
        if !required.is_empty() {
            schema.insert("required".into(), required.into());
        }
        let mut media = object([("schema", Value::Object(schema))]);
        if !example.is_empty() {
            media.insert("example".into(), Value::Object(example));
        }
        if !encoding.is_empty() {
            media.insert("encoding".into(), Value::Object(encoding));
        }
        Value::Object(media)
    }

    /// `content` of the bodies of a group.
    fn content(&mut self, requests: &[&'a ApiRequest]) -> Option<Value> {
        let mut out = Map::new();
        let mut raw: Vec<(String, Vec<(String, Value)>)> = Vec::new();
        for r in requests {
            let Some(media) = body_media(r) else { continue };
            let media = match essence(&media) {
                m if m.starts_with("multipart/") => m,
                _ => media,
            };
            let b = &r.body;
            match b.mode {
                ApiBodyMode::None => {}
                ApiBodyMode::File => {
                    out.entry(media).or_insert_with(|| json!({}));
                }
                ApiBodyMode::UrlEncoded => {
                    let rows: Vec<ApiFormField> = b
                        .url_encoded
                        .iter()
                        .map(|p| ApiFormField {
                            key: p.key.clone(),
                            value: p.value.clone(),
                            enabled: p.enabled,
                            description: p.description.clone(),
                            ..ApiFormField::default()
                        })
                        .collect();
                    if !out.contains_key(&media) {
                        let m = self.form_media(&rows);
                        out.insert(media, m);
                    }
                }
                ApiBodyMode::FormData => {
                    if !out.contains_key(&media) {
                        let m = self.form_media(&b.form);
                        out.insert(media, m);
                    }
                }
                ApiBodyMode::Raw | ApiBodyMode::Graphql => {
                    let value = if b.mode == ApiBodyMode::Graphql {
                        let mut v = object([("query", b.graphql_query.as_str().into())]);
                        if let Some(vars) = parse_json(&b.graphql_variables, &self.values) {
                            v.insert("variables".into(), vars);
                        }
                        if !b.graphql_operation.is_empty() {
                            v.insert("operationName".into(), b.graphql_operation.as_str().into());
                        }
                        Value::Object(v)
                    } else {
                        body_value(&media, &b.raw, &self.values)
                    };
                    if is_json(&media) && value.is_string() && !b.raw.trim_start().starts_with('"')
                    {
                        self.notes.lossy(ApiNoteCode::InvalidPart, "JSON");
                    }
                    let value = self.without_secrets(value);
                    match raw.iter_mut().find(|(m, _)| *m == media) {
                        Some((_, all)) => all.push((r.name.clone(), value)),
                        None => raw.push((media, vec![(r.name.clone(), value)])),
                    }
                }
            }
        }
        for (media, named) in raw {
            out.insert(media.clone(), media_object(&media, &named));
        }
        (!out.is_empty()).then_some(Value::Object(out))
    }

    /// Fields named like a secret lose their value.
    fn without_secrets(&mut self, mut value: Value) -> Value {
        fn walk(value: &mut Value, found: &mut Vec<String>) {
            match value {
                Value::Object(o) => {
                    for (k, v) in o {
                        match v {
                            Value::String(s) if looks_like_secret(k, s) => {
                                found.push(k.clone());
                                s.clear();
                            }
                            v => walk(v, found),
                        }
                    }
                }
                Value::Array(a) => a.iter_mut().for_each(|v| walk(v, found)),
                _ => {}
            }
        }
        if !self.options.secrets {
            let mut found = Vec::new();
            walk(&mut value, &mut found);
            for k in found {
                self.notes.skipped(ApiNoteCode::SecretLeftOut, k);
            }
        }
        value
    }

    fn examples_of(&self, requests: &[&ApiRequest]) -> Vec<&'a ApiExample> {
        if !self.options.examples {
            return Vec::new();
        }
        let mut out: Vec<&ApiExample> = self
            .doc
            .examples
            .iter()
            .filter(|e| requests.iter().any(|r| r.id == e.request_id))
            .collect();
        out.sort_by(|a, b| a.sort.total_cmp(&b.sort));
        out
    }

    fn responses(&mut self, examples: &[&ApiExample]) -> Map<String, Value> {
        let mut order: Vec<(String, Vec<&ApiExample>)> = Vec::new();
        for e in examples {
            let from = e
                .extra
                .get(EXTRA)
                .map(|x| text(x, "response"))
                .unwrap_or_default();
            let code = match e.status {
                _ if !from.is_empty() => from.to_owned(),
                n if (100..600).contains(&n) => n.to_string(),
                _ => "default".to_owned(),
            };
            match order.iter_mut().find(|(c, _)| *c == code) {
                Some((_, all)) => all.push(e),
                None => order.push((code, vec![e])),
            }
        }
        let mut out = Map::new();
        for (code, all) in order {
            let first = all[0];
            let about = [first.status_text.as_str(), first.name.as_str()]
                .into_iter()
                .find(|t| !t.is_empty())
                .unwrap_or("Response");
            let about = if all.len() == 1 && !first.name.is_empty() {
                &first.name
            } else {
                about
            };
            let mut response = object([("description", about.into())]);
            let mut headers = Map::new();
            for h in all.iter().flat_map(|e| &e.headers) {
                if h.key.is_empty() || h.key.eq_ignore_ascii_case("content-type") {
                    continue;
                }
                if headers
                    .keys()
                    .any(|k: &String| k.eq_ignore_ascii_case(&h.key))
                {
                    continue;
                }
                let cookie = h.key.eq_ignore_ascii_case("set-cookie") && !self.options.secrets;
                let example = if cookie {
                    None
                } else {
                    self.example(&h.key, &h.value)
                };
                let example = example.map(|v| typed(&v));
                let values: Vec<&Value> = example.iter().collect();
                let mut one = object([(
                    "schema",
                    infer::schema(&values).unwrap_or_else(|| json!({"type": "string"})),
                )]);
                if !h.description.is_empty() {
                    one.insert("description".into(), h.description.clone().into());
                }
                if let Some(v) = example {
                    one.insert("example".into(), v);
                }
                headers.insert(h.key.clone(), Value::Object(one));
            }
            if !headers.is_empty() {
                response.insert("headers".into(), Value::Object(headers));
            }
            let mut contents: Vec<(String, Vec<(String, Value)>)> = Vec::new();
            for e in all.iter().filter(|e| !e.body.is_empty()) {
                let media = example_media(e);
                let value = body_value(&media, &e.body, &self.values);
                let value = self.without_secrets(value);
                match contents.iter_mut().find(|(m, _)| *m == media) {
                    Some((_, named)) => named.push((e.name.clone(), value)),
                    None => contents.push((media, vec![(e.name.clone(), value)])),
                }
            }
            if !contents.is_empty() {
                let content: Map<String, Value> = contents
                    .into_iter()
                    .map(|(m, named)| {
                        let v = media_object(&m, &named);
                        (m, v)
                    })
                    .collect();
                response.insert("content".into(), Value::Object(content));
            }
            out.insert(code, Value::Object(response));
        }
        out
    }

    fn inferred(&mut self, group: &Group<'a>, global: &Option<Value>) -> Value {
        let first = group.requests[0];
        let mut op = Map::new();
        if let Some(t) = self.tag(first) {
            op.insert("tags".into(), json!([t]));
        }
        op.insert("summary".into(), first.name.clone().into());
        if !first.description.is_empty() {
            op.insert("description".into(), first.description.clone().into());
        }
        let parameters = self.parameters(group);
        let mut inferred = !parameters.is_empty();
        if !parameters.is_empty() {
            op.insert("parameters".into(), parameters.into());
        }
        if let Some(content) = self.content(&group.requests) {
            inferred = true;
            op.insert("requestBody".into(), json!({"content": content}));
        }
        let examples = self.examples_of(&group.requests);
        let responses = self.responses(&examples);
        if !responses.is_empty() {
            inferred = true;
            op.insert("responses".into(), Value::Object(responses));
        }
        self.secure(first, global, &mut op);
        for r in &group.requests {
            if !r.scripts.pre_request.is_empty() || !r.scripts.test.is_empty() {
                self.notes.skipped(ApiNoteCode::UnsupportedField, "scripts");
            }
        }
        if inferred {
            self.notes.info(
                ApiNoteCode::InferredSchema,
                format!("{} {}", group.method, group.path),
            );
        }
        Value::Object(op)
    }

    /// The operation of the original specification with the edits of the user, when it still is
    /// the same method and path.
    fn patched(
        &mut self,
        group: &Group<'a>,
        original: &Original,
        global: &Option<Value>,
    ) -> Option<Value> {
        let r = *group.requests.iter().find(|r| {
            operation_key(r).is_some_and(|k| k == format!("{} {}", group.method, group.path))
        })?;
        let key = operation_key(r)?;
        let given = original
            .given
            .requests
            .iter()
            .find(|g| operation_key(g) == Some(key))?;
        if given.url != r.url || given.method != r.method {
            return None;
        }
        let item = original.root.get("paths")?.get(&group.path)?;
        let refs = Resolver::new(&original.root);
        let item = refs.at(item);
        let method = group.method.to_ascii_lowercase();
        let Value::Object(mut op) = item.get(&method)?.clone() else {
            return None;
        };
        let changed = differences(given, r);
        for field in &changed {
            match field.as_str() {
                "name" => {
                    op.insert("summary".into(), r.name.clone().into());
                }
                "description" => {
                    let d = r.description.trim_start_matches("**Deprecated.**").trim();
                    op.insert("description".into(), d.into());
                }
                "auth" => {
                    op.shift_remove("security");
                    self.secure(r, global, &mut op);
                    if r.auth.kind == ApiAuthKind::Inherit {
                        op.shift_remove("security");
                    }
                }
                "body" => self.patch_body(r, &refs, &mut op),
                f if f.starts_with("body.") => self.patch_body(r, &refs, &mut op),
                f => self.patch_parameter(r, f, &refs, item, &mut op),
            }
        }
        if let Some(id) = operation_id(r) {
            op.insert("operationId".into(), id.into());
        }
        let first_tag = list(item.get(&method)?, "tags").first().cloned();
        let folder = |d: &Document, r: &ApiRequest| {
            d.folders
                .iter()
                .find(|f| Some(&f.id) == r.folder_id.as_ref())
                .map(|f| f.name.clone())
        };
        if folder(self.doc, r) != folder(&original.given, given)
            && let Some(tag) = self.tag(r)
        {
            let mut tags = vec![Value::from(tag)];
            tags.extend(
                list(item.get(&method)?, "tags")
                    .iter()
                    .filter(|t| Some(*t) != first_tag.as_ref())
                    .cloned(),
            );
            op.insert("tags".into(), tags.into());
        }
        // Examples the user saved, besides those the specification already gives.
        let known: HashSet<(u16, &str)> = original
            .given
            .examples
            .iter()
            .filter(|e| e.request_id == given.id)
            .map(|e| (e.status, e.body.as_str()))
            .collect();
        let new: Vec<&ApiExample> = self
            .examples_of(&group.requests)
            .into_iter()
            .filter(|e| !known.contains(&(e.status, e.body.as_str())))
            .collect();
        if !new.is_empty() {
            self.add_examples(&new, &refs, &mut op);
        }
        Some(Value::Object(op))
    }

    fn patch_body(&mut self, r: &'a ApiRequest, refs: &Resolver, op: &mut Map<String, Value>) {
        let old = op
            .get("requestBody")
            .map(|b| refs_at(refs, b))
            .unwrap_or_default();
        let Some(Value::Object(new)) = self.content(&[r]) else {
            op.shift_remove("requestBody");
            return;
        };
        let mut body = match old {
            Value::Object(o) => o,
            _ => Map::new(),
        };
        let mut content = match body.shift_remove("content") {
            Some(Value::Object(c)) => c,
            _ => Map::new(),
        };
        for (media, made) in new {
            let Some(Value::Object(kept)) = content.get_mut(&media) else {
                // The specification does not have this type: it is described by the example.
                self.notes.info(ApiNoteCode::InferredSchema, media.clone());
                content.insert(media, made);
                continue;
            };
            // The schema stays, with the new example.
            kept.shift_remove("examples");
            match made.get("example") {
                Some(e) => kept.insert("example".into(), e.clone()),
                None => kept.shift_remove("example"),
            };
        }
        body.insert("content".into(), Value::Object(content));
        op.insert("requestBody".into(), Value::Object(body));
    }

    /// `query.limit`: a new value is a new example, and a deleted row, a deleted parameter.
    fn patch_parameter(
        &mut self,
        r: &'a ApiRequest,
        field: &str,
        refs: &Resolver,
        item: &Value,
        op: &mut Map<String, Value>,
    ) {
        let Some((part, name)) = field.split_once('.') else {
            return;
        };
        let (place, rows) = match part {
            "query" => ("query", &r.query),
            "headers" => ("header", &r.headers),
            "pathVars" => ("path", &r.path_vars),
            _ => return,
        };
        if place == "header"
            && ["accept", "content-type", "authorization", "cookie"]
                .iter()
                .any(|h| name.eq_ignore_ascii_case(h))
        {
            return;
        }
        let same = |p: &Value| {
            let p = refs_at(refs, p);
            text(&p, "in") == place
                && match place {
                    "header" => text(&p, "name").eq_ignore_ascii_case(name),
                    _ => text(&p, "name") == name,
                }
        };
        let rows: Vec<&ApiParam> = rows.iter().filter(|p| p.key == name).collect();
        let mut all = match op.shift_remove("parameters") {
            Some(Value::Array(a)) => a,
            _ => Vec::new(),
        };
        let at = all.iter().position(same);
        let shared = list(item, "parameters").iter().find(|p| same(p));
        let old = at
            .map(|i| refs_at(refs, &all[i]))
            .or(shared.map(|p| refs_at(refs, p)));
        match (old, rows.as_slice()) {
            (None, []) => {}
            (Some(_), []) => {
                if let Some(i) = at {
                    all.remove(i);
                } else {
                    self.notes.lossy(ApiNoteCode::UnsupportedField, field);
                }
            }
            (None, rows) => {
                // A row made from an object or from part of a list, or one the user added.
                let made = self.parameter(place, rows);
                self.notes.info(ApiNoteCode::InferredSchema, field);
                all.push(made);
            }
            (Some(Value::Object(mut p)), rows) => {
                let made = self.parameter(place, rows);
                let schema = p
                    .get("schema")
                    .map(|s| refs_at(refs, s))
                    .unwrap_or_default();
                let kind = super::schema::kind(&schema).unwrap_or("string");
                if matches!(kind, "object" | "array") && rows.len() == 1 {
                    // One text for the whole list does not say how to split it.
                    self.notes.lossy(ApiNoteCode::UnsupportedField, field);
                } else if let Some(e) = made.get("example") {
                    p.shift_remove("examples");
                    let e = match kind {
                        "string" => crate::assemble::scalar(e).into(),
                        _ => e.clone(),
                    };
                    p.insert("example".into(), e);
                }
                match at {
                    Some(i) => all[i] = Value::Object(p),
                    None => all.push(Value::Object(p)),
                }
            }
            _ => {}
        }
        if !all.is_empty() {
            op.insert("parameters".into(), all.into());
        }
    }

    fn add_examples(&mut self, new: &[&ApiExample], refs: &Resolver, op: &mut Map<String, Value>) {
        let made = self.responses(new);
        let mut responses = match op.shift_remove("responses") {
            Some(Value::Object(o)) => o,
            _ => Map::new(),
        };
        for (code, response) in made {
            let Some(old) = responses.get(&code) else {
                responses.insert(code, response);
                continue;
            };
            let Value::Object(mut old) = refs_at(refs, old) else {
                continue;
            };
            let mut content = match old.shift_remove("content") {
                Some(Value::Object(c)) => c,
                _ => Map::new(),
            };
            for (media, m) in fields(&response, "content") {
                let Some(Value::Object(kept)) = content.get_mut(media) else {
                    content.insert(media.clone(), m.clone());
                    continue;
                };
                let mut examples = match kept.shift_remove("examples") {
                    Some(Value::Object(e)) => e,
                    _ => Map::new(),
                };
                if let Some(e) = kept.shift_remove("example") {
                    examples.insert("default".into(), json!({"value": e}));
                }
                for e in new.iter().filter(|e| example_media(e) == *media) {
                    let from = e.extra.get(EXTRA).map(|x| text(x, "response"));
                    if e.status.to_string() != code && from != Some(code.as_str()) {
                        continue;
                    }
                    let value = body_value(media, &e.body, &self.values);
                    let value = self.without_secrets(value);
                    let key = key_of(&e.name, &examples);
                    examples.insert(key, json!({"summary": e.name, "value": value}));
                }
                kept.insert("examples".into(), Value::Object(examples));
            }
            if !content.is_empty() {
                old.insert("content".into(), Value::Object(content));
            }
            responses.insert(code, Value::Object(old));
        }
        op.insert("responses".into(), Value::Object(responses));
    }
}

fn refs_at(refs: &Resolver, value: &Value) -> Value {
    match super::reference(value) {
        Some(r) => refs
            .find(r)
            .and_then(|v| refs.resolve(v))
            .cloned()
            .unwrap_or_default(),
        None => value.clone(),
    }
}

fn example_media(e: &ApiExample) -> String {
    match crate::assemble::header(&e.headers, "content-type") {
        "" => crate::common::content_type_of(e.language)
            .unwrap_or("text/plain")
            .to_owned(),
        m if is_json(m) || is_lines(&essence(m)) => essence(m),
        m => m.to_owned(),
    }
}
