//! From the content of each file to our records.
use super::*;
use crate::postman::shared::*;
use portopus_core::api::ApiParam;

pub(super) struct Reader {
    pub notes: Notes,
    budget: Budget,
    /// Import: paths of local files are not trusted and `extra` is filled.
    import: bool,
    /// Our references to secrets come empty.
    hide: bool,
}

/// Fields of the file that have their own command or place.
pub(super) fn without(map: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    let mut out = map.clone();
    for key in keys {
        out.shift_remove(*key);
    }
    out
}

impl Reader {
    pub fn import() -> Self {
        Self {
            notes: Notes::default(),
            budget: Budget::default(),
            import: true,
            hide: true,
        }
    }

    pub fn linked() -> Self {
        Self {
            import: false,
            ..Self::import()
        }
    }

    /// With the references, to write the file again.
    pub fn exact() -> Self {
        Self {
            hide: false,
            ..Self::linked()
        }
    }

    /// `name` is that of the folder, used when the file does not have one.
    pub fn collection(&mut self, map: &Map<String, Value>, name: &str) -> ApiCollection {
        let mut c = ApiCollection {
            name: name_or(map, name),
            description: str_field(map, "description").into(),
            variables: self.variables(map.get("variables")),
            auth: self.auth(map.get("auth")),
            scripts: self.scripts(map.get("scripts")),
            ..ApiCollection::default()
        };
        if self.import {
            let ours = write::Out::compare().collection(&c, name, None);
            let theirs = without(map, &["items", "order"]);
            c.extra = residue(&mut self.notes, None, &ours, &theirs.into());
        }
        c
    }

    pub fn folder(&mut self, map: &Map<String, Value>, name: &str) -> ApiFolder {
        let mut f = ApiFolder {
            name: name_or(map, name),
            description: str_field(map, "description").into(),
            variables: self.variables(map.get("variables")),
            auth: self.auth(map.get("auth")),
            scripts: self.scripts(map.get("scripts")),
            ..ApiFolder::default()
        };
        if self.import {
            let ours = write::Out::compare().folder(&f, name, None);
            let theirs = without(map, &["items", "order"]);
            f.extra = residue(&mut self.notes, None, &ours, &theirs.into());
        }
        f
    }

    /// `Err` has the kind that is not supported.
    pub fn request(
        &mut self,
        map: &Map<String, Value>,
        name: &str,
    ) -> std::result::Result<ApiRequest, String> {
        let kind = str_field(map, "$kind");
        let kind = Kind::named(kind).ok_or_else(|| shorten(kind, 40))?;
        let (url, query) = split_url(str_field(map, "url"));
        let mut r = ApiRequest {
            name: name_or(map, name),
            description: str_field(map, "description").into(),
            method: str_field(map, "method").into(),
            url: url.into(),
            query: query_in(query, map.get("queryParams")),
            path_vars: pairs(map.get("pathVariables")),
            headers: pairs(map.get("headers")),
            auth: self.auth(map.get("auth")),
            scripts: self.scripts(map.get("scripts")),
            settings: settings_in(map.get("settings"), &mut self.notes),
            ..ApiRequest::default()
        };
        match kind {
            Kind::Http => {
                r.body = self.body(map.get("body"));
                if r.method.is_empty() {
                    r.method = "GET".into();
                }
            }
            Kind::Graphql => {
                r.method = "POST".into();
                r.body = ApiBody {
                    mode: ApiBodyMode::Graphql,
                    graphql_query: str_field(map, "query").into(),
                    graphql_variables: str_field(map, "variables").into(),
                    graphql_operation: str_field(map, "operationName").into(),
                    ..ApiBody::default()
                };
            }
            Kind::WebSocket => r.kind = ApiRequestKind::WebSocket,
            Kind::Grpc => {
                r.kind = ApiRequestKind::Grpc;
                r.headers = pairs(map.get("metadata"));
                r.grpc = grpc(map);
                if self.import && !r.grpc.proto_paths.is_empty() {
                    r.grpc.proto_paths.clear();
                    self.notes.info(ApiNoteCode::LocalFile, "proto");
                }
            }
        }
        self.notes.plain_secrets(&r.headers);
        self.notes.plain_secrets(&r.query);
        self.notes.plain_secrets(&r.body.url_encoded);
        if self.import {
            let ours = write::Out::compare().request(&r, kind, name, None);
            // Each example is a file, and its path follows that of the request.
            let theirs = without(map, &["order", "examples"]);
            r.extra = residue(&mut self.notes, Some(kind), &ours, &theirs.into());
        }
        Ok(r)
    }

    pub fn example(&mut self, map: &Map<String, Value>, name: &str) -> ApiExample {
        let empty = Map::new();
        let response = map.get("response").and_then(Value::as_object);
        let response = response.unwrap_or(&empty);
        let body = response.get("body");
        let kind = body
            .and_then(|b| b.get("type")?.as_str())
            .unwrap_or_default();
        let text = body.and_then(|b| b.get("content")).and_then(content_text);
        let headers = pairs(response.get("headers"));
        let mut e = ApiExample {
            name: name_or(map, name),
            status: response
                .get("statusCode")
                .and_then(Value::as_u64)
                .and_then(|c| u16::try_from(c).ok())
                .unwrap_or_default(),
            status_text: response
                .get("statusText")
                .and_then(text_of)
                .unwrap_or_default(),
            language: language_named(kind).unwrap_or_default(),
            headers,
            body: text.unwrap_or_default(),
            ..ApiExample::default()
        };
        if self.import {
            let ours = write::Out::compare().example(&e, name);
            let theirs = without(map, &["order"]);
            let mut size = Notes::default();
            let body = cut_example(std::mem::take(&mut e.body), &mut size);
            if size.into_list().is_empty() {
                e.extra = residue(&mut self.notes, None, &ours, &theirs.into());
            } else {
                self.notes.lossy(ApiNoteCode::BodyTooLarge, "example");
            }
            e.body = body;
        }
        e
    }

    pub fn environment(
        &mut self,
        map: &Map<String, Value>,
        name: &str,
        global: bool,
    ) -> ApiEnvironment {
        let mut env = ApiEnvironment {
            name: name_or(map, name),
            global,
            variables: self.variables(map.get("values")),
            ..ApiEnvironment::default()
        };
        if self.import {
            let ours = write::Out::compare().environment(&env, uses_enabled(map) || global);
            env.extra = residue(&mut self.notes, None, &ours, &Value::Object(map.clone()));
        }
        env
    }

    /// Items inside the collection, in a single file.
    pub fn items(
        &mut self,
        items: Option<&Value>,
        collection: &str,
        parent: Option<&str>,
        depth: usize,
        doc: &mut Document,
    ) -> Result<()> {
        if depth > MAX_FOLDER_DEPTH {
            return Err(Error::invalid("the folders are nested too deeply"));
        }
        for (i, item) in list(items).enumerate() {
            let Some(map) = item.as_object() else {
                self.notes.skipped(ApiNoteCode::InvalidPart, "item");
                continue;
            };
            self.budget.take()?;
            let name = str_field(map, "name");
            self.notes.enter(name);
            if str_field(map, "$kind") == "collection" {
                let mut folder = self.folder(map, name);
                folder.id = new_id();
                folder.collection_id = collection.into();
                folder.parent_id = parent.map(str::to_owned);
                folder.sort = sort_at(i);
                let id = folder.id.clone();
                doc.folders.push(folder);
                self.items(map.get("items"), collection, Some(&id), depth + 1, doc)?;
            } else {
                match self.request(map, name) {
                    Ok(mut request) => {
                        request.id = new_id();
                        request.collection_id = collection.into();
                        request.folder_id = parent.map(str::to_owned);
                        request.sort = sort_at(i);
                        let examples = list(map.get("examples")).filter_map(Value::as_object);
                        for (n, map) in examples.enumerate() {
                            self.budget.take()?;
                            let mut example = self.example(map, str_field(map, "name"));
                            example.id = new_id();
                            example.collection_id = collection.into();
                            example.request_id = request.id.clone();
                            example.sort = sort_at(n);
                            doc.examples.push(example);
                        }
                        doc.requests.push(request);
                    }
                    Err(kind) => self.notes.skipped(ApiNoteCode::UnsupportedRequest, kind),
                }
            }
            self.notes.leave();
        }
        Ok(())
    }

    /// A list, or an object of names and values.
    fn variables(&mut self, value: Option<&Value>) -> Vec<ApiVariable> {
        let out: Vec<ApiVariable> = match value {
            Some(Value::Object(map)) => map
                .iter()
                .map(|(key, value)| ApiVariable {
                    key: key.clone(),
                    value: ApiValue::plain(text_of(value).unwrap_or_default()),
                    enabled: true,
                    ..ApiVariable::default()
                })
                .collect(),
            other => list(other)
                .filter_map(Value::as_object)
                .map(|v| ApiVariable {
                    key: v.get("key").and_then(text_of).unwrap_or_default(),
                    value: ApiValue::plain(v.get("value").and_then(text_of).unwrap_or_default()),
                    // Postman ignores `type`, but whoever wrote it meant it.
                    secret: v.get("secret") == Some(&true.into())
                        || str_field(v, "type") == "secret",
                    enabled: v.get("disabled") != Some(&true.into())
                        && v.get("enabled") != Some(&false.into()),
                    description: str_field(v, "description").into(),
                })
                .collect(),
        };
        plain_variable_secrets(&out, &mut self.notes);
        out
    }

    /// One credential set or, in collections and folders, a list where the first is the default.
    fn auth(&mut self, value: Option<&Value>) -> ApiAuth {
        let value = match value {
            Some(Value::Array(sets)) => {
                if sets.len() > 1 {
                    self.notes.lossy(ApiNoteCode::UnsupportedAuth, "rules");
                }
                sets.first()
            }
            other => other,
        };
        let Some(map) = value.and_then(Value::as_object) else {
            return ApiAuth::default();
        };
        let mut auth = auth_named(str_field(map, "type"), &mut self.notes);
        if auth.kind != ApiAuthKind::Inherit {
            for p in pairs(map.get("credentials")) {
                let hidden = self.hide && referenced_secret(&p.value).is_some();
                let value = if hidden { String::new() } else { p.value };
                auth.params.insert(p.key, ApiValue::plain(value));
            }
        }
        auth
    }

    fn scripts(&mut self, value: Option<&Value>) -> ApiScripts {
        let mut out = ApiScripts::default();
        for script in list(value).filter_map(Value::as_object) {
            let kind = str_field(script, "type");
            let target = match kind.strip_prefix("http:").unwrap_or(kind) {
                "beforeRequest" | "beforeQuery" | "beforeInvoke" => &mut out.pre_request,
                "afterResponse" => &mut out.test,
                other => {
                    self.notes.skipped(ApiNoteCode::UnsupportedField, other);
                    continue;
                }
            };
            let code = str_field(script, "code");
            if !target.is_empty() && !code.is_empty() {
                target.push('\n');
            }
            target.push_str(code);
        }
        out
    }

    fn body(&mut self, value: Option<&Value>) -> ApiBody {
        let mut out = ApiBody::default();
        let Some(map) = value.and_then(Value::as_object) else {
            return out;
        };
        let content = map.get("content");
        match str_field(map, "type") {
            "none" | "" => {}
            "urlencoded" => {
                out.mode = ApiBodyMode::UrlEncoded;
                out.url_encoded = pairs(content);
            }
            "formdata" => {
                out.mode = ApiBodyMode::FormData;
                out.form = self.form(content);
            }
            "file" => {
                out.mode = ApiBodyMode::File;
                let src = match content {
                    Some(Value::String(path)) => path.as_str(),
                    other => other
                        .and_then(|c| c.get("src")?.as_str())
                        .unwrap_or_default(),
                };
                if !src.is_empty() {
                    if self.import {
                        self.notes.info(ApiNoteCode::LocalFile, "body");
                    } else {
                        out.file_path = Some(src.into());
                    }
                }
            }
            "graphql" => {
                out.mode = ApiBodyMode::Graphql;
                let text = |key: &str| {
                    content
                        .and_then(|c| c.get(key))
                        .and_then(content_text)
                        .unwrap_or_default()
                };
                out.graphql_query = text("query");
                out.graphql_variables = text("variables");
                out.graphql_operation = text("operationName");
            }
            // Some files have the media type here.
            other => {
                out.mode = ApiBodyMode::Raw;
                out.raw = content.and_then(content_text).unwrap_or_default();
                out.language = language_named(other).unwrap_or_else(|| language_of(other));
            }
        }
        out
    }

    fn form(&mut self, content: Option<&Value>) -> Vec<ApiFormField> {
        if content.is_some_and(Value::is_object) {
            return pairs(content)
                .into_iter()
                .map(|p| ApiFormField {
                    key: p.key,
                    value: p.value,
                    enabled: true,
                    ..ApiFormField::default()
                })
                .collect();
        }
        let mut out = Vec::new();
        for field in list(content).filter_map(Value::as_object) {
            let file = str_field(field, "type") == "file";
            let key = field.get("key").and_then(text_of).unwrap_or_default();
            let mut files: Vec<String> = match field.get("src") {
                Some(Value::String(path)) if !path.is_empty() => vec![path.clone()],
                Some(Value::Array(paths)) => paths
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                _ => Vec::new(),
            };
            if file && self.import && !files.is_empty() {
                files.clear();
                self.notes.info(ApiNoteCode::LocalFile, key.clone());
            }
            out.push(ApiFormField {
                key,
                value: match file {
                    true => String::new(),
                    false => field.get("value").and_then(text_of).unwrap_or_default(),
                },
                file,
                files: if file { files } else { Vec::new() },
                content_type: field
                    .get("contentType")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                enabled: field.get("disabled") != Some(&true.into()),
                description: str_field(field, "description").into(),
            });
        }
        out
    }
}

fn list(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value.and_then(Value::as_array).into_iter().flatten()
}

fn name_or(map: &Map<String, Value>, name: &str) -> String {
    map.get("name")
        .and_then(text_of)
        .unwrap_or_else(|| name.to_owned())
}

/// A text, or an object written by hand where a text was expected.
fn content_text(value: &Value) -> Option<String> {
    match value {
        Value::Object(_) | Value::Array(_) => serde_json::to_string_pretty(value).ok(),
        other => text_of(other),
    }
}

/// Globals, and environments of older versions, have `enabled` in place of `disabled`.
pub(super) fn uses_enabled(map: &Map<String, Value>) -> bool {
    list(map.get("values")).any(|v| v.get("enabled").is_some())
}

/// `[{key, value, disabled, description}]` or `{key: value}`.
fn pairs(value: Option<&Value>) -> Vec<ApiParam> {
    let param = |key: String, value: Option<&Value>| ApiParam {
        key,
        value: value.and_then(text_of).unwrap_or_default(),
        enabled: true,
        ..ApiParam::default()
    };
    match value {
        Some(Value::Object(map)) => map.iter().map(|(k, v)| param(k.clone(), Some(v))).collect(),
        other => list(other)
            .filter_map(Value::as_object)
            .map(|map| ApiParam {
                enabled: map.get("disabled") != Some(&true.into()),
                description: str_field(map, "description").into(),
                ..param(
                    map.get("key").and_then(text_of).unwrap_or_default(),
                    map.get("value"),
                )
            })
            .collect(),
    }
}

/// The address has the active parameters, and the list has them too, with those turned off. When
/// only the address has any, as in a file edited by hand, it counts.
fn query_in(url: Option<&str>, params: Option<&Value>) -> Vec<ApiParam> {
    let mut params = pairs(params);
    if let Some(query) = url
        && !params.iter().any(|p| p.enabled)
    {
        let mut out = parse_query(query);
        out.append(&mut params);
        return out;
    }
    params
}

fn grpc(map: &Map<String, Value>) -> ApiGrpc {
    let path = str_field(map, "methodPath").trim_start_matches('/');
    let (service, method) = path.rsplit_once('/').unwrap_or((path, ""));
    let schema = map.get("schema");
    let field = |key: &str| schema.and_then(|s| s.get(key)?.as_str());
    let file = field("location").filter(|_| field("source") == Some("file"));
    ApiGrpc {
        service: service.into(),
        method: method.into(),
        reflection: file.is_none(),
        proto_paths: file.map(str::to_owned).into_iter().collect(),
        include_paths: Vec::new(),
        message: map
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(content_text)
            .unwrap_or_default(),
        tls: map
            .get("settings")
            .and_then(|s| s.get("secureConnection"))
            .and_then(Value::as_bool)
            .unwrap_or_default(),
    }
}
