use super::{ENVIRONMENTS, PRIVATE};
use crate::Document;
use crate::assemble::{
    Assembly, essence, foreign_script, has_header, header, path_names, row, scalar, split_url,
    variable,
};
use crate::common::{Budget, Notes, guess_language, language_of, secret_name, shorten};
use crate::detect::{Source, read_text};
use crate::har::{decode_form, multipart};
use portopus_core::Result;
use portopus_core::api::{
    ApiAuth, ApiAuthKind, ApiBody, ApiBodyMode, ApiFormat, ApiGrpc, ApiLanguage, ApiNoteCode,
    ApiRequest, ApiRequestKind, ApiValue, ApiVariable,
};
use serde_json::Value;

/// Of a file, and of each environment.
const MAX_VARIABLES: usize = 5000;

pub fn read(source: &Source) -> Result<Vec<Document>> {
    let name = source.name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = [".http", ".rest"]
        .iter()
        .find_map(|e| name.strip_suffix(e))
        .unwrap_or(name);
    let mut out = Assembly::new(
        ApiFormat::HttpFile,
        if name.is_empty() { "HTTP" } else { name },
    );
    let mut notes = Notes::default();
    let mut budget = Budget::default();
    let text = source.text.trim_start_matches('\u{feff}');
    let mut title = String::new();
    let mut block: Vec<&str> = Vec::new();
    for line in text.lines().chain(std::iter::once("###")) {
        let Some(rest) = line.strip_prefix("###") else {
            block.push(line);
            continue;
        };
        budget.take()?;
        let found = Block::parse(&title, &block, &mut notes);
        for v in found.variables {
            if out.collection.variables.len() < MAX_VARIABLES {
                out.variable(v);
            } else {
                notes.skipped(ApiNoteCode::InvalidPart, "variables");
            }
        }
        if let Some(r) = found.request {
            out.request(None, r);
        }
        block.clear();
        title = rest.trim_matches(['#', ' ', '\t']).to_owned();
    }
    if let Some(path) = &source.path {
        environments(path, &mut out, &mut notes);
    }
    let mut out = out.finish();
    out.notes.extend(notes.into_list());
    Ok(vec![out])
}

fn environments(path: &std::path::Path, out: &mut Assembly, notes: &mut Notes) {
    let mut found: Vec<(String, Vec<ApiVariable>)> = Vec::new();
    for (file, private) in [(ENVIRONMENTS, false), (PRIVATE, true)] {
        let path = path.with_file_name(file);
        // A link could lead to any file of the computer.
        if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let Some(Value::Object(all)) = read_text(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
        else {
            notes.skipped(ApiNoteCode::InvalidPart, file);
            continue;
        };
        for (name, values) in all.iter().take(200) {
            if name == "$schema" {
                continue;
            }
            let at = match found.iter().position(|(n, _)| n == name) {
                Some(i) => i,
                None => {
                    found.push((name.clone(), Vec::new()));
                    found.len() - 1
                }
            };
            for (k, v) in values.as_object().into_iter().flatten().take(MAX_VARIABLES) {
                // `Security` and `SSLConfiguration` are settings, not variables.
                if v.is_object() || v.is_array() {
                    notes.skipped(ApiNoteCode::UnsupportedField, format!("{name}: {k}"));
                    continue;
                }
                let mut new = variable(k.as_str(), variables(&scalar(v), notes));
                new.secret = private || secret_name(k);
                let rows = &mut found[at].1;
                match rows.iter_mut().find(|r| r.key == *k) {
                    Some(old) => *old = new,
                    None => rows.push(new),
                }
            }
        }
    }
    for (name, rows) in found {
        // In VS Code, what every environment sees.
        if name == "$shared" {
            rows.into_iter().for_each(|v| out.variable(v));
        } else {
            out.environment(&name, rows);
        }
    }
}

#[derive(Default)]
struct Block {
    variables: Vec<ApiVariable>,
    request: Option<ApiRequest>,
}

const METHODS: [&str; 13] = [
    "GET",
    "POST",
    "PUT",
    "PATCH",
    "DELETE",
    "HEAD",
    "OPTIONS",
    "TRACE",
    "CONNECT",
    "QUERY",
    "GRAPHQL",
    "WEBSOCKET",
    "GRPC",
];

/// Text of a comment, without its mark.
fn comment(line: &str) -> Option<&str> {
    let line = line.trim_start();
    line.strip_prefix('#')
        .map(|l| l.trim_start_matches('#'))
        .or_else(|| line.strip_prefix("//"))
        .map(str::trim)
}

/// A line that only looks like the end of a body: `> {% ... %}`, `> file.js`, `>> file`, `<> file`.
fn after_body(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('>') else {
        return line.starts_with("<> ");
    };
    if let Some(r) = rest.strip_prefix('>') {
        return r.trim_start_matches('!').starts_with([' ', '\t']);
    }
    let rest = rest.trim();
    rest.starts_with("{%") || (rest.ends_with(".js") && !rest.contains(' '))
}

/// Text between `{%` and `%}`, from the line where it starts. Leaves `at` after its end.
fn script(lines: &[&str], at: &mut usize) -> String {
    let mut out = String::new();
    let first = lines[*at].split_once("{%").map_or("", |(_, r)| r);
    let mut line = first;
    loop {
        *at += 1;
        if let Some((before, _)) = line.split_once("%}") {
            out.push_str(before);
            break;
        }
        out.push_str(line);
        out.push('\n');
        match lines.get(*at) {
            Some(l) => line = l,
            None => break,
        }
    }
    out.trim_matches('\n').trim_end().to_owned()
}

impl Block {
    fn parse(title: &str, lines: &[&str], notes: &mut Notes) -> Self {
        let mut out = Self::default();
        let mut request = ApiRequest::default();
        let mut name = String::new();
        let mut about: Vec<&str> = Vec::new();
        let mut before: Vec<String> = Vec::new();
        let mut at = 0;
        notes.enter(title);
        while let Some(line) = lines.get(at) {
            let trimmed = line.trim();
            if let Some(c) = comment(trimmed) {
                match c.strip_prefix('@') {
                    Some(d) => directive(d, &mut name, &mut request, notes),
                    None if !c.is_empty() => about.push(c),
                    None => {}
                }
            } else if let Some(v) = trimmed.strip_prefix('@') {
                if let Some((k, v)) = v.split_once('=') {
                    let mut v = variable(k.trim(), variables(v.trim(), notes));
                    v.secret = secret_name(&v.key);
                    out.variables.push(v);
                }
            } else if trimmed.starts_with("< {%") || trimmed.starts_with("<{%") {
                before.push(script(lines, &mut at));
                continue;
            } else if trimmed.starts_with("< ") {
                notes.lossy(ApiNoteCode::LocalFile, "pre-request script");
            } else if trimmed.starts_with("import ") || trimmed.starts_with("run ") {
                notes.skipped(ApiNoteCode::UnsupportedRequest, "import");
            } else if !trimmed.is_empty() {
                break;
            }
            at += 1;
        }
        if at >= lines.len() {
            notes.leave();
            return out;
        }

        let mut address = lines[at].trim().to_owned();
        at += 1;
        while let Some(line) = lines.get(at) {
            let trimmed = line.trim();
            let continues = line.starts_with([' ', '\t']) && !trimmed.is_empty()
                || trimmed.starts_with(['?', '&']);
            if !continues {
                break;
            }
            if comment(trimmed).is_none() {
                address.push_str(trimmed);
            }
            at += 1;
        }
        let mut method = "GET";
        let mut url = address.as_str();
        if let Some((first, rest)) = address.split_once([' ', '\t'])
            && (METHODS.contains(&first)
                || (first.len() <= 30
                    && first.bytes().all(|b| b.is_ascii_uppercase() || b == b'-')))
        {
            method = first;
            url = rest.trim();
        }
        if let Some((u, version)) = url.rsplit_once(" HTTP/") {
            url = u.trim_end();
            request.settings.http_version = match version.trim() {
                "2" | "2.0" | "2 (Prior Knowledge)" => {
                    Some(portopus_core::api::ApiHttpVersion::Http2)
                }
                _ => None,
            };
        }

        while let Some(line) = lines.get(at) {
            let trimmed = line.trim();
            if trimmed.is_empty() || after_body(line) {
                break;
            }
            let (text, enabled) = match comment(trimmed) {
                Some(c) => (c, false),
                None => (trimmed, true),
            };
            if let Some((k, v)) = text.split_once(':')
                && !k.is_empty()
                && !k.contains([' ', '/', '{'])
            {
                let value = variables(v.trim(), notes);
                request.headers.push(row(k, value, enabled));
            }
            at += 1;
        }

        let mut body: Vec<&str> = Vec::new();
        let mut after: Vec<String> = Vec::new();
        while let Some(line) = lines.get(at) {
            if !after_body(line) {
                // What comes after the handlers is not part of the body.
                if after.is_empty() {
                    body.push(line);
                }
            } else if line.starts_with('>') && line.contains("{%") {
                after.push(script(lines, &mut at));
                continue;
            } else if line.starts_with(">>") || line.starts_with("<>") {
                notes.info(ApiNoteCode::LocalFile, "response");
            } else {
                notes.lossy(ApiNoteCode::LocalFile, "response handler");
            }
            at += 1;
        }
        for (when, sources, to) in [
            ("pre-request", before, &mut request.scripts.pre_request),
            ("response", after, &mut request.scripts.test),
        ] {
            if !sources.is_empty() {
                notes.lossy(ApiNoteCode::ForeignScript, when);
                *to = foreign_script("HTTP client", &sources.join("\n"));
            }
        }

        let mut url = variables(url, notes);
        let host = header(&request.headers, "host").to_owned();
        if url.starts_with('/') && !host.is_empty() {
            url = format!("{host}{url}");
            request
                .headers
                .retain(|h| !h.key.eq_ignore_ascii_case("host"));
        }
        let (url, query) = split_url(&url);
        request.query = query;
        request.name = match (title, name.as_str()) {
            ("", "") => {
                let rest = url.split_once("://").map_or(url.as_str(), |(_, r)| r);
                let path = rest.find('/').map_or("/", |i| &rest[i..]);
                format!("{method} {}", shorten(path, 100))
            }
            ("", n) => n.to_owned(),
            (t, _) => t.to_owned(),
        };
        request.path_vars = path_names(&url)
            .into_iter()
            .map(|n| row(n, "", true))
            .collect();
        request.url = url;
        request.description = about.join("\n");
        request.method = method.to_owned();
        let text = body.join("\n");
        let text = text.trim_matches('\n').trim_end();
        fill_body(text, &mut request, notes);
        authorization(&mut request);
        notes.plain_secrets(&request.headers);
        notes.plain_secrets(&request.query);
        notes.leave();
        out.request = Some(request);
        out
    }
}

fn directive(text: &str, name: &mut String, request: &mut ApiRequest, notes: &mut Notes) {
    let (key, value) = text.split_once([' ', '=', '\t']).unwrap_or((text, ""));
    let value = value.trim_matches(['=', ' ', '\t']);
    match key {
        "name" => *name = value.to_owned(),
        "no-redirect" => request.settings.follow_redirects = Some(false),
        "no-cookie-jar" => request.settings.cookies = Some(false),
        "no-auto-encoding" => request.settings.encode_url = Some(false),
        "timeout" => {
            // Seconds, unless it says otherwise.
            let end = value
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(value.len());
            let unit = match value[end..].trim() {
                "ms" => 1,
                "m" => 60_000,
                _ => 1000,
            };
            request.settings.timeout_ms = value[..end]
                .parse::<u32>()
                .ok()
                .map(|n| n.saturating_mul(unit));
        }
        // Only about how the editor shows it.
        "note" | "no-log" => {}
        other => notes.info(ApiNoteCode::UnsupportedField, format!("@{other}")),
    }
}

/// System variables under the names used here, and a note for what does not exist.
fn variables(text: &str, notes: &mut Notes) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("{{") {
        let Some((name, end)) = after.split_once("}}") else {
            break;
        };
        out.push_str(before);
        rest = end;
        let inside = name.trim();
        let new = match inside {
            "$uuid" | "$random.uuid" | "$guid" => "$guid",
            "$timestamp" => "$timestamp",
            "$isoTimestamp" => "$isoTimestamp",
            "$randomInt" => "$randomInt",
            "$random.email" => "$randomEmail",
            n if !n.starts_with(['$', '%']) && !n.contains([' ', '(', '[', '*']) => {
                // `login.response.body.id` is a value of another response.
                if n.contains(".response.") || n.contains(".request.") {
                    notes.lossy(ApiNoteCode::UnsupportedField, format!("{{{{{n}}}}}"));
                }
                n
            }
            n => {
                notes.lossy(
                    ApiNoteCode::UnsupportedField,
                    format!("{{{{{}}}}}", n.split([' ', '(']).next().unwrap_or_default()),
                );
                n
            }
        };
        out.push_str(&format!("{{{{{new}}}}}"));
    }
    out.push_str(rest);
    out
}

/// `< file`, and `<@ file` or `<@latin1 file` when its variables are replaced.
fn is_file(line: &str) -> bool {
    line.strip_prefix('<').is_some_and(|r| {
        let r = r
            .strip_prefix('@')
            .map_or(r, |r| r.find([' ', '\t']).map_or("", |i| &r[i..]));
        r.starts_with([' ', '\t']) && !r.trim().is_empty() && !r.trim().starts_with(['<', '>'])
    })
}

fn fill_body(text: &str, request: &mut ApiRequest, notes: &mut Notes) {
    let media = header(&request.headers, "content-type").to_owned();
    let kind = essence(&media);
    match request.method.as_str() {
        "WEBSOCKET" => {
            request.kind = ApiRequestKind::WebSocket;
            request.method = "GET".into();
        }
        "GRPC" => {
            request.kind = ApiRequestKind::Grpc;
            request.method.clear();
            let url = std::mem::take(&mut request.url);
            let mut parts = url.rsplitn(3, '/');
            let method = parts.next().unwrap_or_default().to_owned();
            let service = parts.next().unwrap_or_default().to_owned();
            let url = parts.next().unwrap_or_default();
            let secure = url.starts_with("grpcs://") || url.starts_with("https://");
            request.url = url.split_once("://").map_or(url, |(_, r)| r).to_owned();
            request.grpc = ApiGrpc {
                tls: secure,
                service,
                method,
                reflection: true,
                message: variables(text, notes),
                ..ApiGrpc::default()
            };
            return;
        }
        _ => {}
    }
    let marked = header(&request.headers, "x-request-type").eq_ignore_ascii_case("graphql");
    if request.method == "GRAPHQL" || marked {
        request.method = "POST".into();
        // A body of this kind always goes out as JSON.
        request.headers.retain(|h| {
            !h.key.eq_ignore_ascii_case("x-request-type")
                && !(h.key.eq_ignore_ascii_case("content-type") && h.value == "application/json")
        });
        // The variables are the JSON after the last blank line.
        let split = text
            .rfind("\n\n")
            .filter(|i| text[*i..].trim_start().starts_with('{'))
            .filter(|i| guess_language(&text[*i..]) == ApiLanguage::Json);
        let (query, vars) = match split {
            Some(i) if !text[..i].trim().is_empty() => text.split_at(i),
            _ => (text, ""),
        };
        request.body = ApiBody {
            mode: ApiBodyMode::Graphql,
            graphql_query: variables(query.trim(), notes),
            graphql_variables: variables(vars.trim(), notes),
            ..ApiBody::default()
        };
        return;
    }
    if text.is_empty() {
        return;
    }
    if text.lines().count() == 1 && is_file(text) {
        request.body.mode = ApiBodyMode::File;
        notes.lossy(ApiNoteCode::LocalFile, "body");
        return;
    }
    if kind == "multipart/form-data" {
        request.body.mode = ApiBodyMode::FormData;
        request.body.form = multipart(text, &media);
        for f in &mut request.body.form {
            if is_file(f.value.trim()) {
                f.file = true;
                f.value.clear();
            }
            f.value = variables(&f.value, notes);
            if f.file {
                notes.lossy(ApiNoteCode::LocalFile, f.key.clone());
            }
        }
        // The app makes its own boundary.
        request
            .headers
            .retain(|h| !h.key.eq_ignore_ascii_case("content-type"));
        return;
    }
    if kind == "application/x-www-form-urlencoded" {
        let joined: String = text.lines().map(str::trim).collect();
        request.body.mode = ApiBodyMode::UrlEncoded;
        request.body.url_encoded = decode_form(&variables(&joined, notes));
        return;
    }
    if text.lines().any(is_file) {
        notes.lossy(ApiNoteCode::LocalFile, "body");
    }
    request.body = ApiBody {
        mode: ApiBodyMode::Raw,
        raw: variables(text, notes),
        language: match media.is_empty() {
            true => guess_language(text),
            false => language_of(&media),
        },
        ..ApiBody::default()
    };
    // Without the header, nothing says it goes out as JSON: keep it that way.
    if media.is_empty() && !has_header(&request.headers, "content-type") {
        request.body.language = match request.kind {
            ApiRequestKind::Http => ApiLanguage::Text,
            _ => request.body.language,
        };
    }
}

/// The forms of `Authorization` that these programs calculate, and the ones that are a token.
fn authorization(request: &mut ApiRequest) {
    let value = header(&request.headers, "authorization").to_owned();
    let Some((scheme, rest)) = value.split_once(' ') else {
        return;
    };
    let rest = rest.trim();
    // Spaces inside `{{ }}` do not separate.
    let compact = rest.replace("{{ ", "{{").replace(" }}", "}}");
    let words: Vec<&str> = compact.split_whitespace().collect();
    let auth = |kind, params: &[(&str, &str)]| ApiAuth {
        kind,
        params: params
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| ((*k).to_owned(), ApiValue::plain(*v)))
            .collect(),
        ..ApiAuth::default()
    };
    let new = match (scheme.to_ascii_lowercase().as_str(), words.as_slice()) {
        ("bearer", [token]) => auth(ApiAuthKind::Bearer, &[("token", token)]),
        (s @ ("basic" | "digest"), parts) => {
            let kind = match s {
                "basic" => ApiAuthKind::Basic,
                _ => ApiAuthKind::Digest,
            };
            let pair = match parts {
                [user, password] => Some((*user, *password)),
                // Base64 has no `:`.
                [one] => one.split_once(':'),
                _ => None,
            };
            let Some((user, password)) = pair else { return };
            auth(kind, &[("username", user), ("password", password)])
        }
        ("aws", [key, secret, others @ ..]) => {
            let find = |name: &str| {
                others
                    .iter()
                    .find_map(|o| o.strip_prefix(name)?.strip_prefix(':'))
                    .unwrap_or_default()
            };
            auth(
                ApiAuthKind::AwsV4,
                &[
                    ("accessKey", key),
                    ("secretKey", secret),
                    ("sessionToken", find("token")),
                    ("region", find("region")),
                    ("service", find("service")),
                ],
            )
        }
        _ => return,
    };
    request.auth = new;
    request
        .headers
        .retain(|h| !(h.enabled && h.key.eq_ignore_ascii_case("authorization")));
}
