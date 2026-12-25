//! Checks a response against the schema its specification gives.
use crate::assemble::{essence, is_json};
use crate::common::shorten;
use crate::openapi::{Resolver, load, modernise, reference};
use hostdeck_core::api::ApiFormat;
use hostdeck_core::{Error, Result};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// Difference between a response and its schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Place in the body: "/items/0/id". Empty is the whole body.
    pub pointer: String,
    pub message: String,
}

const MAX_PROBLEMS: usize = 100;
/// Schemas reached from the one of the response.
const MAX_SCHEMAS: usize = 5_000;
const MAX_DEPTH: usize = 512;

/// A specification already read, to check several responses.
pub struct Checker {
    root: Value,
    old: bool,
}

impl Checker {
    pub fn new(spec_text: &str) -> Result<Self> {
        let (format, root) = load(spec_text)?;
        Ok(Self {
            root,
            old: matches!(format, ApiFormat::Openapi30 | ApiFormat::Swagger20),
        })
    }

    /// `operation` is its key: "GET /pets".
    pub fn check(
        &self,
        operation: &str,
        status: u16,
        content_type: &str,
        body: &str,
    ) -> Result<Vec<Problem>> {
        let refs = Resolver::new(&self.root);
        let op = self
            .operation(&refs, operation)
            .ok_or_else(|| Error::not_found(format!("operation {operation}")))?;
        let whole = |message: String| {
            Ok(vec![Problem {
                pointer: String::new(),
                message,
            }])
        };
        let Some(responses) = op.get("responses").and_then(Value::as_object) else {
            return Ok(Vec::new());
        };
        let code = status.to_string();
        let range = format!("{}XX", status / 100);
        let found = responses
            .get(&code)
            .or_else(|| {
                responses
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&range))
                    .map(|(_, v)| v)
            })
            .or_else(|| responses.get("default"));
        let Some(response) = found.map(|r| refs.at(r)) else {
            return whole(format!(
                "the specification does not have the status {status}"
            ));
        };
        let Some(content) = response.get("content").and_then(Value::as_object) else {
            return Ok(Vec::new());
        };
        if content.is_empty() {
            return Ok(Vec::new());
        }
        let media = essence(content_type);
        let Some(found) = media_of(content, &media) else {
            let shown = if media.is_empty() { "none" } else { &media };
            return whole(format!(
                "the specification does not have the content type {shown}"
            ));
        };
        let Some(schema) = found.get("schema") else {
            return Ok(Vec::new());
        };
        // Other types have no parser that gives the value a schema describes.
        if !is_json(&media) {
            return Ok(Vec::new());
        }
        let value: Value = match serde_json::from_str(body) {
            Ok(v) => v,
            Err(e) => {
                return whole(format!("invalid JSON at {}:{}", e.line(), e.column()));
            }
        };
        self.validate(&refs, schema, &value)
    }

    fn operation<'a>(&'a self, refs: &Resolver<'a>, key: &str) -> Option<&'a Value> {
        let (method, path) = key.split_once(' ')?;
        let raw = self.root.get("paths")?.get(path)?;
        let item = refs.at(raw);
        let name = method.to_ascii_lowercase();
        item.get(&name)
            .or_else(|| raw.get(&name))
            .or_else(|| item.get("additionalOperations")?.get(method))
    }

    fn validate(&self, refs: &Resolver, schema: &Value, value: &Value) -> Result<Vec<Problem>> {
        let mut closure = Closure {
            refs,
            names: HashMap::new(),
            pending: Vec::new(),
            old: self.old,
        };
        let mut main = schema.clone();
        closure.prepare(&mut main, 0)?;
        let mut defs = Map::new();
        while let Some((name, target)) = closure.pending.pop() {
            let mut own = target.clone();
            closure.prepare(&mut own, 0)?;
            defs.insert(name, own);
        }
        // `allOf` keeps the keywords of the schema apart from `$defs`.
        let document = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "allOf": [main],
            "$defs": defs,
        });
        let validator = jsonschema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .should_validate_formats(true)
            .build(&document)
            .map_err(|_| Error::invalid("the schema of the response is not valid"))?;
        Ok(validator
            .iter_errors(value)
            .take(MAX_PROBLEMS)
            .map(|e| Problem {
                pointer: e.instance_path().to_string(),
                message: shorten(&e.to_string(), 300),
            })
            .collect())
    }
}

/// One response. [`Checker`] reads the specification only once.
pub fn check(
    spec_text: &str,
    operation: &str,
    status: u16,
    content_type: &str,
    body: &str,
) -> Result<Vec<Problem>> {
    Checker::new(spec_text)?.check(operation, status, content_type, body)
}

/// The most specific entry: the type itself, `application/*`, `*/*`.
fn media_of<'a>(content: &'a Map<String, Value>, media: &str) -> Option<&'a Value> {
    let kind = media.split('/').next().unwrap_or_default();
    let ranges = [media.to_owned(), format!("{kind}/*"), "*/*".to_owned()];
    ranges
        .iter()
        .find_map(|r| content.iter().find(|(k, _)| essence(k) == *r))
        // `application/problem+json` answered where only `application/json` is described.
        .or_else(|| {
            content
                .iter()
                .find(|(k, _)| is_json(media) && essence(k) == "application/json")
        })
        .map(|(_, v)| v)
}

/// Collects the schemas reached by `$ref`, so that a large document is not compiled whole.
struct Closure<'r, 'a> {
    refs: &'r Resolver<'a>,
    names: HashMap<String, String>,
    pending: Vec<(String, &'a Value)>,
    old: bool,
}

impl Closure<'_, '_> {
    fn prepare(&mut self, schema: &mut Value, depth: usize) -> Result<()> {
        if self.old && depth == 0 {
            // In 3.0 what is next to a `$ref` does not count.
            only_refs(schema, 0);
            modernise(schema);
        }
        self.walk(schema, false, depth)
    }

    fn walk(&mut self, value: &mut Value, names: bool, depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::invalid("the schema is too deep"));
        }
        let o = match value {
            Value::Object(o) => o,
            Value::Array(a) => {
                for v in a {
                    self.walk(v, false, depth + 1)?;
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        if names {
            for v in o.values_mut() {
                self.walk(v, false, depth + 1)?;
            }
            return Ok(());
        }
        // The names are of the whole document, and here each schema stands alone.
        for k in [
            "$id",
            "$anchor",
            "$dynamicAnchor",
            "$schema",
            "discriminator",
        ] {
            o.shift_remove(k);
        }
        for k in ["$ref", "$dynamicRef"] {
            if let Some(Value::String(r)) = o.shift_remove(k)
                && let Some(name) = self.name(&r)?
            {
                o.insert("$ref".into(), format!("#/$defs/{name}").into());
            }
        }
        // A response does not have what can only be written.
        let hidden: Vec<String> = o
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(_, p)| {
                let flag = |v: &Value| v.get("writeOnly") == Some(&Value::Bool(true));
                flag(p) || flag(self.refs.at_loose(p))
            })
            .map(|(k, _)| k.clone())
            .collect();
        if !hidden.is_empty()
            && let Some(Value::Array(required)) = o.get_mut("required")
        {
            required.retain(|r| !r.as_str().is_some_and(|r| hidden.iter().any(|h| h == r)));
        }
        for (k, v) in o.iter_mut() {
            match k.as_str() {
                "enum" | "const" | "default" | "example" | "examples" | "required" => {}
                "properties" | "patternProperties" | "$defs" | "definitions"
                | "dependentSchemas" => self.walk(v, true, depth + 1)?,
                _ => self.walk(v, false, depth + 1)?,
            }
        }
        Ok(())
    }

    /// Name in `$defs` of the target. `None` when it does not exist: then anything is accepted.
    fn name(&mut self, reference: &str) -> Result<Option<String>> {
        if let Some(n) = self.names.get(reference) {
            return Ok(Some(n.clone()));
        }
        let Some(target) = self.refs.find(reference) else {
            return Ok(None);
        };
        if self.names.len() >= MAX_SCHEMAS {
            return Err(Error::invalid("the schema has too many references"));
        }
        let name = format!("s{}", self.names.len());
        self.names.insert(reference.to_owned(), name.clone());
        self.pending.push((name.clone(), target));
        Ok(Some(name))
    }
}

fn only_refs(value: &mut Value, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    if reference(value).is_some_and(|r| r.starts_with('#'))
        && !value.get("nullable").is_some_and(Value::is_boolean)
        && let Value::Object(o) = value
    {
        o.retain(|k, _| k == "$ref");
        return;
    }
    match value {
        Value::Object(o) => o.values_mut().for_each(|v| only_refs(v, depth + 1)),
        Value::Array(a) => a.iter_mut().for_each(|v| only_refs(v, depth + 1)),
        _ => {}
    }
}
