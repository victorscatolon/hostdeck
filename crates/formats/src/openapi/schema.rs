//! Example values made from a schema, with limits: a few lines of `$ref` can describe a value that
//! does not fit in memory.
use super::refs::{Resolver, reference};
use crate::assemble::{fields, flag, list, text};
use serde_json::{Map, Number, Value, json};
use std::cell::Cell;

/// Values in one example.
const MAX_VALUES: usize = 3_000;
/// Values visited for the whole document.
const MAX_TOTAL: usize = 5_000_000;
/// Size of the explicit examples copied for the whole document.
const MAX_COPIED: usize = 128 << 20;
const MAX_DEPTH: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Request,
    Response,
}

/// What a schema says about its value.
enum Got {
    /// Recursive, over the limit or `false`.
    Nothing,
    /// Any value is accepted.
    Any,
    Value(Value),
}

pub(crate) struct Sampler<'a> {
    pub refs: &'a Resolver<'a>,
    total: Cell<usize>,
    copied: Cell<usize>,
}

struct Walk<'s, 'a> {
    all: &'s Sampler<'a>,
    left: usize,
    direction: Direction,
    /// Targets of the `$ref`s being followed.
    stack: Vec<&'a Value>,
}

impl<'a> Sampler<'a> {
    pub fn new(refs: &'a Resolver<'a>) -> Self {
        Self {
            refs,
            total: Cell::new(MAX_TOTAL),
            copied: Cell::new(MAX_COPIED),
        }
    }

    /// The limits of the document ran out, and the rest was left empty.
    pub fn exhausted(&self) -> bool {
        self.total.get() == 0 || self.copied.get() == 0
    }

    /// `None` when the schema is recursive with no way out, or over the limits.
    pub fn sample(&self, schema: &'a Value, direction: Direction) -> Option<Value> {
        let mut walk = Walk {
            all: self,
            left: MAX_VALUES,
            direction,
            stack: Vec::new(),
        };
        match walk.visit(schema, 0) {
            Got::Nothing => None,
            Got::Any => Some(json!({})),
            Got::Value(v) => Some(v),
        }
    }

    /// Copies an example written in the document.
    pub fn copy(&self, value: &Value) -> Option<Value> {
        let left = self.copied.get();
        let size = size_of(value, left);
        self.copied.set(left - size);
        (size < left).then(|| value.clone())
    }

    /// The example, default, constant or first option written in the schema itself.
    pub fn written(&self, schema: &'a Value) -> Option<Value> {
        let o = schema.as_object()?;
        let found = o
            .get("example")
            .or_else(|| o.get("examples").and_then(|e| e.as_array()?.first()))
            .or_else(|| o.get("const"))
            .or_else(|| o.get("default"))
            .or_else(|| {
                let options = o.get("enum")?.as_array()?;
                options.iter().find(|v| !v.is_null()).or(options.first())
            })?;
        self.copy(found)
    }
}

/// Approximate size in memory, up to `max`.
pub(super) fn size_of(value: &Value, max: usize) -> usize {
    let own = 32;
    let size = match value {
        Value::String(s) => own + s.len(),
        Value::Array(a) => {
            let mut sum = own;
            for v in a {
                if sum >= max {
                    break;
                }
                sum += size_of(v, max - sum);
            }
            sum
        }
        Value::Object(o) => {
            let mut sum = own;
            for (k, v) in o {
                if sum >= max {
                    break;
                }
                sum += k.len() + size_of(v, max - sum);
            }
            sum
        }
        _ => own,
    };
    size.min(max)
}

/// `type` in either form, without "null".
pub(crate) fn types(schema: &Value) -> Vec<&str> {
    match schema.get("type") {
        Some(Value::String(s)) => vec![s.as_str()],
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .filter(|t| *t != "null")
            .collect(),
        _ => Vec::new(),
    }
}

/// Type of the value, also when only the other keywords show it.
pub(crate) fn kind(schema: &Value) -> Option<&str> {
    if let Some(t) = types(schema).first() {
        return Some(t);
    }
    let has = |names: &[&str]| names.iter().any(|n| schema.get(*n).is_some());
    if has(&["properties", "additionalProperties", "patternProperties"]) {
        Some("object")
    } else if has(&["items", "prefixItems"]) {
        Some("array")
    } else if has(&["pattern", "minLength", "maxLength", "format"]) {
        Some("string")
    } else if has(&["minimum", "maximum", "multipleOf"]) {
        Some("number")
    } else {
        None
    }
}

impl<'a> Walk<'_, 'a> {
    fn charge(&mut self) -> bool {
        let total = self.all.total.get();
        if self.left == 0 || total == 0 {
            return false;
        }
        self.left -= 1;
        self.all.total.set(total - 1);
        true
    }

    fn visit(&mut self, schema: &'a Value, depth: usize) -> Got {
        if depth > MAX_DEPTH || !self.charge() {
            return Got::Nothing;
        }
        match schema {
            Value::Bool(true) => return Got::Any,
            Value::Object(_) => {}
            _ => return Got::Nothing,
        }
        // Next to a `$ref` as well: it says more than the target.
        if let Some(v) = self.all.written(schema) {
            return Got::Value(v);
        }
        let Some(r) = reference(schema) else {
            return self.inline(schema, depth);
        };
        let Some(target) = self.all.refs.find(r) else {
            return Got::Any;
        };
        if self.stack.iter().any(|s| std::ptr::eq(*s, target)) {
            return Got::Nothing;
        }
        self.stack.push(target);
        let got = self.visit(target, depth + 1);
        self.stack.pop();
        // `Cat` with `allOf: [Pet]`, where `Pet` has the discriminator.
        match got {
            Got::Value(mut v) => {
                for base in list(target, "allOf") {
                    if let Some(d) = self.all.refs.at(base).get("discriminator") {
                        discriminate(&mut v, d, r);
                    }
                }
                Got::Value(v)
            }
            other => other,
        }
    }

    fn inline(&mut self, schema: &'a Value, depth: usize) -> Got {
        let mut out = match kind(schema) {
            Some("object") => self.object(schema, depth),
            Some("array") => self.array(schema, depth),
            Some("integer") => Got::Value(number(schema, true)),
            Some("number") => Got::Value(number(schema, false)),
            Some("boolean") => Got::Value(Value::Bool(true)),
            Some("null") => Got::Value(Value::Null),
            Some("string") => Got::Value(Value::String(string(schema))),
            Some(_) => Got::Any,
            None if types_only_null(schema) => Got::Value(Value::Null),
            None => Got::Any,
        };
        for part in list(schema, "allOf") {
            let got = match self.visit(part, depth + 1) {
                // `Pet` offers `Cat`, which is a `Pet`: its own fields still count.
                Got::Nothing => continue,
                got => got,
            };
            out = merge(out, got);
        }
        for key in ["oneOf", "anyOf"] {
            for option in list(schema, key) {
                if types_only_null(option) {
                    continue;
                }
                let got = self.visit(option, depth + 1);
                if matches!(got, Got::Nothing) {
                    continue;
                }
                out = merge(out, got);
                if let (Got::Value(v), Some(d), Some(r)) =
                    (&mut out, schema.get("discriminator"), reference(option))
                {
                    discriminate(v, d, r);
                }
                break;
            }
        }
        out
    }

    fn object(&mut self, schema: &'a Value, depth: usize) -> Got {
        let mut out = Map::new();
        for (name, value) in fields(schema, "properties") {
            if self.left == 0 {
                break;
            }
            if self.hidden(value) {
                continue;
            }
            match self.visit(value, depth + 1) {
                Got::Value(v) => {
                    out.insert(name.clone(), v);
                }
                Got::Any => {
                    out.insert(name.clone(), json!({}));
                }
                Got::Nothing => {}
            }
        }
        // A map: one entry shows its shape.
        if out.is_empty()
            && schema.get("properties").is_none()
            && let Some(extra @ Value::Object(o)) = schema.get("additionalProperties")
            && !o.is_empty()
            && let Got::Value(v) = self.visit(extra, depth + 1)
        {
            out.insert("key".into(), v);
        }
        Got::Value(Value::Object(out))
    }

    fn hidden(&self, property: &'a Value) -> bool {
        let key = match self.direction {
            Direction::Request => "readOnly",
            Direction::Response => "writeOnly",
        };
        flag(property, key) || flag(self.all.refs.at(property), key)
    }

    fn array(&mut self, schema: &'a Value, depth: usize) -> Got {
        let mut out = Vec::new();
        for item in list(schema, "prefixItems") {
            match self.visit(item, depth + 1) {
                Got::Value(v) => out.push(v),
                Got::Any => out.push(json!({})),
                Got::Nothing => break,
            }
        }
        if out.is_empty()
            && let Some(items) = schema.get("items")
        {
            let min = schema.get("minItems").and_then(Value::as_u64);
            for _ in 0..min.unwrap_or(1).clamp(1, 5) {
                match self.visit(items, depth + 1) {
                    Got::Value(v) => out.push(v),
                    Got::Any | Got::Nothing => break,
                }
            }
        }
        Got::Value(Value::Array(out))
    }
}

fn types_only_null(schema: &Value) -> bool {
    match schema.get("type") {
        Some(Value::String(s)) => s == "null",
        Some(Value::Array(a)) => !a.is_empty() && a.iter().all(|t| t == "null"),
        _ => false,
    }
}

fn merge(base: Got, part: Got) -> Got {
    match (base, part) {
        (Got::Value(Value::Object(mut a)), Got::Value(Value::Object(b))) => {
            for (k, v) in b {
                match (a.get_mut(&k), v) {
                    // The same object described in two parts.
                    (Some(Value::Object(old)), Value::Object(new)) => old.extend(new),
                    (_, v) => {
                        a.insert(k, v);
                    }
                }
            }
            Got::Value(Value::Object(a))
        }
        // `type: object` alone, next to a part that says what it is.
        (Got::Value(Value::Object(a)), Got::Value(b)) if a.is_empty() => Got::Value(b),
        (Got::Any | Got::Nothing, part) => part,
        (base, _) => base,
    }
}

/// Fills the property that tells which of the schemas it is.
fn discriminate(value: &mut Value, discriminator: &Value, target: &str) {
    // In Swagger 2.0 it is only the name.
    let property = discriminator
        .as_str()
        .unwrap_or_else(|| text(discriminator, "propertyName"));
    let name = target.rsplit('/').next().unwrap_or_default();
    let mapped = fields(discriminator, "mapping")
        .find(|(_, v)| v.as_str().is_some_and(|v| v == target || v == name))
        .map_or(name, |(k, _)| k.as_str());
    if let Value::Object(o) = value
        && !property.is_empty()
    {
        o.insert(property.into(), mapped.into());
    }
}

fn number(schema: &Value, integer: bool) -> Value {
    let get = |k: &str| schema.get(k).and_then(Value::as_f64);
    let step = get("multipleOf").filter(|s| *s > 0.0);
    // The limit itself does not count: a number in 3.1, `true` next to the limit in 3.0.
    let above =
        get("exclusiveMinimum").or(get("minimum").filter(|_| flag(schema, "exclusiveMinimum")));
    let below =
        get("exclusiveMaximum").or(get("maximum").filter(|_| flag(schema, "exclusiveMaximum")));
    let low = match (get("minimum"), above) {
        (Some(a), Some(b)) => a.max(b),
        (a, b) => a.or(b).unwrap_or(f64::NEG_INFINITY),
    };
    let high = match (get("maximum"), below) {
        (Some(a), Some(b)) => a.min(b),
        (a, b) => a.or(b).unwrap_or(f64::INFINITY),
    };
    let fits = |n: f64| n >= low && n <= high && above != Some(n) && below != Some(n);
    let unit = step.unwrap_or(if integer { 1.0 } else { 0.1 });
    let n = if fits(0.0) {
        0.0
    } else if low > 0.0 || above == Some(low) && low == 0.0 {
        let n = if step.is_some() || integer {
            (low / unit).ceil() * unit
        } else {
            low
        };
        if above == Some(n) { n + unit } else { n }
    } else {
        let n = if step.is_some() || integer {
            (high / unit).floor() * unit
        } else {
            high
        };
        if below == Some(n) { n - unit } else { n }
    };
    if n.fract() == 0.0 && n.abs() < 9e15 {
        return Value::from(n as i64);
    }
    Number::from_f64(n).map_or(Value::from(0), Value::Number)
}

fn string(schema: &Value) -> String {
    let fixed = match text(schema, "format") {
        "date-time" => "2026-01-15T09:30:00Z",
        "date" => "2026-01-15",
        "time" => "09:30:00Z",
        "duration" => "PT1H",
        "email" | "idn-email" => "user@example.com",
        "uuid" => "3fa85f64-5717-4562-b3fc-2c963f66afa6",
        "uri" | "url" | "iri" => "https://example.com",
        "uri-reference" | "iri-reference" => "/path",
        "hostname" | "idn-hostname" => "example.com",
        "ipv4" => "192.0.2.1",
        "ipv6" => "2001:db8::1",
        "byte" | "base64" | "base64url" => "ZXhhbXBsZQ==",
        "binary" => "",
        "regex" => "^.*$",
        "json-pointer" => "/key",
        _ => "",
    };
    if !fixed.is_empty() || text(schema, "format") == "binary" {
        return fixed.into();
    }
    let get = |k: &str| schema.get(k).and_then(Value::as_u64);
    let mut out = String::from("string");
    let min = get("minLength").unwrap_or(0).min(1000) as usize;
    while out.len() < min {
        out.push_str("string");
    }
    let max = get("maxLength").map_or(usize::MAX, |m| m.min(1000) as usize);
    if out.len() > min.max(6) || out.len() > max {
        out.truncate(max.min(min.max(6)));
    }
    out
}
