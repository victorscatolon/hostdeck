//! Swagger 2.0 to the shape of OpenAPI 3.0, so that the rest only knows one.
use super::refs::{FILES, Resolver, reference};
use super::schema::size_of;
use crate::assemble::{fields, list, object, text};
use serde_json::{Map, Value, json};
use std::cell::Cell;

/// What shared parameters and responses may copy into the operations.
const MAX_COPIED: usize = 128 << 20;
/// What describes the value of a parameter, which 3.0 moved into `schema`.
const SCHEMA_KEYS: [&str; 18] = [
    "type",
    "format",
    "items",
    "default",
    "enum",
    "maximum",
    "exclusiveMaximum",
    "minimum",
    "exclusiveMinimum",
    "maxLength",
    "minLength",
    "pattern",
    "maxItems",
    "minItems",
    "uniqueItems",
    "multipleOf",
    "x-nullable",
    "allowEmptyValue",
];
const METHODS: [&str; 7] = ["get", "put", "post", "delete", "options", "head", "patch"];

struct Upgrade<'a> {
    refs: Resolver<'a>,
    copied: Cell<usize>,
}

pub(super) fn upgrade(root: &Value) -> Value {
    let u = Upgrade {
        refs: Resolver::new(root),
        copied: Cell::new(0),
    };
    let mut out = Map::new();
    out.insert("openapi".into(), "3.0.4".into());
    for key in ["info", "externalDocs", "tags", "security", FILES] {
        if let Some(v) = root.get(key) {
            out.insert(key.into(), v.clone());
        }
    }
    for (k, v) in root.as_object().into_iter().flatten() {
        if k.starts_with("x-") {
            out.insert(k.clone(), v.clone());
        }
    }
    if let Some(server) = server(root) {
        out.insert("servers".into(), json!([{"url": server}]));
    }
    let consumes = root.get("consumes");
    let produces = root.get("produces");
    let mut paths = Map::new();
    for (path, item) in fields(root, "paths") {
        let item = u.refs.at(item);
        let shared = list(item, "parameters");
        let mut new = Map::new();
        for (key, value) in item.as_object().into_iter().flatten() {
            if METHODS.contains(&key.as_str()) {
                new.insert(key.clone(), u.operation(value, shared, consumes, produces));
            } else if key.starts_with("x-") {
                new.insert(key.clone(), value.clone());
            }
        }
        paths.insert(path.clone(), Value::Object(new));
    }
    out.insert("paths".into(), Value::Object(paths));

    let mut components = Map::new();
    if let Some(d) = root.get("definitions") {
        components.insert("schemas".into(), d.clone());
    }
    let responses: Map<String, Value> = fields(root, "responses")
        .map(|(k, v)| (k.clone(), u.response(v, produces)))
        .collect();
    if !responses.is_empty() {
        components.insert("responses".into(), Value::Object(responses));
    }
    let schemes: Map<String, Value> = fields(root, "securityDefinitions")
        .map(|(k, v)| (k.clone(), scheme(v)))
        .collect();
    if !schemes.is_empty() {
        components.insert("securitySchemes".into(), Value::Object(schemes));
    }
    if !components.is_empty() {
        out.insert("components".into(), Value::Object(components));
    }
    let mut out = Value::Object(out);
    tidy(&mut out, 0);
    out
}

fn server(root: &Value) -> Option<String> {
    let host = text(root, "host");
    let base = text(root, "basePath").trim_end_matches('/');
    let base = match base {
        "" => String::new(),
        b if b.starts_with('/') => b.to_owned(),
        b => format!("/{b}"),
    };
    if host.is_empty() {
        return (!base.is_empty()).then_some(base);
    }
    let schemes: Vec<&str> = list(root, "schemes")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let scheme = ["https", "http"]
        .into_iter()
        .find(|s| schemes.contains(s))
        .or(schemes.first().copied())
        .unwrap_or("https");
    Some(format!("{scheme}://{host}{base}"))
}

fn scheme(raw: &Value) -> Value {
    let mut out = raw.as_object().cloned().unwrap_or_default();
    match text(raw, "type") {
        "basic" => {
            out.insert("type".into(), "http".into());
            out.insert("scheme".into(), "basic".into());
        }
        "oauth2" => {
            let name = match text(raw, "flow") {
                "accessCode" => "authorizationCode",
                "application" => "clientCredentials",
                "password" => "password",
                _ => "implicit",
            };
            let mut flow = Map::new();
            for k in ["authorizationUrl", "tokenUrl"] {
                if let Some(v) = out.shift_remove(k) {
                    flow.insert(k.into(), v);
                }
            }
            flow.insert(
                "scopes".into(),
                out.shift_remove("scopes").unwrap_or_else(|| json!({})),
            );
            out.shift_remove("flow");
            out.insert(
                "flows".into(),
                Value::Object(object([(name, Value::Object(flow))])),
            );
        }
        _ => {}
    }
    Value::Object(out)
}

fn media(own: Option<&Value>, shared: Option<&Value>) -> Vec<String> {
    let types: Vec<String> = own
        .or(shared)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(50)
        .map(str::to_owned)
        .collect();
    types
}

/// Splits a parameter or header into what stays and its schema.
fn split_schema(raw: &Value) -> (Map<String, Value>, Value) {
    let (mut rest, mut schema) = (Map::new(), Map::new());
    for (k, v) in raw.as_object().into_iter().flatten() {
        if SCHEMA_KEYS.contains(&k.as_str()) && k != "allowEmptyValue" {
            schema.insert(k.clone(), v.clone());
        } else {
            rest.insert(k.clone(), v.clone());
        }
    }
    (rest, Value::Object(schema))
}

impl Upgrade<'_> {
    /// False when the copies went over the limit.
    fn copies(&self, value: &Value) -> bool {
        let size = self.copied.get() + size_of(value, MAX_COPIED);
        self.copied.set(size);
        size < MAX_COPIED
    }

    fn operation(
        &self,
        raw: &Value,
        shared: &[Value],
        consumes: Option<&Value>,
        produces: Option<&Value>,
    ) -> Value {
        let mut out = Map::new();
        for (k, v) in raw.as_object().into_iter().flatten() {
            if !matches!(
                k.as_str(),
                "parameters" | "responses" | "consumes" | "produces" | "schemes"
            ) {
                out.insert(k.clone(), v.clone());
            }
        }
        // The ones of the operation replace the shared ones with the same name and place.
        let own: Vec<&Value> = list(raw, "parameters")
            .iter()
            .map(|p| self.refs.at(p))
            .collect();
        let id = |p: &Value| (text(p, "name").to_owned(), text(p, "in").to_owned());
        let taken: std::collections::HashSet<_> = own.iter().map(|p| id(p)).collect();
        let inherited = shared
            .iter()
            .map(|p| self.refs.at(p))
            .filter(|p| !taken.contains(&id(p)));
        let mut parameters = Vec::new();
        let mut form = Vec::new();
        for p in inherited.chain(own.iter().copied()) {
            if !self.copies(p) {
                break;
            }
            match text(p, "in") {
                "body" => {
                    let mut types = media(raw.get("consumes"), consumes);
                    if types.is_empty() {
                        types.push("application/json".into());
                    }
                    let schema = p.get("schema").cloned().unwrap_or_else(|| json!({}));
                    let mut body = content(&types, &schema, None);
                    for k in ["description", "required"] {
                        if let (Some(v), Some(b)) = (p.get(k), body.as_object_mut()) {
                            b.insert(k.into(), v.clone());
                        }
                    }
                    out.insert("requestBody".into(), body);
                }
                "formData" => form.push(p),
                "" => {}
                _ => parameters.push(parameter(p)),
            }
        }
        if !form.is_empty() {
            let types = media(raw.get("consumes"), consumes);
            out.insert("requestBody".into(), form_body(&form, &types));
        }
        if !parameters.is_empty() {
            out.insert("parameters".into(), Value::Array(parameters));
        }
        let produces = raw.get("produces").or(produces);
        let responses: Map<String, Value> = fields(raw, "responses")
            .map(|(k, v)| (k.clone(), self.response(v, produces)))
            .collect();
        out.insert("responses".into(), Value::Object(responses));
        Value::Object(out)
    }

    fn response(&self, raw: &Value, produces: Option<&Value>) -> Value {
        if reference(raw).is_some_and(|r| r.starts_with("#/responses/")) {
            return raw.clone();
        }
        let r = self.refs.at(raw);
        if !self.copies(r) {
            return json!({"description": ""});
        }
        let mut out = Map::new();
        out.insert("description".into(), text(r, "description").into());
        let headers: Map<String, Value> = fields(r, "headers")
            .map(|(k, v)| {
                let (mut rest, schema) = split_schema(v);
                collection_format(&mut rest);
                rest.insert("schema".into(), schema);
                (k.clone(), Value::Object(rest))
            })
            .collect();
        if !headers.is_empty() {
            out.insert("headers".into(), Value::Object(headers));
        }
        let examples = r.get("examples");
        if r.get("schema").is_some() || examples.is_some() {
            let mut types = media(None, produces);
            for (k, _) in fields(r, "examples") {
                if !types.contains(k) {
                    types.push(k.clone());
                }
            }
            if types.is_empty() {
                types.push("application/json".into());
            }
            let schema = r.get("schema").cloned().unwrap_or_else(|| json!({}));
            if let Value::Object(c) = content(&types, &schema, examples) {
                out.extend(c);
            }
        }
        for (k, v) in r.as_object().into_iter().flatten() {
            if k.starts_with("x-") {
                out.insert(k.clone(), v.clone());
            }
        }
        Value::Object(out)
    }
}

fn content(types: &[String], schema: &Value, examples: Option<&Value>) -> Value {
    let content: Map<String, Value> = types
        .iter()
        .map(|t| {
            let mut m = object([("schema", schema.clone())]);
            if let Some(e) = examples.and_then(|e| e.get(t)) {
                m.insert("example".into(), e.clone());
            }
            (t.clone(), Value::Object(m))
        })
        .collect();
    json!({"content": content})
}

fn collection_format(rest: &mut Map<String, Value>) {
    let place = rest.get("in").and_then(Value::as_str).unwrap_or_default();
    let form = matches!(place, "query" | "formData");
    let (style, explode) = match rest.get("collectionFormat").and_then(Value::as_str) {
        Some("multi") => ("form", true),
        Some("ssv") => ("spaceDelimited", false),
        Some("pipes") => ("pipeDelimited", false),
        Some("tsv") => ("tabDelimited", false),
        // The default of 2.0 is commas, unlike 3.0 in a query.
        _ if form => ("form", false),
        _ => ("simple", false),
    };
    rest.shift_remove("collectionFormat");
    if form {
        rest.insert("style".into(), style.into());
        rest.insert("explode".into(), explode.into());
    }
}

fn parameter(raw: &Value) -> Value {
    let (mut rest, schema) = split_schema(raw);
    if text(&schema, "type") == "array" {
        collection_format(&mut rest);
    } else {
        rest.shift_remove("collectionFormat");
    }
    rest.insert("schema".into(), schema);
    Value::Object(rest)
}

fn form_body(form: &[&Value], types: &[String]) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    let mut encoding = Map::new();
    let mut file = false;
    for p in form {
        let name = text(p, "name").to_owned();
        let (mut rest, mut schema) = split_schema(p);
        file |= text(&schema, "type") == "file";
        if let (Some(d), Value::Object(s)) = (rest.get("description"), &mut schema) {
            s.insert("description".into(), d.clone());
        }
        if text(&schema, "type") == "array" {
            collection_format(&mut rest);
            encoding.insert(
                name.clone(),
                json!({"style": rest.get("style"), "explode": rest.get("explode")}),
            );
        }
        if p.get("required") == Some(&Value::Bool(true)) {
            required.push(Value::String(name.clone()));
        }
        properties.insert(name, schema);
    }
    let mut schema = object([
        ("type", "object".into()),
        ("properties", Value::Object(properties)),
    ]);
    if !required.is_empty() {
        schema.insert("required".into(), Value::Array(required));
    }
    let mut types: Vec<&str> = types
        .iter()
        .map(String::as_str)
        .filter(|t| t.starts_with("multipart/") || *t == "application/x-www-form-urlencoded")
        .collect();
    if file {
        types.retain(|t| t.starts_with("multipart/"));
    }
    if types.is_empty() {
        types.push(match file {
            true => "multipart/form-data",
            false => "application/x-www-form-urlencoded",
        });
    }
    let content: Map<String, Value> = types
        .into_iter()
        .map(|t| {
            let mut m = object([("schema", Value::Object(schema.clone()))]);
            if !encoding.is_empty() {
                m.insert("encoding".into(), Value::Object(encoding.clone()));
            }
            (t.to_owned(), Value::Object(m))
        })
        .collect();
    json!({"content": content})
}

/// What changed inside the schemas, and where the shared parts went.
fn tidy(value: &mut Value, depth: usize) {
    if depth > 512 {
        return;
    }
    match value {
        Value::Object(o) => {
            if let Some(Value::String(r)) = o.get_mut("$ref") {
                for (old, new) in [
                    ("#/definitions/", "#/components/schemas/"),
                    ("#/responses/", "#/components/responses/"),
                ] {
                    if let Some(name) = r.strip_prefix(old) {
                        *r = format!("{new}{name}");
                    }
                }
            }
            if let Some(d) = o.get_mut("discriminator")
                && d.is_string()
            {
                *d = json!({"propertyName": d.clone()});
            }
            if o.get("type").and_then(Value::as_str) == Some("file") {
                o.insert("type".into(), "string".into());
                o.insert("format".into(), "binary".into());
            }
            if let Some(n @ Value::Bool(_)) = o.shift_remove("x-nullable") {
                o.insert("nullable".into(), n);
            }
            o.values_mut().for_each(|v| tidy(v, depth + 1));
        }
        Value::Array(a) => a.iter_mut().for_each(|v| tidy(v, depth + 1)),
        _ => {}
    }
}
