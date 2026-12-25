//! Pieces shared by the readers: a document under construction, and tolerant access to JSON.
use crate::Document;
use crate::common::{content_type_of, new_id, shorten, text_of};
use hostdeck_core::api::{
    ApiBodyMode, ApiCollection, ApiConversionNote, ApiEnvironment, ApiExample, ApiFolder,
    ApiFormat, ApiNoteCode, ApiNoteLevel, ApiParam, ApiRequest, ApiSpec, ApiValue, ApiVariable,
};
use serde_json::{Map, Value};
use std::collections::HashSet;

/// More than this says nothing new and only makes the report heavy.
const MAX_NOTES: usize = 2000;

/// Collects a document, giving ids and positions in the order things arrive.
pub(crate) struct Assembly {
    pub format: ApiFormat,
    pub collection: ApiCollection,
    pub folders: Vec<ApiFolder>,
    pub requests: Vec<ApiRequest>,
    pub examples: Vec<ApiExample>,
    pub environments: Vec<ApiEnvironment>,
    pub spec: Option<ApiSpec>,
    notes: Vec<ApiConversionNote>,
    seen: HashSet<(ApiNoteCode, String, String)>,
    next: f64,
}

impl Assembly {
    pub fn new(format: ApiFormat, name: &str) -> Self {
        Self {
            format,
            collection: ApiCollection {
                id: new_id(),
                name: name.into(),
                ..ApiCollection::default()
            },
            folders: Vec::new(),
            requests: Vec::new(),
            examples: Vec::new(),
            environments: Vec::new(),
            spec: None,
            notes: Vec::new(),
            seen: HashSet::new(),
            next: 0.0,
        }
    }

    pub fn position(&mut self) -> f64 {
        self.next += 1.0;
        self.next
    }

    /// Repeated notes are kept once.
    pub fn note(
        &mut self,
        level: ApiNoteLevel,
        code: ApiNoteCode,
        place: impl Into<String>,
        detail: impl Into<String>,
    ) {
        if self.notes.len() >= MAX_NOTES {
            return;
        }
        let (place, detail) = (place.into(), shorten(&detail.into(), 200));
        if self.seen.insert((code, place.clone(), detail.clone())) {
            self.notes.push(ApiConversionNote {
                level,
                code,
                place,
                detail,
            });
        }
    }

    pub fn folder(&mut self, parent: Option<String>, name: &str) -> &mut ApiFolder {
        let sort = self.position();
        let at = self.folders.len();
        self.folders.push(ApiFolder {
            id: new_id(),
            collection_id: self.collection.id.clone(),
            parent_id: parent,
            name: name.into(),
            sort,
            ..ApiFolder::default()
        });
        &mut self.folders[at]
    }

    /// Fills the ids and the position, and returns the id.
    pub fn request(&mut self, folder: Option<String>, mut request: ApiRequest) -> String {
        request.id = new_id();
        request.collection_id = self.collection.id.clone();
        request.folder_id = folder;
        request.sort = self.position();
        let id = request.id.clone();
        self.requests.push(request);
        id
    }

    pub fn example(&mut self, request_id: &str, place: &str, mut example: ApiExample) {
        if example.body.len() > crate::MAX_EXAMPLE {
            example.body = cut(&example.body, crate::MAX_EXAMPLE);
            self.note(
                ApiNoteLevel::Lossy,
                ApiNoteCode::BodyTooLarge,
                place,
                example.name.clone(),
            );
        }
        example.id = new_id();
        example.collection_id = self.collection.id.clone();
        example.request_id = request_id.into();
        example.sort = self.position();
        self.examples.push(example);
    }

    pub fn environment(&mut self, name: &str, variables: Vec<ApiVariable>) -> &mut ApiEnvironment {
        let sort = self.position();
        let at = self.environments.len();
        self.environments.push(ApiEnvironment {
            id: new_id(),
            name: name.into(),
            collection_id: Some(self.collection.id.clone()),
            sort,
            variables,
            ..ApiEnvironment::default()
        });
        &mut self.environments[at]
    }

    /// Adds a variable to the collection, unless one with the same name exists.
    pub fn variable(&mut self, value: ApiVariable) {
        if !self.collection.variables.iter().any(|v| v.key == value.key) {
            self.collection.variables.push(value);
        }
    }

    pub fn finish(self) -> Document {
        Document {
            format: self.format,
            collection: Some(self.collection),
            folders: self.folders,
            requests: self.requests,
            examples: self.examples,
            environments: self.environments,
            spec: self.spec,
            notes: self.notes,
        }
    }

    /// For a file that only has environments.
    pub fn finish_environments(mut self) -> Document {
        for e in &mut self.environments {
            e.collection_id = None;
        }
        Document {
            collection: None,
            ..self.finish()
        }
    }
}

/// Cut at a character boundary.
pub(crate) fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Text of a field, or empty.
pub(crate) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}
pub(crate) fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or_default()
}
pub(crate) fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}
/// Fields of an object, in the order of the file.
pub(crate) fn fields<'a>(
    value: &'a Value,
    key: &str,
) -> impl Iterator<Item = (&'a String, &'a Value)> {
    value
        .get(key)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
}

/// Text of a scalar, with nothing for null; objects and lists as JSON.
pub(crate) fn scalar(value: &Value) -> String {
    text_of(value).unwrap_or_default()
}
pub(crate) fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

pub(crate) fn row(key: impl Into<String>, value: impl Into<String>, enabled: bool) -> ApiParam {
    ApiParam {
        key: key.into(),
        value: value.into(),
        enabled,
        description: String::new(),
    }
}
pub(crate) fn variable(key: impl Into<String>, value: impl Into<String>) -> ApiVariable {
    ApiVariable {
        key: key.into(),
        value: ApiValue::plain(value),
        enabled: true,
        ..ApiVariable::default()
    }
}
pub(crate) fn object<const N: usize>(entries: [(&str, Value); N]) -> Map<String, Value> {
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
}

pub(crate) fn has_header(rows: &[ApiParam], name: &str) -> bool {
    rows.iter()
        .any(|h| h.enabled && h.key.eq_ignore_ascii_case(name))
}
pub(crate) fn header<'a>(rows: &'a [ApiParam], name: &str) -> &'a str {
    rows.iter()
        .find(|h| h.enabled && h.key.eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
        .unwrap_or_default()
}
/// Without parameters, in lower case.
pub(crate) fn essence(media: &str) -> String {
    media
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}
pub(crate) fn is_json(media: &str) -> bool {
    let m = essence(media);
    m == "application/json" || m == "text/json" || m.ends_with("+json")
}
/// `Content-Type` a request goes out with, if it has a body.
pub(crate) fn body_media(request: &ApiRequest) -> Option<String> {
    let own = header(&request.headers, "content-type");
    if request.body.mode != ApiBodyMode::None && !own.is_empty() {
        return Some(own.to_owned());
    }
    Some(
        match request.body.mode {
            ApiBodyMode::None => return None,
            ApiBodyMode::Raw => content_type_of(request.body.language).unwrap_or("text/plain"),
            ApiBodyMode::UrlEncoded => "application/x-www-form-urlencoded",
            ApiBodyMode::FormData => "multipart/form-data",
            ApiBodyMode::File => "application/octet-stream",
            ApiBodyMode::Graphql => "application/json",
        }
        .to_owned(),
    )
}

/// Script of another program, kept to be read. Never runs.
pub(crate) fn foreign_script(program: &str, source: &str) -> String {
    let mut out = format!("// {program} script, not run:");
    for line in source.trim_end().lines() {
        out.push_str("\n// ");
        out.push_str(line);
    }
    out
}

/// Splits an address as typed into the part the model keeps in `url` and the rows of the query.
/// Text inside `{{ }}` is never split.
pub(crate) fn split_url(url: &str) -> (String, Vec<ApiParam>) {
    let mut depth = 0usize;
    let mut question = None;
    let bytes = url.as_bytes();
    let mut i = 0;
    let mut end = url.len();
    while i < bytes.len() {
        if bytes[i..].starts_with(b"{{") {
            depth += 1;
            i += 2;
            continue;
        }
        if bytes[i..].starts_with(b"}}") {
            depth = depth.saturating_sub(1);
            i += 2;
            continue;
        }
        if depth == 0 && bytes[i] == b'?' && question.is_none() {
            question = Some(i);
        }
        if depth == 0 && bytes[i] == b'#' {
            end = i;
            break;
        }
        i += 1;
    }
    let Some(q) = question else {
        return (url[..end].to_owned(), Vec::new());
    };
    let rows = url[q + 1..end]
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            row(k, v, true)
        })
        .collect();
    (url[..q].to_owned(), rows)
}

pub(crate) fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Content",
        423 => "Locked",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

/// Joins the rows in effect to the address, before any fragment.
pub(crate) fn join_url(url: &str, query: &[ApiParam]) -> String {
    let mut out = url.to_owned();
    let mut separator = if url.contains('?') { '&' } else { '?' };
    for p in query.iter().filter(|p| p.enabled) {
        out.push(separator);
        out.push_str(&p.key);
        if !p.value.is_empty() {
            out.push('=');
            out.push_str(&p.value);
        }
        separator = '&';
    }
    out
}

/// Path variables of an address, which other programs do not always list.
pub(crate) fn path_names(url: &str) -> Vec<&str> {
    let path = url.split_once("://").map_or(url, |(_, rest)| rest);
    path.split('/')
        .skip(1)
        .filter_map(|s| s.strip_prefix(':'))
        .filter(|n| !n.is_empty())
        .collect()
}

/// Our folders have no headers: those of other programs go into each request, unless it has one
/// with the same name.
pub(crate) fn inherit_headers(own: &mut Vec<ApiParam>, inherited: &[ApiParam]) {
    for h in inherited.iter().filter(|h| h.enabled) {
        if !has_header(own, &h.key) {
            own.push(h.clone());
        }
    }
}
/// The headers of a folder with those of what it is in.
pub(crate) fn stack_headers(outer: &[ApiParam], own: Vec<ApiParam>) -> Vec<ApiParam> {
    let mut all = own;
    inherit_headers(&mut all, outer);
    all
}
