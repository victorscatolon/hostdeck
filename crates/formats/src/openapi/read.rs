//! A whole document: servers, folders and operations.
use super::auth::{self, variable_name};
use super::operation::{self, Defaults, Operation};
use super::refs::Resolver;
use super::schema::Sampler;
use super::text;
use crate::ReadOptions;
use crate::assemble::{Assembly, fields, list, scalar, variable};
use crate::common::shorten;
use portopus_core::api::{ApiNoteCode, ApiNoteLevel, ApiVariable};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

const MAX_OPERATIONS: usize = 20_000;
const MAX_DEPTH: usize = 8;
const METHODS: [&str; 9] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace", "query",
];
const BASE: &str = "baseUrl";

/// Fills `out` and returns the request of each operation.
pub(super) fn document(
    root: &Value,
    address: &str,
    options: &ReadOptions,
    out: &mut Assembly,
) -> BTreeMap<String, String> {
    let refs = Resolver::new(root);
    let sampler = Sampler::new(&refs);
    let info = root.get("info").unwrap_or(&Value::Null);
    out.collection.name = match text(info, "title").trim() {
        "" => "API".into(),
        t => shorten(t, 200),
    };
    let summary = text(info, "summary").trim();
    let description = text(info, "description").trim();
    out.collection.description = match (summary, description) {
        ("", d) => d.to_owned(),
        (s, "") => s.to_owned(),
        (s, d) => format!("{s}\n\n{d}"),
    };
    servers(root, address, out);
    let declared = root.get("security").cloned().unwrap_or_default();
    let security = auth::read(&refs, &declared, "", out);
    out.collection.auth = security.auth.clone();
    let defaults = Defaults {
        base: format!("{{{{{BASE}}}}}"),
        security,
        declared,
    };

    let operations = operations(root, &refs, out);
    let mut folders = match options.group_by_path {
        true => Folders::by_path(&operations),
        false => Folders::by_tag(root, &operations, out),
    };
    let mut done = BTreeMap::new();
    for op in &operations {
        let name = op.name();
        let (folder, place) = folders.of(op, out);
        let place = match place.is_empty() {
            true => name,
            false => format!("{place} / {name}"),
        };
        let own = [op.raw, op.item]
            .iter()
            .find_map(|v| list(v, "servers").first());
        let base = match own {
            Some(server) => {
                let (url, variables) = server_url(server, address, out);
                variables.into_iter().for_each(|v| out.variable(v));
                url
            }
            None => defaults.base.clone(),
        };
        let request = operation::request(&sampler, op, &defaults, &base, &place, out);
        let id = out.request(folder, request);
        operation::examples(&sampler, op, &id, &place, out);
        done.insert(op.key(), id);
    }
    for (name, _) in fields(root, "webhooks") {
        out.note(
            ApiNoteLevel::Skipped,
            ApiNoteCode::UnsupportedRequest,
            "",
            format!("webhook {name}"),
        );
    }
    if sampler.exhausted() {
        out.note(
            ApiNoteLevel::Lossy,
            ApiNoteCode::BodyTooLarge,
            "",
            "examples",
        );
    }
    done
}

fn operations<'a>(root: &'a Value, refs: &Resolver<'a>, out: &mut Assembly) -> Vec<Operation<'a>> {
    let mut found: Vec<Operation> = Vec::new();
    for (path, raw) in fields(root, "paths") {
        if path.starts_with("x-") {
            continue;
        }
        let item = refs.at(raw);
        let Some(entries) = item.as_object() else {
            out.note(ApiNoteLevel::Skipped, ApiNoteCode::InvalidPart, "", path);
            continue;
        };
        // 3.1 allows operations next to the `$ref`.
        let beside = raw.as_object().filter(|_| !std::ptr::eq(raw, item));
        let fixed = entries
            .iter()
            .chain(beside.into_iter().flatten())
            .filter(|(k, _)| METHODS.contains(&k.as_str()))
            .map(|(k, v)| (k.to_ascii_uppercase(), v));
        let custom = fields(item, "additionalOperations").map(|(k, v)| (k.clone(), v));
        for (method, op) in fixed.chain(custom) {
            if !op.is_object() {
                out.note(
                    ApiNoteLevel::Skipped,
                    ApiNoteCode::InvalidPart,
                    "",
                    format!("{method} {path}"),
                );
                continue;
            }
            if found.len() >= MAX_OPERATIONS {
                out.note(
                    ApiNoteLevel::Skipped,
                    ApiNoteCode::UnsupportedRequest,
                    "",
                    format!("only the first {MAX_OPERATIONS} operations"),
                );
                return found;
            }
            found.push(Operation {
                method,
                path,
                item,
                raw: op,
            });
        }
    }
    found
}

/// Address of a server with `{name}` as `{{name}}`, and its variables.
fn server_url(server: &Value, address: &str, out: &mut Assembly) -> (String, Vec<ApiVariable>) {
    let mut url = text(server, "url").trim().to_owned();
    if !url.contains("://") && !url.starts_with('{') && !url.starts_with("//") {
        url = absolute(&url, address).unwrap_or_else(|| {
            out.note(
                ApiNoteLevel::Lossy,
                ApiNoteCode::InvalidPart,
                "",
                format!("server {url}"),
            );
            let slash = if url.starts_with('/') || url.is_empty() {
                ""
            } else {
                "/"
            };
            format!("http://localhost{slash}{url}")
        });
    }
    let mut variables = Vec::new();
    for (name, v) in fields(server, "variables") {
        // `baseUrl` is ours.
        let key = match variable_name(name) {
            k if k == BASE => "serverBaseUrl".to_owned(),
            k => k,
        };
        url = url.replace(&format!("{{{name}}}"), &format!("{{{{{key}}}}}"));
        let mut row = variable(key, scalar(v.get("default").unwrap_or(&Value::Null)));
        row.description = text(v, "description").trim().to_owned();
        let choices: Vec<String> = list(v, "enum").iter().take(30).map(scalar).collect();
        if choices.len() > 1 {
            row.description = format!("{} ({})", row.description, choices.join(", "))
                .trim()
                .to_owned();
        }
        variables.push(row);
    }
    (url.trim_end_matches('/').to_owned(), variables)
}

/// A relative server is relative to where the document was read from.
fn absolute(url: &str, address: &str) -> Option<String> {
    let (scheme, rest) = address.split_once("://")?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let rest = rest.split(['?', '#']).next()?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if url.starts_with('/') {
        return Some(format!("{scheme}://{host}{url}"));
    }
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    for p in url.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    let path = parts.join("/");
    Some(format!("{scheme}://{host}/{path}"))
}

fn servers(root: &Value, address: &str, out: &mut Assembly) {
    let servers = list(root, "servers");
    let default = serde_json::json!({"url": "/"});
    let (url, variables) = server_url(servers.first().unwrap_or(&default), address, out);
    // Without an environment chosen, the first one is in effect.
    out.variable(variable(BASE, url));
    variables.into_iter().for_each(|v| out.variable(v));
    if servers.len() < 2 {
        return;
    }
    let mut names: HashMap<String, usize> = HashMap::new();
    for server in servers.iter().take(100) {
        let (url, own) = server_url(server, address, out);
        let mut name = [text(server, "name"), text(server, "description")]
            .iter()
            .map(|t| shorten(t.lines().next().unwrap_or_default().trim(), 80))
            .find(|t| !t.is_empty())
            .unwrap_or_else(|| text(server, "url").to_owned());
        let times = names.entry(name.clone()).or_default();
        *times += 1;
        if *times > 1 {
            name = format!("{name} {times}");
        }
        let mut all = vec![variable(BASE, url)];
        all.extend(own);
        out.environment(&name, all);
    }
}

/// Folder of each operation, created when the first request goes in.
struct Folders {
    by_path: bool,
    /// Tag to its parent, name and description.
    tags: HashMap<String, (Option<String>, String, String)>,
    /// Segments all paths begin with, which would only add levels.
    shared: usize,
    made: HashMap<Vec<String>, (String, String)>,
}

fn segments(path: &str) -> Vec<String> {
    path.split('?')
        .next()
        .unwrap_or_default()
        .split('/')
        .filter(|s| !s.is_empty() && !s.contains('{'))
        .map(str::to_owned)
        .collect()
}

impl Folders {
    fn by_path(operations: &[Operation]) -> Self {
        let mut shared: Option<Vec<String>> = None;
        for op in operations {
            let own: Vec<String> = op
                .path
                .split('/')
                .filter(|s| !s.is_empty())
                .take_while(|s| !s.contains('{'))
                .map(str::to_owned)
                .collect();
            // The last one names the resource, so it is never shared.
            let own = &own[..own.len().saturating_sub(1)];
            shared = Some(match shared {
                None => own.to_vec(),
                Some(s) => s
                    .into_iter()
                    .zip(own)
                    .take_while(|(a, b)| a == *b)
                    .map(|(a, _)| a)
                    .collect(),
            });
        }
        Self {
            by_path: true,
            tags: HashMap::new(),
            shared: shared.map_or(0, |s| s.len()),
            made: HashMap::new(),
        }
    }

    fn by_tag(root: &Value, operations: &[Operation], out: &mut Assembly) -> Self {
        let mut tags = HashMap::new();
        for t in list(root, "tags") {
            let name = text(t, "name");
            let shown = match text(t, "summary") {
                "" => name,
                s => s,
            };
            let parent = Some(text(t, "parent"))
                .filter(|p| !p.is_empty())
                .map(str::to_owned);
            tags.entry(name.to_owned()).or_insert((
                parent,
                shown.to_owned(),
                text(t, "description").trim().to_owned(),
            ));
        }
        let mut folders = Self {
            by_path: false,
            tags,
            shared: 0,
            made: HashMap::new(),
        };
        // The order of the list of tags, without the ones nobody uses.
        let used: std::collections::HashSet<&str> = operations.iter().map(tag).collect();
        for t in list(root, "tags") {
            let name = text(t, "name");
            if !name.is_empty() && used.contains(name) {
                folders.make(folders.tag_path(name), out);
            }
        }
        folders
    }

    fn tag_path(&self, tag: &str) -> Vec<String> {
        let mut path = vec![tag.to_owned()];
        let mut at = tag;
        while let Some((Some(parent), _, _)) = self.tags.get(at) {
            if path.len() >= MAX_DEPTH || path.iter().any(|p| p == parent) {
                break;
            }
            path.push(parent.clone());
            at = parent;
        }
        path.reverse();
        path
    }

    /// Id of the folder and its place in the tree.
    fn make(&mut self, path: Vec<String>, out: &mut Assembly) -> (Option<String>, String) {
        let mut parent: Option<String> = None;
        let mut place = String::new();
        for depth in 1..=path.len() {
            let key = path[..depth].to_vec();
            let (id, at) = match self.made.get(&key) {
                Some(found) => found.clone(),
                None => {
                    let raw = &path[depth - 1];
                    let (name, about) = match self.tags.get(raw).filter(|_| !self.by_path) {
                        Some((_, name, about)) => (name.clone(), about.clone()),
                        None => (raw.clone(), String::new()),
                    };
                    let at = match place.is_empty() {
                        true => name.clone(),
                        false => format!("{place} / {name}"),
                    };
                    let folder = out.folder(parent.clone(), &name);
                    folder.description = about;
                    let made = (folder.id.clone(), at);
                    self.made.insert(key, made.clone());
                    made
                }
            };
            parent = Some(id);
            place = at;
        }
        (parent, place)
    }

    fn of(&mut self, op: &Operation, out: &mut Assembly) -> (Option<String>, String) {
        let path = if self.by_path {
            let all = segments(op.path);
            all.into_iter().skip(self.shared).take(MAX_DEPTH).collect()
        } else {
            match tag(op) {
                "" => Vec::new(),
                t => self.tag_path(t),
            }
        };
        self.make(path, out)
    }
}

fn tag<'a>(op: &Operation<'a>) -> &'a str {
    list(op.raw, "tags")
        .first()
        .and_then(Value::as_str)
        .unwrap_or_default()
}
