//! One operation to one request, with its responses as examples.
use super::auth::{self, Secured};
use super::body;
use super::params::{self, Param};
use super::schema::{Direction, Sampler};
use super::{EXTRA, flag, text};
use crate::assemble::{
    Assembly, fields, has_header, is_json, list, object, row, split_url, variable,
};
use crate::common::{language_of, shorten};
use portopus_core::api::{ApiExample, ApiNoteCode, ApiNoteLevel, ApiParam, ApiRequest};
use serde_json::{Map, Value};

/// Examples of one response.
const MAX_EXAMPLES: usize = 20;

pub(super) struct Operation<'a> {
    pub method: String,
    pub path: &'a str,
    /// The Path Item, with the parameters shared by its operations.
    pub item: &'a Value,
    pub raw: &'a Value,
}

impl Operation<'_> {
    pub fn key(&self) -> String {
        format!("{} {}", self.method, self.path)
    }
    pub fn name(&self) -> String {
        let summary = text(self.raw, "summary").trim();
        let id = text(self.raw, "operationId").trim();
        match (summary, id) {
            ("", "") => self.key(),
            ("", id) => id.to_owned(),
            (s, _) => shorten(s, 200),
        }
    }
}

pub(super) struct Defaults {
    /// "{{baseUrl}}"
    pub base: String,
    pub security: Secured,
    pub declared: Value,
}

pub(super) fn request<'a>(
    s: &Sampler<'a>,
    op: &Operation<'a>,
    defaults: &Defaults,
    base: &str,
    place: &str,
    out: &mut Assembly,
) -> ApiRequest {
    let raw = op.raw;
    let mut description = text(raw, "description").trim().to_owned();
    if flag(raw, "deprecated") {
        description = format!("**Deprecated.** {description}").trim().to_owned();
    }
    if let Some(docs) = raw.get("externalDocs") {
        let url = text(docs, "url");
        let label = match text(docs, "description") {
            "" => url,
            d => d,
        };
        if !url.is_empty() {
            description = format!("{description}\n\n[{label}]({url})")
                .trim()
                .to_owned();
        }
    }
    let mut extra = object([("operation", op.key().into())]);
    for k in ["operationId", "deprecated"] {
        if let Some(v) = raw.get(k) {
            extra.insert(k.into(), v.clone());
        }
    }
    let mut request = ApiRequest {
        name: op.name(),
        description,
        method: op.method.clone(),
        extra: object([(EXTRA, Value::Object(extra))]),
        ..ApiRequest::default()
    };

    let parameters = parameters(s, op, place, out);
    let mut cookies: Vec<String> = Vec::new();
    let mut in_path: Map<String, Value> = Map::new();
    for p in &parameters {
        match p.location {
            "query" => request.query.extend(params::rows(p)),
            "querystring" => whole_query(p, &mut request, place, out),
            "path" => {
                in_path.insert(p.name.into(), params::single(p).into());
            }
            // The specification gives these to the body, the responses and the security.
            "header"
                if ["accept", "content-type", "authorization"]
                    .iter()
                    .any(|h| p.name.eq_ignore_ascii_case(h)) => {}
            "header" => request.headers.push(ApiParam {
                description: p.description.clone(),
                ..row(p.name, params::single(p), p.required)
            }),
            "cookie" if p.required => cookies.push(format!("{}={}", p.name, params::single(p))),
            "cookie" => out.note(
                ApiNoteLevel::Info,
                ApiNoteCode::UnsupportedField,
                place,
                format!("cookie {}", p.name),
            ),
            other => out.note(
                ApiNoteLevel::Lossy,
                ApiNoteCode::UnsupportedField,
                place,
                format!("{} ({other})", p.name),
            ),
        }
    }
    let (path, fixed) = split_url(op.path);
    request.query.splice(0..0, fixed);
    let path = path_template(&path, &parameters, &in_path, &mut request, out);
    request.url = format!("{base}{path}");

    if let Some(b) = raw.get("requestBody").and_then(|b| body::read(s, b)) {
        request.body = b.body;
        if let Some(t) = b.content_type {
            request.headers.push(row("Content-Type", t, true));
        }
        for other in b.others {
            out.note(
                ApiNoteLevel::Info,
                ApiNoteCode::UnsupportedBody,
                place,
                other,
            );
        }
    }

    // Set by the operation, or what the document says for all.
    let own = raw.get("security").filter(|v| **v != defaults.declared);
    let secured = match own {
        Some(v) => auth::read(s.refs, v, place, out),
        None => Secured {
            // `Inherit`
            auth: Default::default(),
            ..defaults.security.clone()
        },
    };
    request.auth = secured.auth;
    request.query.extend(secured.query);
    request.headers.extend(secured.headers);
    cookies.extend(secured.cookies);
    if !cookies.is_empty() {
        request
            .headers
            .push(row("Cookie", cookies.join("; "), true));
    }
    if !has_header(&request.headers, "accept")
        && let Some(media) = accepted(s, raw)
    {
        request.headers.push(row("Accept", media, true));
    }
    for (name, _) in fields(raw, "callbacks") {
        out.note(
            ApiNoteLevel::Info,
            ApiNoteCode::UnsupportedRequest,
            place,
            format!("callback {name}"),
        );
    }
    request
}

/// The ones of the path, replaced by those of the operation with the same name and place.
fn parameters<'a>(
    s: &Sampler<'a>,
    op: &Operation<'a>,
    place: &str,
    out: &mut Assembly,
) -> Vec<Param<'a>> {
    let own = list(op.raw, "parameters");
    let id = |p: &'a Value| {
        let p = s.refs.at(p);
        (text(p, "in"), text(p, "name"))
    };
    let taken: std::collections::HashSet<_> = own.iter().map(id).collect();
    let shared = list(op.item, "parameters")
        .iter()
        .filter(|p| !taken.contains(&id(p)));
    let mut found = Vec::new();
    for raw in shared.chain(own) {
        match params::read(s, raw) {
            Some(p) => found.push(p),
            None => out.note(
                ApiNoteLevel::Skipped,
                ApiNoteCode::InvalidPart,
                place,
                super::reference(raw).unwrap_or("parameter"),
            ),
        }
    }
    found
}

/// `in: querystring` of 3.2.
fn whole_query(p: &Param, request: &mut ApiRequest, place: &str, out: &mut Assembly) {
    match &p.value {
        Value::Object(o) => {
            for (k, v) in o {
                request
                    .query
                    .push(row(k, crate::assemble::scalar(v), p.required));
            }
        }
        Value::String(t) if t.contains('=') => {
            request.query.extend(split_url(&format!("?{t}")).1);
        }
        _ => out.note(
            ApiNoteLevel::Lossy,
            ApiNoteCode::UnsupportedField,
            place,
            "querystring",
        ),
    }
}

/// `{id}` that fills a segment becomes `:id`; inside one, a variable, as `:` only works for whole
/// segments.
fn path_template(
    path: &str,
    parameters: &[Param],
    values: &Map<String, Value>,
    request: &mut ApiRequest,
    out: &mut Assembly,
) -> String {
    let value = |name: &str| {
        values
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let about = |name: &str| {
        parameters
            .iter()
            .find(|p| p.location == "path" && p.name == name)
            .map(|p| p.description.clone())
            .unwrap_or_default()
    };
    let mut segments = Vec::new();
    for segment in path.split('/') {
        let whole = segment
            .strip_prefix('{')
            .and_then(|r| r.strip_suffix('}'))
            .filter(|n| !n.is_empty() && !n.contains(['{', '}']));
        if let Some(name) = whole {
            if !request.path_vars.iter().any(|p| p.key == name) {
                request.path_vars.push(ApiParam {
                    description: about(name),
                    ..row(name, value(name), true)
                });
            }
            segments.push(format!(":{name}"));
            continue;
        }
        let mut done = String::new();
        let mut rest = segment;
        while let Some((before, after)) = rest.split_once('{') {
            let Some((name, end)) = after.split_once('}') else {
                break;
            };
            done.push_str(before);
            let key = auth::variable_name(name);
            done.push_str(&format!("{{{{{key}}}}}"));
            let mut v = variable(key, value(name));
            v.description = about(name);
            out.variable(v);
            rest = end;
        }
        done.push_str(rest);
        segments.push(done);
    }
    segments.join("/")
}

/// Media type of the first successful response, to ask for it.
fn accepted<'a>(s: &Sampler<'a>, raw: &'a Value) -> Option<String> {
    fields(raw, "responses")
        .filter(|(code, _)| code.starts_with('2') || *code == "default")
        .find_map(|(_, r)| body::preferred(s.refs.at(r)))
        .map(|(m, _)| m.clone())
        .filter(|m| !m.contains('*'))
}

/// Status to show for "404", "4XX" or "default".
fn status(code: &str, success: bool) -> Option<u16> {
    match code {
        "default" => Some(if success { 500 } else { 200 }),
        c => {
            let digits = c.replace(['x', 'X'], "0");
            digits.parse().ok().filter(|n| (100..600).contains(n))
        }
    }
}

pub(super) fn examples<'a>(
    s: &Sampler<'a>,
    op: &Operation<'a>,
    request_id: &str,
    place: &str,
    out: &mut Assembly,
) {
    let success = fields(op.raw, "responses").any(|(c, _)| c.starts_with('2'));
    for (code, raw) in fields(op.raw, "responses") {
        if code.starts_with("x-") {
            continue;
        }
        let Some(status) = status(code, success) else {
            out.note(ApiNoteLevel::Skipped, ApiNoteCode::InvalidPart, place, code);
            continue;
        };
        let response = s.refs.at(raw);
        let about = match text(response, "summary") {
            "" => text(response, "description"),
            t => t,
        };
        let about = shorten(about.lines().next().unwrap_or_default().trim(), 120);
        let base = ApiExample {
            name: if about.is_empty() {
                code.clone()
            } else {
                about
            },
            status,
            status_text: crate::assemble::reason(status).into(),
            headers: headers(s, response),
            extra: object([(
                EXTRA,
                Value::Object(object([("response", code.as_str().into())])),
            )]),
            ..ApiExample::default()
        };
        for e in bodies(s, response, &base) {
            out.example(request_id, place, e);
        }
    }
}

fn headers<'a>(s: &Sampler<'a>, response: &'a Value) -> Vec<ApiParam> {
    fields(response, "headers")
        .filter(|(name, _)| !name.eq_ignore_ascii_case("content-type"))
        .map(|(name, raw)| {
            let h = s.refs.at(raw);
            let value = params::example(s, h)
                .or_else(|| s.sample(h.get("schema")?, Direction::Response))
                .unwrap_or_default();
            let p = Param {
                name,
                location: "header",
                required: true,
                style: "simple",
                explode: flag(h, "explode"),
                value,
                description: text(h, "description").trim().to_owned(),
            };
            ApiParam {
                description: p.description.clone(),
                ..row(name, params::single(&p), true)
            }
        })
        .collect()
}

/// The examples written for the response; without any, one made from the schema.
fn bodies<'a>(s: &Sampler<'a>, response: &'a Value, base: &ApiExample) -> Vec<ApiExample> {
    let mut out = Vec::new();
    let make = |name: String, media: &str, body: String| {
        let mut e = ApiExample {
            name,
            language: language_of(media),
            body,
            ..base.clone()
        };
        if !media.contains('*') {
            e.headers.insert(0, row("Content-Type", media, true));
        }
        e
    };
    for (media, content) in fields(response, "content") {
        let schema = content.get("schema").unwrap_or(&Value::Null);
        for (key, raw) in fields(content, "examples") {
            let example = s.refs.at(raw);
            let Some(value) = params::example_value(s, example) else {
                continue;
            };
            let name = match text(example, "summary") {
                "" => key.clone(),
                t => shorten(t, 120),
            };
            out.push(make(name, media, body::written(s, media, schema, &value)));
        }
        if let Some(value) = content.get("example").and_then(|v| s.copy(v)) {
            let text = body::written(s, media, schema, &value);
            out.push(make(base.name.clone(), media, text));
        }
        if out.len() >= MAX_EXAMPLES {
            out.truncate(MAX_EXAMPLES);
            return out;
        }
    }
    if !out.is_empty() {
        return out;
    }
    let Some((media, content)) = body::preferred(response) else {
        return vec![base.clone()];
    };
    let schema = content
        .get("schema")
        .or_else(|| content.get("itemSchema"))
        .unwrap_or(&Value::Null);
    let text = match s.sample(schema, Direction::Response) {
        Some(v) if is_json(media) || !matches!(&v, Value::Object(o) if o.is_empty()) => {
            body::written(s, media, schema, &v)
        }
        _ => String::new(),
    };
    vec![make(base.name.clone(), media, text)]
}
