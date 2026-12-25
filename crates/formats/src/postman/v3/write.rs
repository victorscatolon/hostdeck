//! From our records to the content of each file, changing only what was edited.
use super::*;
use crate::postman::patch::collapse;
use crate::postman::shared::*;
use crate::yaml::{self, Quote};

/// What to do with the value of a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Secrets {
    /// Only to compare with the file it was read from.
    Compare,
    /// Export with `WriteOptions::secrets`.
    Include,
    /// Export without them.
    Omit,
    /// Linked folder.
    Refer,
}

/// The file as it is on the disk, and its path before moving or renaming.
#[derive(Debug, Clone, Copy)]
pub struct Existing<'a> {
    pub path: &'a str,
    pub text: &'a str,
}

pub(super) struct Out {
    secrets: Secrets,
    pub notes: Notes,
    /// Beginning of the names of the references of this file.
    scope: String,
}

const REQUEST_KEYS: &[&str] = &[
    "$kind",
    "id",
    "name",
    "description",
    "url",
    "query",
    "variables",
    "operationName",
    "methodPath",
    "message",
    "metadata",
    "schema",
    "method",
    "headers",
    "pathVariables",
    "queryParams",
    "body",
    "auth",
    "scripts",
    "settings",
    "examples",
    "order",
];
const DEFINITION_KEYS: &[&str] = &[
    "$kind",
    "id",
    "name",
    "description",
    "variables",
    "scripts",
    "auth",
    "order",
];
const EXAMPLE_KEYS: &[&str] = &["$kind", "id", "name", "request", "response", "order"];
const ENVIRONMENT_KEYS: &[&str] = &["name", "values"];

fn put(map: &mut Map<String, Value>, key: &str, value: impl Into<Value>) {
    map.insert(key.into(), value.into());
}

fn put_text(map: &mut Map<String, Value>, key: &str, text: &str) {
    if !text.is_empty() {
        put(map, key, text);
    }
}

fn put_list(map: &mut Map<String, Value>, key: &str, list: Vec<Value>) {
    if !list.is_empty() {
        put(map, key, list);
    }
}

fn param_out(p: &ApiParam) -> Value {
    let mut out = Map::new();
    put(&mut out, "key", p.key.as_str());
    put(&mut out, "value", p.value.as_str());
    put_text(&mut out, "description", &p.description);
    if !p.enabled {
        put(&mut out, "disabled", true);
    }
    out.into()
}

fn params_out(list: &[ApiParam]) -> Vec<Value> {
    list.iter().map(param_out).collect()
}

/// Lower case letters, digits and dashes, short.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 40 {
            break;
        }
    }
    out.trim_end_matches('-').to_owned()
}

impl Out {
    fn new(secrets: Secrets) -> Self {
        Self {
            secrets,
            notes: Notes::default(),
            scope: String::new(),
        }
    }

    pub fn compare() -> Self {
        Self::new(Secrets::Compare)
    }

    pub fn export(options: &WriteOptions) -> Self {
        Self::new(match options.secrets {
            true => Secrets::Include,
            false => Secrets::Omit,
        })
    }

    fn refer(id: &str, name: &str) -> Self {
        let mark = patch::fingerprint(&id.into());
        let name = slug(name);
        Self {
            scope: match name.is_empty() {
                true => mark[..8].to_owned(),
                false => format!("{name}-{}", &mark[..8]),
            },
            ..Self::new(Secrets::Refer)
        }
    }

    fn parameter(&mut self, key: &str, value: &ApiValue, before: Option<&ApiAuth>) -> String {
        let linked = value.secret_id.is_some() || value.credential.is_some();
        if !linked && !is_secret_param(key) {
            return value.value.clone();
        }
        match self.secrets {
            Secrets::Compare | Secrets::Include => value.value.clone(),
            Secrets::Omit => secret_out(value, &WriteOptions::default(), key, &mut self.notes),
            Secrets::Refer => {
                // The name stays when the value changes: another computer already knows it.
                let known = before
                    .and_then(|a| a.params.get(key))
                    .filter(|v| referenced_secret(&v.value).is_some());
                if !linked && (value.value.is_empty() || is_reference(&value.value)) {
                    return match known {
                        // Not filled in on this computer.
                        Some(reference) if value.value.is_empty() => reference.value.clone(),
                        _ => value.value.clone(),
                    };
                }
                match known {
                    Some(reference) => reference.value.clone(),
                    None => secret_reference(&format!("{}-{}", self.scope, slug(key))),
                }
            }
        }
    }

    fn auth(&mut self, auth: &ApiAuth, before: Option<&ApiAuth>) -> Option<Value> {
        if auth.kind == ApiAuthKind::Inherit {
            return None;
        }
        let Some(name) = auth_name(auth) else {
            self.notes.skipped(ApiNoteCode::UnsupportedAuth, "");
            return None;
        };
        let mut out = Map::new();
        put(&mut out, "type", name);
        if auth.kind != ApiAuthKind::None {
            let credentials: Vec<Value> = auth
                .params
                .iter()
                .map(|(key, value)| {
                    let text = self.parameter(key, value, before);
                    json!({"key": key, "value": text})
                })
                .collect();
            put(&mut out, "credentials", credentials);
        }
        Some(out.into())
    }

    fn variable(&mut self, v: &ApiVariable) -> Map<String, Value> {
        let mut out = Map::new();
        put(&mut out, "key", v.key.as_str());
        let linked = v.value.secret_id.is_some() || v.value.credential.is_some();
        if !v.secret && !linked {
            put(&mut out, "value", v.value.value.as_str());
        } else {
            match self.secrets {
                Secrets::Compare => {
                    if !v.value.value.is_empty() {
                        put(&mut out, "value", v.value.value.as_str());
                    }
                    put(&mut out, "secret", true);
                }
                // The format has no place for the value of a secret variable.
                Secrets::Include => {
                    put(&mut out, "value", v.value.value.as_str());
                    self.notes
                        .lossy(ApiNoteCode::UnsupportedField, v.key.clone());
                }
                Secrets::Omit => {
                    secret_out(&v.value, &WriteOptions::default(), &v.key, &mut self.notes);
                    put(&mut out, "secret", true);
                }
                Secrets::Refer => put(&mut out, "secret", true),
            }
        }
        out
    }

    fn variables(&mut self, list: &[ApiVariable], enabled: bool) -> Vec<Value> {
        list.iter()
            .map(|v| {
                let mut out = self.variable(v);
                if enabled {
                    put(&mut out, "enabled", v.enabled);
                } else if !v.enabled {
                    put(&mut out, "disabled", true);
                }
                put_text(&mut out, "description", &v.description);
                out.into()
            })
            .collect()
    }

    fn definition(
        &mut self,
        (name, file): (&str, &str),
        description: &str,
        variables: &[ApiVariable],
        scripts: &ApiScripts,
        (auth, before): (&ApiAuth, Option<&ApiAuth>),
    ) -> Value {
        let mut out = Map::new();
        put(&mut out, "$kind", "collection");
        if name != file {
            put(&mut out, "name", name);
        }
        put_text(&mut out, "description", description);
        put_list(&mut out, "variables", self.variables(variables, false));
        put_list(
            &mut out,
            "scripts",
            scripts_out(scripts, ["http:beforeRequest", "http:afterResponse"]),
        );
        if let Some(auth) = self.auth(auth, before) {
            put(&mut out, "auth", auth);
        }
        out.into()
    }

    pub fn collection(&mut self, c: &ApiCollection, file: &str, before: Option<&ApiAuth>) -> Value {
        if c.settings != ApiSettings::default() {
            self.notes.lossy(ApiNoteCode::UnsupportedField, "settings");
        }
        let auth = (&c.auth, before);
        self.definition(
            (&c.name, file),
            &c.description,
            &c.variables,
            &c.scripts,
            auth,
        )
    }

    pub fn folder(&mut self, f: &ApiFolder, file: &str, before: Option<&ApiAuth>) -> Value {
        if f.settings != ApiSettings::default() {
            self.notes.lossy(ApiNoteCode::UnsupportedField, "settings");
        }
        if !f.variables.is_empty() {
            // Written, but Postman does not read them.
            self.notes.lossy(ApiNoteCode::UnsupportedField, "variables");
        }
        let auth = (&f.auth, before);
        self.definition(
            (&f.name, file),
            &f.description,
            &f.variables,
            &f.scripts,
            auth,
        )
    }

    pub fn request(
        &mut self,
        r: &ApiRequest,
        kind: Kind,
        file: &str,
        before: Option<&ApiAuth>,
    ) -> Value {
        let mut out = Map::new();
        put(&mut out, "$kind", kind.name());
        if r.name != file {
            put(&mut out, "name", r.name.as_str());
        }
        put_text(&mut out, "description", &r.description);
        put(&mut out, "url", join_query(&r.url, &r.query));
        match kind {
            Kind::Http => {
                let method = if r.method.is_empty() {
                    "GET"
                } else {
                    &r.method
                };
                put(&mut out, "method", method);
                put_list(&mut out, "headers", params_out(&r.headers));
                put_list(&mut out, "pathVariables", params_out(&r.path_vars));
                put_list(&mut out, "queryParams", params_out(&r.query));
                if let Some(body) = body_out(&r.body) {
                    put(&mut out, "body", body);
                }
            }
            Kind::Graphql => {
                put(&mut out, "query", r.body.graphql_query.as_str());
                put_text(&mut out, "variables", &r.body.graphql_variables);
                put_text(&mut out, "operationName", &r.body.graphql_operation);
                put_list(&mut out, "headers", params_out(&r.headers));
            }
            Kind::WebSocket => {
                put_list(&mut out, "headers", params_out(&r.headers));
                put_list(&mut out, "queryParams", params_out(&r.query));
            }
            Kind::Grpc => {
                put(
                    &mut out,
                    "methodPath",
                    format!("{}/{}", r.grpc.service, r.grpc.method),
                );
                put(&mut out, "message", json!({"content": r.grpc.message}));
                put_list(&mut out, "metadata", params_out(&r.headers));
                if let Some(path) = r.grpc.proto_paths.first().filter(|_| !r.grpc.reflection) {
                    put(
                        &mut out,
                        "schema",
                        json!({"source": "file", "location": path}),
                    );
                }
            }
        }
        if let Some(auth) = self.auth(&r.auth, before) {
            put(&mut out, "auth", auth);
        }
        let names = match kind {
            Kind::Http | Kind::WebSocket => ["beforeRequest", "afterResponse"],
            Kind::Graphql => ["beforeQuery", "afterResponse"],
            Kind::Grpc => ["beforeInvoke", "afterResponse"],
        };
        put_list(&mut out, "scripts", scripts_out(&r.scripts, names));
        let mut settings = settings_out(&r.settings, &mut self.notes);
        if kind == Kind::Grpc && r.grpc.tls {
            put(&mut settings, "secureConnection", true);
        }
        if !settings.is_empty() {
            put(&mut out, "settings", settings);
        }
        out.into()
    }

    pub fn example(&mut self, e: &ApiExample, file: &str) -> Value {
        let mut out = Map::new();
        put(&mut out, "$kind", "http-example");
        if e.name != file {
            put(&mut out, "name", e.name.as_str());
        }
        let mut response = Map::new();
        put(&mut response, "statusCode", e.status);
        put(&mut response, "statusText", e.status_text.as_str());
        put_list(&mut response, "headers", params_out(&e.headers));
        let kind = language_name(e.language);
        put(
            &mut response,
            "body",
            json!({"type": kind, "content": e.body}),
        );
        put(&mut out, "response", response);
        out.into()
    }

    /// The request an example came from, without authentication.
    pub fn original(&mut self, r: &ApiRequest) -> Value {
        let whole = Out::export(&WriteOptions::default()).request(r, Kind::Http, "", None);
        let Value::Object(whole) = whole else {
            return Value::Null;
        };
        const KEYS: [&str; 6] = [
            "url",
            "method",
            "headers",
            "pathVariables",
            "queryParams",
            "body",
        ];
        let mine = whole
            .into_iter()
            .filter(|(k, _)| KEYS.contains(&k.as_str()));
        compact(Value::Object(mine.collect()), None)
    }

    pub fn environment(&mut self, env: &ApiEnvironment, enabled: bool) -> Value {
        let values = self.variables(&env.variables, enabled);
        json!({"name": env.name, "values": values})
    }
}

fn scripts_out(scripts: &ApiScripts, names: [&str; 2]) -> Vec<Value> {
    names
        .into_iter()
        .zip([&scripts.pre_request, &scripts.test])
        .filter(|(_, code)| !code.is_empty())
        .map(|(name, code)| json!({"type": name, "code": code, "language": "text/javascript"}))
        .collect()
}

fn body_out(body: &ApiBody) -> Option<Value> {
    let (kind, content) = match body.mode {
        ApiBodyMode::None => return None,
        ApiBodyMode::Raw => (language_name(body.language), body.raw.as_str().into()),
        ApiBodyMode::UrlEncoded => ("urlencoded", params_out(&body.url_encoded).into()),
        ApiBodyMode::FormData => ("formdata", body.form.iter().map(field_out).collect()),
        ApiBodyMode::File => {
            let path = body.file_path.as_deref().unwrap_or_default();
            ("file", json!({ "src": path }))
        }
        ApiBodyMode::Graphql => {
            let mut content = Map::new();
            put(&mut content, "query", body.graphql_query.as_str());
            put_text(&mut content, "variables", &body.graphql_variables);
            put_text(&mut content, "operationName", &body.graphql_operation);
            ("graphql", content.into())
        }
    };
    Some(json!({"type": kind, "content": content}))
}

fn field_out(f: &ApiFormField) -> Value {
    let mut out = Map::new();
    put(&mut out, "type", if f.file { "file" } else { "text" });
    put(&mut out, "key", f.key.as_str());
    if f.file {
        let src = match f.files.as_slice() {
            [one] => json!(one),
            many => json!(many),
        };
        put(&mut out, "src", src);
    } else {
        put(&mut out, "value", f.value.as_str());
    }
    if let Some(kind) = &f.content_type {
        put(&mut out, "contentType", kind.as_str());
    }
    put_text(&mut out, "description", &f.description);
    if !f.enabled {
        put(&mut out, "disabled", true);
    }
    out.into()
}

/// Lists of names and values that the file does not have yet, as an object when nothing else is in
/// them: it is how Postman writes them.
pub(super) fn compact(mut value: Value, old: Option<&Map<String, Value>>) -> Value {
    let new = |key: &str| old.is_none_or(|o| !o.contains_key(key));
    let short = |value: Option<&mut Value>| {
        if let Some(value) = value
            && let Some(map) = value.as_array().and_then(|l| collapse(l, &Map::new()))
            && !map.is_empty()
        {
            *value = map.into();
        }
    };
    for key in ["headers", "queryParams", "metadata"] {
        if new(key) {
            short(value.get_mut(key));
        }
    }
    if new("auth") {
        short(value.get_mut("auth").and_then(|a| a.get_mut("credentials")));
    }
    if new("body")
        && let Some(body) = value.get_mut("body")
        && body["type"] == "urlencoded"
    {
        short(body.get_mut("content"));
    }
    if new("response") {
        short(value.get_mut("response").and_then(|r| r.get_mut("headers")));
    }
    value
}

/// Puts each new field where Postman would, and leaves the others where they are.
fn arrange(value: Value, old: &Map<String, Value>, order: &[&str]) -> Value {
    let Value::Object(mut map) = value else {
        return value;
    };
    let rank = |key: &str| order.iter().position(|k| *k == key).unwrap_or(order.len());
    let mut keys: Vec<String> = old
        .keys()
        .filter(|k| map.contains_key(*k))
        .cloned()
        .collect();
    for key in map.keys().filter(|k| !old.contains_key(*k)) {
        let after = keys.iter().rposition(|k| rank(k) <= rank(key));
        keys.insert(after.map_or(0, |i| i + 1), key.clone());
    }
    let pairs = keys.into_iter().filter_map(|k| {
        let value = map.shift_remove(&k)?;
        Some((k, value))
    });
    Value::Object(pairs.collect())
}

/// Text of a new file.
fn create(new: Value, order: Option<f64>) -> String {
    let mut new = compact(new, None);
    if let Some(order) = order {
        new["order"] = number(order);
    }
    yaml::write_document(&new, Quote::Double)
}

/// Text of the file with `new` in it. `old` is what [`Out::compare`] makes of its content.
fn merge(
    (text, map, old): (&str, &Map<String, Value>, Value),
    new: Value,
    order: Option<f64>,
    keys: &[&str],
) -> String {
    let theirs = read::without(map, &["order"]);
    let mut differ = Differ {
        verbatim: true,
        ..Differ::default()
    };
    let patch = patch::diff(&mut differ, &old, &theirs.into());
    let mut value = match patch {
        Some(patch) => patch::apply(new, &patch),
        None => new,
    };
    match (order, map.get("order")) {
        (Some(order), _) => value["order"] = number(order),
        (None, Some(order)) => value["order"] = order.clone(),
        (None, None) => {}
    }
    yaml::edit(text, &arrange(compact(value, Some(map)), map, keys))
}

/// Without decimals when there are none.
pub(super) fn number(order: f64) -> Value {
    if order.fract() == 0.0 && order.abs() < 9e15 {
        return (order as i64).into();
    }
    order.into()
}

/// The value of a secret has no place in the file, even if someone wrote it there.
fn drop_secret_values(map: &mut Map<String, Value>, key: &str) {
    for v in map
        .get_mut(key)
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(v) = v.as_object_mut()
            && (v.get("secret") == Some(&true.into()) || str_field(v, "type") == "secret")
        {
            v.shift_remove("value");
            // Postman does not look at `type`: without this it would be an ordinary variable.
            v.insert("secret".into(), true.into());
        }
    }
}

fn content(text: &str) -> Result<Map<String, Value>> {
    match yaml::parse(text)? {
        Value::Object(map) => Ok(map),
        Value::Null => Ok(Map::new()),
        _ => Err(Error::invalid("the file is not a mapping")),
    }
}

fn sort_out(sort: f64, map: &Map<String, Value>) -> Option<f64> {
    // The file had none, and the item was not moved.
    let kept = sort >= UNORDERED && !map.contains_key("order");
    (!kept).then_some(sort)
}

fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

/// `root` is the name of the linked folder, which names the collection if the file does not.
pub fn write_collection(c: &ApiCollection, root: &str, old: Option<&str>) -> Result<String> {
    let mut out = Out::refer(&c.id, &c.name);
    let Some(text) = old else {
        // Always with its name: the folder may be cloned with another.
        return Ok(create(out.collection(c, "", None), None));
    };
    let mut map = content(text)?;
    drop_secret_values(&mut map, "variables");
    let before = read::Reader::exact().collection(&map, root);
    let old = Out::compare().collection(&before, root, None);
    let new = out.collection(c, root, Some(&before.auth));
    Ok(merge((text, &map, old), new, None, DEFINITION_KEYS))
}

/// `folder` is the path of the folder. The file is [`definition_path`].
pub fn write_folder(f: &ApiFolder, folder: &str, old: Option<Existing<'_>>) -> Result<String> {
    let mut out = Out::refer(&f.id, &f.name);
    let Some(existing) = old else {
        return Ok(create(out.folder(f, last(folder), None), Some(f.sort)));
    };
    let mut map = content(existing.text)?;
    drop_secret_values(&mut map, "variables");
    let file = last(
        existing
            .path
            .rsplit_once("/.resources/")
            .map_or("", |p| p.0),
    );
    let before = read::Reader::exact().folder(&map, file);
    let old = Out::compare().folder(&before, file, None);
    let new = out.folder(f, last(folder), Some(&before.auth));
    let order = sort_out(f.sort, &map);
    Ok(merge(
        (existing.text, &map, old),
        new,
        order,
        DEFINITION_KEYS,
    ))
}

fn examples_field(request: &str) -> Value {
    let stem = stem(request);
    format!("./.resources/{stem}.resources/examples").into()
}

/// `examples`: the request has some, and the file has to point to them.
pub fn write_request(
    r: &ApiRequest,
    path: &str,
    old: Option<Existing<'_>>,
    examples: bool,
) -> Result<String> {
    let mut out = Out::refer(&r.id, &r.name);
    let Some(existing) = old else {
        let mut new = out.request(r, Kind::of(r, None), stem(path), None);
        if examples {
            new["examples"] = examples_field(path);
        }
        return Ok(create(new, Some(r.sort)));
    };
    let refused = || unsupported("this kind of request cannot be edited");
    let map = content(existing.text)?;
    let kind = Kind::named(str_field(&map, "$kind")).ok_or_else(refused)?;
    let file = stem(existing.path);
    let before = read::Reader::exact()
        .request(&map, file)
        .map_err(|_| refused())?;
    let mut old = Out::compare().request(&before, kind, file, None);
    if map.contains_key("examples") {
        old["examples"] = examples_field(existing.path);
    }
    let kind = Kind::of(r, Some(kind));
    let mut new = out.request(r, kind, stem(path), Some(&before.auth));
    if examples {
        new["examples"] = examples_field(path);
    }
    let order = sort_out(r.sort, &map);
    Ok(merge((existing.text, &map, old), new, order, REQUEST_KEYS))
}

/// `r` is the request the example came from, kept in a new file so that Postman can show it.
pub fn write_example(
    e: &ApiExample,
    r: &ApiRequest,
    path: &str,
    old: Option<Existing<'_>>,
) -> Result<String> {
    let mut out = Out::refer(&e.id, &e.name);
    let mut new = out.example(e, stem(path));
    let Some(existing) = old else {
        if r.kind == ApiRequestKind::Http {
            new["request"] = out.original(r);
        }
        return Ok(create(
            arrange(new, &Map::new(), EXAMPLE_KEYS),
            Some(e.sort),
        ));
    };
    let map = content(existing.text)?;
    let file = stem(existing.path);
    let before = read::Reader::exact().example(&map, file);
    let old = Out::compare().example(&before, file);
    let order = sort_out(e.sort, &map);
    Ok(merge((existing.text, &map, old), new, order, EXAMPLE_KEYS))
}

/// An environment always has its name in the file.
pub fn write_environment(
    e: &ApiEnvironment,
    _path: &str,
    old: Option<Existing<'_>>,
) -> Result<String> {
    let mut out = Out::refer(&e.id, &e.name);
    let Some(existing) = old else {
        return Ok(create(out.environment(e, e.global), None));
    };
    let mut map = content(existing.text)?;
    drop_secret_values(&mut map, "values");
    let enabled = read::uses_enabled(&map) || e.global;
    let before = read::Reader::exact().environment(&map, stem(existing.path), e.global);
    let old = Out::compare().environment(&before, enabled);
    let new = out.environment(e, enabled);
    Ok(merge(
        (existing.text, &map, old),
        new,
        None,
        ENVIRONMENT_KEYS,
    ))
}
