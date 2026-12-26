//! Request bodies.
use super::params::{self, Param};
use super::schema::{Direction, Sampler};
use super::xml;
use crate::assemble::{essence, fields, is_json, list, pretty, scalar, text};
use crate::common::{content_type_of, language_of};
use portopus_core::api::{ApiBody, ApiBodyMode, ApiFormField, ApiLanguage, ApiParam};
use serde_json::Value;

pub(super) struct Body {
    pub body: ApiBody,
    /// To put in a header, when the mode alone does not give it.
    pub content_type: Option<String>,
    /// The other media types of the operation, which do not fit.
    pub others: Vec<String>,
}

const FORM: &str = "application/x-www-form-urlencoded";

fn rank(media: &str) -> u8 {
    let m = essence(media);
    match m.as_str() {
        m if is_json(m) => 0,
        FORM => 1,
        m if m.starts_with("multipart/") => 2,
        "*/*" | "application/*" => 3,
        m if language_of(m) == ApiLanguage::Xml => 4,
        m if m.starts_with("text/") || is_lines(m) => 5,
        _ => 6,
    }
}

/// Several JSON values, one per line.
pub(super) fn is_lines(media: &str) -> bool {
    matches!(
        media,
        "application/jsonl" | "application/x-ndjson" | "application/x-jsonlines"
    )
}

/// The media type that is easiest to work with, then the first.
pub(super) fn preferred(holder: &Value) -> Option<(&String, &Value)> {
    fields(holder, "content").min_by_key(|(m, _)| rank(m))
}

/// Text of a value in a media type.
pub(super) fn written<'a>(
    s: &Sampler<'a>,
    media: &str,
    schema: &'a Value,
    value: &Value,
) -> String {
    let m = essence(media);
    if is_json(&m) || matches!(m.as_str(), "*/*" | "application/*") {
        // Many examples are JSON inside a text.
        if let Value::String(t) = value
            && super::schema::kind(s.refs.at(schema)) != Some("string")
            && t.trim_start().starts_with(['{', '['])
        {
            return t.clone();
        }
        return pretty(value);
    }
    if let Value::String(t) = value {
        return t.clone();
    }
    if language_of(&m) == ApiLanguage::Xml {
        return xml::write(s.refs, schema, value).unwrap_or_default();
    }
    if is_lines(&m) {
        let items = match value {
            Value::Array(a) => a.as_slice(),
            v => std::slice::from_ref(v),
        };
        let lines: Vec<String> = items.iter().map(Value::to_string).collect();
        return lines.join("\n");
    }
    match value {
        Value::Object(o) if o.is_empty() => String::new(),
        v @ (Value::Object(_) | Value::Array(_)) => pretty(v),
        v => scalar(v),
    }
}

pub(super) fn read<'a>(s: &Sampler<'a>, raw: &'a Value) -> Option<Body> {
    let holder = s.refs.at(raw);
    let (media, content) = preferred(holder)?;
    let others = fields(holder, "content")
        .map(|(m, _)| m.clone())
        .filter(|m| m != media)
        .collect();
    let schema = content
        .get("schema")
        .or_else(|| content.get("itemSchema"))
        .unwrap_or(&Value::Null);
    let m = essence(media);
    let mut body = ApiBody::default();
    let mut content_type = None;
    if m == FORM {
        body.mode = ApiBodyMode::UrlEncoded;
        body.url_encoded = form(s, content, schema);
    } else if m.starts_with("multipart/") {
        body.mode = ApiBodyMode::FormData;
        body.form = parts(s, content, schema);
        if m != "multipart/form-data" {
            content_type = Some(media.clone());
        }
    } else if rank(&m) == 6 && params::example(s, content).is_none_or(|v| !v.is_string()) {
        body.mode = ApiBodyMode::File;
        content_type = Some(media.clone());
    } else {
        body.mode = ApiBodyMode::Raw;
        body.language = match m.as_str() {
            "*/*" | "application/*" => ApiLanguage::Json,
            m => language_of(m),
        };
        let value = params::media_value(s, content, Direction::Request).unwrap_or_default();
        body.raw = written(s, media, schema, &value);
        if !m.contains('*') && content_type_of(body.language) != Some(media.as_str()) {
            content_type = Some(media.clone());
        }
    }
    Some(Body {
        body,
        content_type,
        others,
    })
}

fn required<'a>(s: &Sampler<'a>, schema: &'a Value, depth: usize, out: &mut Vec<&'a str>) {
    let schema = s.refs.at(schema);
    out.extend(list(schema, "required").iter().filter_map(Value::as_str));
    if depth < 8 {
        for part in list(schema, "allOf").iter().take(50) {
            required(s, part, depth + 1, out);
        }
    }
}

struct Field<'a> {
    name: String,
    schema: &'a Value,
    encoding: &'a Value,
    value: Value,
    enabled: bool,
}

/// Fields of a form, those the example leaves out included.
fn form_fields<'a>(s: &Sampler<'a>, content: &'a Value, schema: &'a Value) -> Vec<Field<'a>> {
    let written = params::example(s, content).or_else(|| s.written(s.refs.at(schema)));
    let sampled = s.sample(schema, Direction::Request);
    let mut needed = Vec::new();
    required(s, schema, 0, &mut needed);
    let mut out: Vec<Field> = Vec::new();
    for (from_example, value) in [(true, written), (false, sampled)] {
        let Some(Value::Object(o)) = value else {
            continue;
        };
        for (name, value) in o {
            if out.iter().any(|f| f.name == name) {
                continue;
            }
            out.push(Field {
                schema: xml::property(s.refs, schema, &name, 0).unwrap_or(&Value::Null),
                encoding: content
                    .get("encoding")
                    .and_then(|e| e.get(&name))
                    .unwrap_or(&Value::Null),
                enabled: from_example || needed.contains(&name.as_str()),
                name,
                value,
            });
        }
    }
    out
}

fn description(schema: &Value) -> String {
    text(schema, "description").trim().to_owned()
}

/// A field as text rows: a list repeats the name, and an object is JSON unless told otherwise.
fn field_rows(f: &Field, about: String) -> Vec<ApiParam> {
    let style = text(f.encoding, "style");
    if style.is_empty() && matches!(&f.value, Value::Object(o) if !o.is_empty()) {
        return vec![ApiParam {
            key: f.name.clone(),
            value: f.value.to_string(),
            enabled: f.enabled,
            description: about,
        }];
    }
    let style = if style.is_empty() { "form" } else { style };
    params::rows(&Param {
        name: &f.name,
        location: "query",
        required: f.enabled,
        style,
        explode: f
            .encoding
            .get("explode")
            .and_then(Value::as_bool)
            .unwrap_or(style == "form"),
        value: f.value.clone(),
        description: about,
    })
}

fn form<'a>(s: &Sampler<'a>, content: &'a Value, schema: &'a Value) -> Vec<ApiParam> {
    form_fields(s, content, schema)
        .iter()
        .flat_map(|f| field_rows(f, description(f.schema)))
        .collect()
}

fn is_file<'a>(s: &Sampler<'a>, f: &Field<'a>) -> bool {
    let binary = |schema: &Value| {
        let media = text(schema, "contentMediaType");
        text(schema, "format") == "binary"
            || (!media.is_empty()
                && schema.get("contentEncoding").is_none()
                && !media.starts_with("text/")
                && !is_json(media))
    };
    let own = s.refs.at(f.schema);
    let items = s.refs.at(own.get("items").unwrap_or(&Value::Null));
    if binary(own) || binary(items) {
        return true;
    }
    // In 3.1 a schema without a type, with a media type in `encoding`, is raw bytes.
    let media = text(f.encoding, "contentType");
    super::schema::kind(own).is_none()
        && (media.starts_with("image/") || media == "application/octet-stream")
}

fn parts<'a>(s: &Sampler<'a>, content: &'a Value, schema: &'a Value) -> Vec<ApiFormField> {
    let mut out = Vec::new();
    for f in form_fields(s, content, schema) {
        let about = description(f.schema);
        // A list of accepted types is not the type of this file.
        let media = Some(text(f.encoding, "contentType"))
            .filter(|m| !m.is_empty() && !m.contains([',', '*']))
            .map(str::to_owned);
        if is_file(s, &f) {
            out.push(ApiFormField {
                key: f.name,
                file: true,
                content_type: media,
                enabled: f.enabled,
                description: about,
                ..ApiFormField::default()
            });
            continue;
        }
        let object = matches!(&f.value, Value::Object(o) if !o.is_empty());
        let json = media.as_deref().is_some_and(is_json);
        if json && !f.value.is_string() {
            out.push(ApiFormField {
                key: f.name,
                value: f.value.to_string(),
                content_type: media,
                enabled: f.enabled,
                description: about,
                ..ApiFormField::default()
            });
            continue;
        }
        for r in field_rows(&f, about) {
            out.push(ApiFormField {
                key: r.key,
                value: r.value,
                content_type: media
                    .clone()
                    .or_else(|| object.then(|| "application/json".to_owned())),
                enabled: r.enabled,
                description: r.description,
                ..ApiFormField::default()
            });
        }
    }
    out
}
