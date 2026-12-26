//! Values of the parameters, written with the `style` and `explode` of the specification.
use super::schema::{Direction, Sampler};
use crate::assemble::{fields, is_json, list, row, scalar, text};
use portopus_core::api::ApiParam;
use serde_json::Value;

pub(super) struct Param<'a> {
    pub name: &'a str,
    pub location: &'a str,
    pub required: bool,
    pub style: &'a str,
    pub explode: bool,
    pub value: Value,
    pub description: String,
}

/// `None` for what is not a parameter.
pub(super) fn read<'a>(s: &Sampler<'a>, raw: &'a Value) -> Option<Param<'a>> {
    let p = s.refs.at(raw);
    let location = text(p, "in");
    // A whole query as one parameter may come without a name.
    let name = text(p, "name");
    if location.is_empty() || (name.is_empty() && location != "querystring") {
        return None;
    }
    let schema = p.get("schema").unwrap_or(&Value::Null);
    let written = example(s, p);
    let content = fields(p, "content").next();
    let value = match (written, content) {
        (Some(v), _) => v,
        (None, Some((media, c))) => {
            let v = media_value(s, c, Direction::Request).unwrap_or_default();
            if location == "querystring" || !is_json(media) {
                v
            } else {
                Value::String(v.to_string())
            }
        }
        (None, None) => s.sample(schema, Direction::Request).unwrap_or(Value::Null),
    };
    let style = match (text(p, "style"), location) {
        ("", "query" | "cookie") => "form",
        ("", _) => "simple",
        (style, _) => style,
    };
    let mut description = text(p, "description").trim().to_owned();
    if description.is_empty() {
        description = text(schema, "description").trim().to_owned();
    }
    let mut options: Vec<String> = Vec::new();
    let resolved = s.refs.at(schema);
    let inner = s.refs.at(resolved.get("items").unwrap_or(&Value::Null));
    for v in list(resolved, "enum")
        .iter()
        .chain(list(inner, "enum"))
        .take(30)
    {
        options.push(scalar(v));
    }
    if options.len() > 1 {
        if !description.is_empty() {
            description.push(' ');
        }
        description.push_str(&format!("({})", options.join(", ")));
    }
    if p.get("deprecated") == Some(&Value::Bool(true)) {
        description = format!("Deprecated. {description}").trim_end().to_owned();
    }
    Some(Param {
        name,
        location,
        required: p.get("required") == Some(&Value::Bool(true)),
        style,
        explode: p
            .get("explode")
            .and_then(Value::as_bool)
            .unwrap_or(matches!(style, "form" | "cookie")),
        value,
        description,
    })
}

/// `example`, or the first of `examples`, of a parameter, header or media type.
pub(super) fn example<'a>(s: &Sampler<'a>, holder: &'a Value) -> Option<Value> {
    if let Some(v) = holder.get("example") {
        return s.copy(v);
    }
    fields(holder, "examples").find_map(|(_, e)| example_value(s, s.refs.at(e)))
}

/// Value of an Example Object, in the forms of each version.
pub(super) fn example_value(s: &Sampler, example: &Value) -> Option<Value> {
    ["value", "dataValue", "serializedValue"]
        .iter()
        .find_map(|k| example.get(*k))
        .and_then(|v| s.copy(v))
}

pub(super) fn media_value<'a>(
    s: &Sampler<'a>,
    media: &'a Value,
    direction: Direction,
) -> Option<Value> {
    example(s, media).or_else(|| {
        // `itemSchema` describes each item of a stream.
        let schema = media.get("schema").or_else(|| media.get("itemSchema"))?;
        s.sample(schema, direction)
    })
}

fn separator(style: &str) -> &'static str {
    match style {
        "spaceDelimited" => " ",
        "pipeDelimited" => "|",
        "tabDelimited" => "\t",
        _ => ",",
    }
}

fn pairs(value: &Value, between: &str, separator: &str) -> String {
    let Value::Object(o) = value else {
        return scalar(value);
    };
    o.iter()
        .map(|(k, v)| format!("{k}{between}{}", scalar(v)))
        .collect::<Vec<_>>()
        .join(separator)
}
fn joined(items: &[Value], separator: &str) -> String {
    items.iter().map(scalar).collect::<Vec<_>>().join(separator)
}

/// In a path or a header, where a parameter is a single text.
pub(super) fn single(p: &Param) -> String {
    let n = p.name;
    match (&p.value, p.style, p.explode) {
        (Value::Array(a), "label", true) => format!(".{}", joined(a, ".")),
        (Value::Array(a), "label", false) => format!(".{}", joined(a, ",")),
        (Value::Array(a), "matrix", true) => {
            a.iter().map(|v| format!(";{n}={}", scalar(v))).collect()
        }
        (Value::Array(a), "matrix", false) => format!(";{n}={}", joined(a, ",")),
        (Value::Array(a), style, _) => joined(a, separator(style)),
        // Without a type, there is nothing to show.
        (Value::Object(o), _, _) if o.is_empty() => String::new(),
        (v @ Value::Object(_), "label", true) => format!(".{}", pairs(v, "=", ".")),
        (v @ Value::Object(_), "label", false) => format!(".{}", pairs(v, ",", ",")),
        (v @ Value::Object(_), "matrix", true) => format!(";{}", pairs(v, "=", ";")),
        (v @ Value::Object(_), "matrix", false) => format!(";{n}={}", pairs(v, ",", ",")),
        (v @ Value::Object(_), _, true) => pairs(v, "=", ","),
        (v @ Value::Object(_), _, false) => pairs(v, ",", ","),
        (v, "label", _) => format!(".{}", scalar(v)),
        (v, "matrix", _) => format!(";{n}={}", scalar(v)),
        (v, _, _) => scalar(v),
    }
}

/// In a query or a form, where a list or an object may take several rows.
pub(super) fn rows(p: &Param) -> Vec<ApiParam> {
    let mut out = match &p.value {
        Value::Array(a) if p.explode && p.style != "deepObject" => {
            a.iter().map(|v| (p.name.to_owned(), scalar(v))).collect()
        }
        Value::Array(a) => vec![(p.name.to_owned(), joined(a, separator(p.style)))],
        Value::Object(o) if o.is_empty() => Vec::new(),
        Value::Object(_) if p.style == "deepObject" => {
            let mut out = Vec::new();
            deep(p.name, &p.value, 0, &mut out);
            out
        }
        Value::Object(o) if p.explode => o.iter().map(|(k, v)| (k.clone(), scalar(v))).collect(),
        v @ Value::Object(_) => {
            let s = separator(p.style);
            vec![(p.name.to_owned(), pairs(v, s, s))]
        }
        v => vec![(p.name.to_owned(), scalar(v))],
    };
    if out.is_empty() {
        out.push((p.name.to_owned(), String::new()));
    }
    out.into_iter()
        .map(|(k, v)| ApiParam {
            description: p.description.clone(),
            ..row(k, v, p.required)
        })
        .collect()
}

fn deep(name: &str, value: &Value, depth: usize, out: &mut Vec<(String, String)>) {
    match value {
        Value::Object(o) if depth < 8 => {
            for (k, v) in o {
                deep(&format!("{name}[{k}]"), v, depth + 1, out);
            }
        }
        Value::Array(a) if depth < 8 => {
            for (i, v) in a.iter().enumerate() {
                deep(&format!("{name}[{i}]"), v, depth + 1, out);
            }
        }
        v => out.push((name.to_owned(), scalar(v))),
    }
}
