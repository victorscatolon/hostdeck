use super::{ENVIRONMENTS, PRIVATE};
use crate::assemble::{body_media, has_header, join_url, row};
use crate::common::{Notes, content_type_of, looks_like_secret, secret_out, unsupported};
use crate::fill::{Tree, Values, auth_name, path_value};
use crate::har::plain_auth;
use crate::postman::names;
use crate::{Document, OutFile, WriteOptions};
use hostdeck_core::Result;
use hostdeck_core::api::{
    ApiAuth, ApiAuthKind, ApiBodyMode, ApiConversionNote, ApiHttpVersion, ApiNoteCode, ApiParam,
    ApiRequest, ApiRequestKind, ApiVariable,
};
use serde_json::{Map, Value};

const BOUNDARY: &str = "HostdeckBoundary";

/// One file with every request, and the environments in the files both programs look for.
pub fn write(
    doc: &Document,
    options: &WriteOptions,
) -> Result<(Vec<OutFile>, Vec<ApiConversionNote>)> {
    let collection = doc
        .collection
        .as_ref()
        .ok_or_else(|| unsupported("only a collection can be written as .http"))?;
    let mut w = Writer {
        out: String::new(),
        notes: Notes::default(),
        options,
        values: Values::new(doc),
    };
    for v in collection.variables.iter().filter(|v| v.enabled) {
        let value = w.variable(v);
        // The name goes until the `=`, and the value until the end of the line.
        if v.key.contains(['=', '\n', ' ']) || value.contains('\n') {
            w.notes
                .lossy(ApiNoteCode::UnsupportedField, format!("variable {}", v.key));
            continue;
        }
        w.line(&format!("@{} = {value}", v.key));
    }
    let tree = Tree::new(doc);
    if doc.folders.iter().any(|f| !f.variables.is_empty()) {
        w.notes
            .lossy(ApiNoteCode::UnsupportedField, "variables of the folders");
    }
    if !doc.folders.is_empty() {
        w.notes.info(ApiNoteCode::UnsupportedField, "folders");
    }
    for r in tree.requests() {
        let path = tree.path(r);
        path.iter().for_each(|f| w.notes.enter(&f.name));
        w.notes.enter(&r.name);
        w.request(r, tree.auth(r));
        (0..=path.len()).for_each(|_| w.notes.leave());
    }
    let mut files = vec![OutFile {
        path: format!("{}.http", names::safe(&collection.name)),
        data: w.out.clone().into_bytes(),
    }];
    let (mut shared, mut private) = (Map::new(), Map::new());
    for e in doc.environments.iter().filter(|e| !e.global) {
        let mut own = [Map::new(), Map::new()];
        for v in e.variables.iter().filter(|v| v.enabled) {
            let value = w.variable(v);
            if !v.secret || !value.is_empty() {
                own[usize::from(v.secret)].insert(v.key.clone(), value.into());
            }
        }
        let [plain, hidden] = own;
        shared.insert(e.name.clone(), Value::Object(plain));
        if !hidden.is_empty() {
            private.insert(e.name.clone(), Value::Object(hidden));
        }
    }
    for (path, all) in [(ENVIRONMENTS, shared), (PRIVATE, private)] {
        if !all.is_empty() {
            files.push(OutFile {
                path: path.into(),
                data: (serde_json::to_string_pretty(&all)? + "\n").into_bytes(),
            });
        }
    }
    Ok((files, w.notes.into_list()))
}

struct Writer<'a> {
    out: String,
    notes: Notes,
    options: &'a WriteOptions,
    values: Values<'a>,
}

fn one_line(text: &str) -> String {
    text.split(['\r', '\n'])
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Characters that would end a value of a form, outside `{{ }}`.
fn encode_form(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    let encode = |t: &str, out: &mut String| {
        for b in t.bytes() {
            match b {
                b'%' | b'&' | b'=' | b'+' | b'#' | b'\r' | b'\n' => {
                    out.push_str(&format!("%{b:02X}"))
                }
                b' ' => out.push('+'),
                b if b.is_ascii() => out.push(b as char),
                b => out.push_str(&format!("%{b:02X}")),
            }
        }
    };
    while let Some(at) = rest.find("{{") {
        let Some(end) = rest[at..].find("}}") else {
            break;
        };
        encode(&rest[..at], &mut out);
        out.push_str(&rest[at..at + end + 2]);
        rest = &rest[at + end + 2..];
    }
    encode(rest, &mut out);
    out
}

impl Writer<'_> {
    fn line(&mut self, text: &str) {
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn variable(&mut self, v: &ApiVariable) -> String {
        match v.secret {
            true => secret_out(&v.value, self.options, &v.key, &mut self.notes),
            false => v.value.value.clone(),
        }
    }

    fn hide(&mut self, p: &ApiParam) -> ApiParam {
        let mut p = p.clone();
        if !self.options.secrets && looks_like_secret(&p.key, &p.value) {
            self.notes
                .skipped(ApiNoteCode::SecretLeftOut, p.key.clone());
            p.value.clear();
        }
        p
    }

    /// Headers and query that the authentication becomes.
    fn auth(&mut self, auth: &ApiAuth) -> (Vec<ApiParam>, Vec<ApiParam>) {
        let mut shown = auth.clone();
        for (k, v) in &mut shown.params {
            if hostdeck_core::api::secret_auth_param(k) {
                v.value = secret_out(v, self.options, k, &mut self.notes);
            }
        }
        let get = |k: &str| {
            let v = shown.params.get(k).map(|v| v.value.as_str());
            v.unwrap_or_default().to_owned()
        };
        // These programs encode it themselves, so that variables work.
        let pair = |scheme: &str| {
            let value = format!("{scheme} {} {}", get("username"), get("password"));
            (
                vec![row("Authorization", value.trim_end(), true)],
                Vec::new(),
            )
        };
        match auth.kind {
            ApiAuthKind::Basic => pair("Basic"),
            ApiAuthKind::Digest => pair("Digest"),
            // Of the REST Client.
            ApiAuthKind::AwsV4 => {
                let mut value = format!("AWS {} {}", get("accessKey"), get("secretKey"));
                for (name, ours) in [
                    ("token", "sessionToken"),
                    ("region", "region"),
                    ("service", "service"),
                ] {
                    if !get(ours).is_empty() {
                        value.push_str(&format!(" {name}:{}", get(ours)));
                    }
                }
                (vec![row("Authorization", value, true)], Vec::new())
            }
            ApiAuthKind::Bearer => {
                let token = get("token");
                (
                    vec![row("Authorization", format!("Bearer {token}"), true)],
                    Vec::new(),
                )
            }
            ApiAuthKind::ApiKey => match get("in").as_str() {
                "query" => (Vec::new(), vec![row(get("key"), get("value"), true)]),
                _ => (vec![row(get("key"), get("value"), true)], Vec::new()),
            },
            _ => plain_auth(&shown, &self.values).unwrap_or_else(|| {
                self.notes
                    .lossy(ApiNoteCode::UnsupportedAuth, auth_name(auth.kind));
                Default::default()
            }),
        }
    }

    fn request(&mut self, r: &ApiRequest, auth: Option<&ApiAuth>) {
        if !self.out.is_empty() {
            self.out.push('\n');
        }
        self.line(format!("### {}", one_line(&r.name)).trim_end());
        for l in r.description.lines() {
            // `# @name` is a command.
            let mark = if l.trim_start().starts_with('@') {
                "# . "
            } else {
                "# "
            };
            self.line(format!("{mark}{l}").trim_end());
        }
        let s = &r.settings;
        if s.follow_redirects == Some(false) {
            self.line("# @no-redirect");
        }
        if s.cookies == Some(false) {
            self.line("# @no-cookie-jar");
        }
        if let Some(ms) = s.timeout_ms.filter(|t| *t > 0) {
            self.line(&format!("# @timeout {ms} ms"));
        }
        if !r.scripts.pre_request.is_empty() || !r.scripts.test.is_empty() {
            self.notes.skipped(ApiNoteCode::ForeignScript, "Postman");
        }

        let mut headers: Vec<ApiParam> = Vec::new();
        for h in &r.headers {
            let h = self.hide(h);
            headers.push(h);
        }
        let mut query: Vec<ApiParam> = Vec::new();
        for q in &r.query {
            if q.enabled {
                let mut q = self.hide(q);
                q.value = q.value.replace('#', "%23").replace('&', "%26");
                query.push(q);
            } else {
                self.notes
                    .lossy(ApiNoteCode::UnsupportedField, format!("query {}", q.key));
            }
        }
        if let Some(a) = auth {
            let (h, q) = self.auth(a);
            headers.extend(h);
            query.extend(q);
        }
        let mut url = one_line(&r.url);
        for p in &r.path_vars {
            url = path_value(&url, &p.key, &p.value);
        }
        let mut method = r.method.as_str();
        match r.kind {
            ApiRequestKind::WebSocket => method = "WEBSOCKET",
            ApiRequestKind::Grpc => {
                method = "GRPC";
                let scheme = if r.grpc.tls { "https://" } else { "" };
                url = format!("{scheme}{url}/{}/{}", r.grpc.service, r.grpc.method);
            }
            ApiRequestKind::Http if r.body.mode == ApiBodyMode::Graphql => {
                if method != "POST" {
                    method = "POST";
                }
                headers.push(row("X-Request-Type", "GraphQL", true));
            }
            ApiRequestKind::Http => {}
        }
        if method.is_empty() {
            method = "GET";
        }
        let version = match s.http_version {
            Some(ApiHttpVersion::Http2) => " HTTP/2",
            _ => "",
        };
        self.line(&format!("{method} {}{version}", join_url(&url, &query)));

        if r.kind == ApiRequestKind::Http
            && let Some(media) = body_media(r)
        {
            let default = match r.body.mode {
                ApiBodyMode::Raw => content_type_of(r.body.language).map(str::to_owned),
                ApiBodyMode::FormData => {
                    headers.retain(|h| !h.key.eq_ignore_ascii_case("content-type"));
                    Some(format!("multipart/form-data; boundary={BOUNDARY}"))
                }
                _ => Some(media),
            };
            if let Some(m) = default
                && !has_header(&headers, "content-type")
            {
                headers.push(row("Content-Type", m, true));
            }
        }
        for h in &headers {
            let mark = if h.enabled { "" } else { "# " };
            self.line(format!("{mark}{}: {}", h.key, one_line(&h.value)).trim_end());
        }
        let body = self.body(r);
        if !body.trim().is_empty() {
            self.out.push('\n');
            let mut safe = String::new();
            for l in body.lines() {
                // It would start another request.
                if l.starts_with("###") {
                    self.notes.lossy(ApiNoteCode::InvalidPart, "###");
                    safe.push(' ');
                }
                safe.push_str(l);
                safe.push('\n');
            }
            self.out.push_str(&safe);
        }
    }

    fn body(&mut self, r: &ApiRequest) -> String {
        if r.kind == ApiRequestKind::Grpc {
            return r.grpc.message.clone();
        }
        let b = &r.body;
        match b.mode {
            ApiBodyMode::None => String::new(),
            ApiBodyMode::Raw => b.raw.clone(),
            ApiBodyMode::Graphql => match b.graphql_variables.trim() {
                "" => b.graphql_query.clone(),
                v => format!("{}\n\n{v}", b.graphql_query.trim_end()),
            },
            ApiBodyMode::File => {
                self.notes.info(ApiNoteCode::LocalFile, "body");
                format!("< {}", b.file_path.as_deref().unwrap_or("./file"))
            }
            ApiBodyMode::UrlEncoded => {
                let mut out = Vec::new();
                for p in b.url_encoded.iter().filter(|p| p.enabled) {
                    let p = self.hide(p);
                    out.push(format!("{}={}", encode_form(&p.key), encode_form(&p.value)));
                }
                out.join("&\n")
            }
            ApiBodyMode::FormData => {
                let mut out = String::new();
                for f in b.form.iter().filter(|f| f.enabled) {
                    let name = f.key.replace('"', "%22");
                    out.push_str(&format!("--{BOUNDARY}\n"));
                    out.push_str(&format!("Content-Disposition: form-data; name=\"{name}\""));
                    let path = f.files.first().map_or("./file", String::as_str);
                    if f.file {
                        let file = crate::har::base_name(path);
                        out.push_str(&format!("; filename=\"{file}\""));
                        self.notes.info(ApiNoteCode::LocalFile, f.key.clone());
                    }
                    out.push('\n');
                    if let Some(t) = &f.content_type {
                        out.push_str(&format!("Content-Type: {t}\n"));
                    }
                    out.push('\n');
                    match f.file {
                        true => out.push_str(&format!("< {path}")),
                        false => {
                            let p = self.hide(&row(f.key.as_str(), f.value.as_str(), true));
                            out.push_str(&p.value);
                        }
                    }
                    out.push('\n');
                }
                out.push_str(&format!("--{BOUNDARY}--"));
                out
            }
        }
    }
}
