//! XML of an example, with the names the schema gives in `xml`.
use super::refs::{Resolver, reference};
use crate::assemble::{flag, list, scalar, text};
use serde_json::Value;

const MAX_DEPTH: usize = 32;

/// `None` if the value has no XML form, such as a list without a wrapper.
pub(super) fn write<'a>(refs: &Resolver<'a>, schema: &'a Value, value: &Value) -> Option<String> {
    let own = text(schema.get("xml").unwrap_or(&Value::Null), "name");
    let target = refs.at(schema);
    let named = text(target.get("xml").unwrap_or(&Value::Null), "name");
    let component = reference(schema)
        .and_then(|r| r.rsplit('/').next())
        .unwrap_or("root");
    let name = [own, named, component]
        .into_iter()
        .find(|n| !n.is_empty())
        .unwrap_or("root");
    let mut w = Writer {
        refs,
        out: String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"),
    };
    match value {
        Value::Array(items) => {
            let inner = target.get("items").unwrap_or(&Value::Null);
            w.open(name, target, &[], 0);
            w.out.push('\n');
            let item = item_name(refs, inner, "item");
            for v in items {
                w.element(&item, inner, v, 1);
            }
            w.out.push_str(&format!("</{name}>"));
        }
        v => w.element(name, schema, v, 0),
    }
    Some(w.out.trim_end().to_owned())
}

struct Writer<'r, 'a> {
    refs: &'r Resolver<'a>,
    out: String,
}

fn valid(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}
/// Names that XML does not accept would break the document.
fn name_of(name: &str) -> String {
    if valid(name) {
        return name.to_owned();
    }
    let fixed: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if valid(&fixed) {
        fixed
    } else {
        format!("_{fixed}")
    }
}
pub(super) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn xml<'a>(refs: &Resolver<'a>, schema: &'a Value) -> &'a Value {
    schema
        .get("xml")
        .or_else(|| refs.at(schema).get("xml"))
        .unwrap_or(&Value::Null)
}
fn item_name<'a>(refs: &Resolver<'a>, schema: &'a Value, default: &str) -> String {
    let name = text(xml(refs, schema), "name");
    if !name.is_empty() {
        return name.into();
    }
    match reference(schema).and_then(|r| r.rsplit('/').next()) {
        Some(n) if default == "item" => n.into(),
        _ => default.into(),
    }
}

/// Schema of a property, also when it comes from one of the parts of the object.
pub(super) fn property<'a>(
    refs: &Resolver<'a>,
    schema: &'a Value,
    name: &str,
    depth: usize,
) -> Option<&'a Value> {
    if depth > 8 {
        return None;
    }
    let schema = refs.at(schema);
    schema
        .get("properties")
        .and_then(|p| p.get(name))
        .or_else(|| {
            ["allOf", "oneOf", "anyOf"]
                .iter()
                .flat_map(|k| list(schema, k))
                .take(50)
                .find_map(|part| property(refs, part, name, depth + 1))
        })
}

impl<'a> Writer<'_, 'a> {
    fn open(
        &mut self,
        name: &str,
        schema: &'a Value,
        attributes: &[(String, String)],
        depth: usize,
    ) {
        let x = xml(self.refs, schema);
        self.out.push_str(&"  ".repeat(depth));
        self.out.push('<');
        self.out.push_str(name);
        let namespace = text(x, "namespace");
        if !namespace.is_empty() {
            let prefix = text(x, "prefix");
            let colon = if prefix.is_empty() { "" } else { ":" };
            self.out
                .push_str(&format!(" xmlns{colon}{prefix}=\"{}\"", escape(namespace)));
        }
        for (k, v) in attributes {
            self.out.push_str(&format!(" {k}=\"{}\"", escape(v)));
        }
        self.out.push('>');
    }

    fn element(&mut self, name: &str, schema: &'a Value, value: &Value, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let prefix = text(xml(self.refs, schema), "prefix");
        let name = match prefix {
            "" => name_of(name),
            p => name_of(&format!("{p}:{name}")),
        };
        let Value::Object(o) = value else {
            self.open(&name, schema, &[], depth);
            self.out.push_str(&escape(&scalar(value)));
            self.out.push_str(&format!("</{name}>\n"));
            return;
        };
        let mut attributes = Vec::new();
        let mut children = Vec::new();
        for (key, v) in o {
            let part = property(self.refs, schema, key, 0).unwrap_or(&Value::Null);
            let x = xml(self.refs, part);
            let own = match text(x, "name") {
                "" => key.as_str(),
                n => n,
            };
            if flag(x, "attribute") || text(x, "nodeType") == "attribute" {
                attributes.push((name_of(own), scalar(v)));
            } else {
                children.push((own.to_owned(), key, part, v));
            }
        }
        self.open(&name, schema, &attributes, depth);
        self.out.push('\n');
        for (own, key, part, v) in children {
            let Value::Array(items) = v else {
                self.element(&own, part, v, depth + 1);
                continue;
            };
            let inner = self.refs.at(part).get("items").unwrap_or(&Value::Null);
            let x = xml(self.refs, part);
            let wrapped = flag(x, "wrapped") || text(x, "nodeType") == "element";
            // Without the wrapper, the name of the list itself is not used.
            let item = item_name(self.refs, inner, if wrapped { &own } else { key });
            if wrapped {
                let own = name_of(&own);
                self.open(&own, part, &[], depth + 1);
                self.out.push('\n');
                for v in items {
                    self.element(&item, inner, v, depth + 2);
                }
                self.out
                    .push_str(&format!("{}</{own}>\n", "  ".repeat(depth + 1)));
            } else {
                for v in items {
                    self.element(&item, inner, v, depth + 1);
                }
            }
        }
        self.out
            .push_str(&format!("{}</{name}>\n", "  ".repeat(depth)));
    }
}
