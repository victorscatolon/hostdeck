//! cURL commands copied from a browser, a page or a terminal.
use crate::Document;
use crate::common::*;
use crate::detect::Source;
use crate::postman::{parse_query, split_url};
use portopus_core::api::*;
use portopus_core::{Error, Result};

mod shell;

/// Commands read from one text, as when a browser copies every request.
const MAX_COMMANDS: usize = 5000;

/// The text from the program on, without the prompt of a terminal.
fn command_of(text: &str) -> Option<&str> {
    let mut text = text.trim_start();
    for prompt in ["$ ", "# ", "% ", "> "] {
        text = text.strip_prefix(prompt).unwrap_or(text).trim_start();
    }
    if text.starts_with("PS ")
        && let Some((path, rest)) = text.split_once('>')
        && !path.contains('\n')
    {
        text = rest.trim_start();
    }
    let first = text.split_ascii_whitespace().next()?;
    let program = first.rsplit(['/', '\\']).next()?;
    let known = program.eq_ignore_ascii_case("curl") || program.eq_ignore_ascii_case("curl.exe");
    (known && text.len() > first.len()).then_some(text)
}

pub fn looks_like(text: &str) -> bool {
    command_of(text).is_some()
}

/// `None` when the text is not a cURL command.
pub fn parse(text: &str) -> Option<Result<ApiRequest>> {
    Some(parse_with_notes(text)?.map(|r| r.0))
}

/// Also what the command has and the request does not.
pub fn parse_with_notes(text: &str) -> Option<Result<(ApiRequest, Vec<ApiConversionNote>)>> {
    let text = command_of(text)?;
    if text.len() as u64 > crate::MAX_FILE {
        return Some(Err(Error::invalid("the command is too large")));
    }
    let command = shell::split(text, shell::guess(text));
    Some(command.and_then(|(command, _)| {
        let mut notes = Notes::default();
        let request = build(command, &mut notes)?;
        Ok((request, notes.into_list()))
    }))
}

pub fn read(source: &Source) -> Result<Vec<Document>> {
    let id = new_id();
    let mut notes = Notes::default();
    let mut requests: Vec<ApiRequest> = Vec::new();
    let mut rest = source.text.as_str();
    let shell = shell::guess(rest);
    while let Some(text) = command_of(rest) {
        let (command, after) = shell::split(text, shell)?;
        let mut request = build(command, &mut notes)?;
        request.id = new_id();
        request.collection_id.clone_from(&id);
        request.sort = sort_at(requests.len());
        requests.push(request);
        if requests.len() >= MAX_COMMANDS {
            return Err(Error::invalid("the text has too many commands"));
        }
        rest =
            after.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|'));
    }
    let Some(first) = requests.first() else {
        return Err(Error::invalid("the text is not a cURL command"));
    };
    Ok(vec![Document {
        format: ApiFormat::Curl,
        collection: Some(ApiCollection {
            id,
            name: match requests.len() {
                1 => first.name.clone(),
                _ => "cURL".into(),
            },
            ..ApiCollection::default()
        }),
        requests,
        notes: notes.into_list(),
        ..Document::default()
    }])
}

/// What comes after `-` and takes a value.
const SHORT_WITH_VALUE: &str = "AbcCdDeEFhHKmoPQrtTuUwxXyYz";

/// Options that take a value and do not change the request.
const IGNORED_WITH_VALUE: &[&str] = &[
    "abstract-unix-socket",
    "alt-svc",
    "cookie-jar",
    "connect-timeout",
    "continue-at",
    "create-file-mode",
    "delegation",
    "dns-interface",
    "dns-ipv4-addr",
    "dns-ipv6-addr",
    "dns-servers",
    "dump-header",
    "egd-file",
    "engine",
    "etag-compare",
    "etag-save",
    "expect100-timeout",
    "happy-eyeballs-timeout-ms",
    "help",
    "hsts",
    "interface",
    "keepalive-cnt",
    "keepalive-time",
    "libcurl",
    "limit-rate",
    "local-port",
    "max-filesize",
    "output",
    "output-dir",
    "parallel-max",
    "proto",
    "proto-default",
    "proto-redir",
    "pubkey",
    "quote",
    "random-file",
    "rate",
    "retry",
    "retry-delay",
    "retry-max-time",
    "speed-limit",
    "speed-time",
    "stderr",
    "telnet-option",
    "tftp-blksize",
    "time-cond",
    "trace",
    "trace-ascii",
    "trace-config",
    "variable",
    "write-out",
    "ftp-port",
    "ftp-account",
    "ftp-method",
    "krb",
    "mail-auth",
    "mail-from",
    "mail-rcpt",
    "login-options",
    "sasl-authzid",
    "socks5-gssapi-service",
    "service-name",
    "hostpubmd5",
    "hostpubsha256",
    "ip-tos",
    "vlan-priority",
    "haproxy-clientip",
    "preproxy",
    "ftp-alternative-to-user",
];

/// Options that take a value and would change how the request goes out.
const UNSUPPORTED_WITH_VALUE: &[&str] = &[
    "cacert",
    "capath",
    "cert",
    "cert-type",
    "ciphers",
    "config",
    "connect-to",
    "crlfile",
    "curves",
    "doh-url",
    "ech",
    "key",
    "key-type",
    "netrc-file",
    "noproxy",
    "pass",
    "pinnedpubkey",
    "proxy",
    "proxy-cacert",
    "proxy-capath",
    "proxy-cert",
    "proxy-cert-type",
    "proxy-ciphers",
    "proxy-crlfile",
    "proxy-header",
    "proxy-key",
    "proxy-key-type",
    "proxy-pass",
    "proxy-pinnedpubkey",
    "proxy-service-name",
    "proxy-tls13-ciphers",
    "proxy-tlsauthtype",
    "proxy-tlspassword",
    "proxy-tlsuser",
    "proxy-user",
    "proxy1.0",
    "request-target",
    "resolve",
    "sigalgs",
    "socks4",
    "socks4a",
    "socks5",
    "socks5-hostname",
    "tls-max",
    "tls13-ciphers",
    "tlsauthtype",
    "tlspassword",
    "tlsuser",
    "unix-socket",
];

/// Options without a value that only matter to who runs the command.
const IGNORED: &[&str] = &[
    "silent",
    "show-error",
    "verbose",
    "include",
    "fail",
    "fail-with-body",
    "fail-early",
    "no-fail",
    "progress-bar",
    "no-progress-meter",
    "progress-meter",
    "no-buffer",
    "buffer",
    "compressed",
    "globoff",
    "remote-name",
    "remote-name-all",
    "remote-header-name",
    "remote-time",
    "create-dirs",
    "junk-session-cookies",
    "keepalive",
    "no-keepalive",
    "tcp-nodelay",
    "tcp-fastopen",
    "ipv4",
    "ipv6",
    "styled-output",
    "no-styled-output",
    "parallel",
    "parallel-immediate",
    "raw",
    "tr-encoding",
    "http0.9",
    "disable",
    "location-trusted",
    "retry-all-errors",
    "retry-connrefused",
    "tlsv1",
    "tlsv1.0",
    "tlsv1.1",
    "tlsv1.2",
    "tlsv1.3",
    "ssl",
    "ssl-reqd",
    "no-alpn",
    "alpn",
    "no-sessionid",
    "sessionid",
    "clobber",
    "no-clobber",
    "skip-existing",
    "path-as-is",
    "false-start",
    "suppress-connect-headers",
    "version",
    "manual",
    "trace-time",
    "trace-ids",
    "xattr",
    "remove-on-error",
    "form-escape",
    "use-ascii",
    "no-npn",
    "ca-native",
    "dump-ca-embed",
    "basic",
];

fn long_name(c: char) -> &'static str {
    match c {
        'A' => "user-agent",
        'b' => "cookie",
        'c' => "cookie-jar",
        'C' => "continue-at",
        'd' => "data",
        'D' => "dump-header",
        'e' => "referer",
        'E' => "cert",
        'F' => "form",
        'G' => "get",
        'h' => "help",
        'H' => "header",
        'I' => "head",
        'k' => "insecure",
        'K' => "config",
        'L' => "location",
        'm' => "max-time",
        'n' => "netrc",
        'o' => "output",
        'P' => "ftp-port",
        'Q' => "quote",
        'r' => "range",
        't' => "telnet-option",
        'T' => "upload-file",
        'u' => "user",
        'U' => "proxy-user",
        'w' => "write-out",
        'x' => "proxy",
        'X' => "request",
        'y' => "speed-time",
        'Y' => "speed-limit",
        'z' => "time-cond",
        '0' => "http1.0",
        ':' => "next",
        '1' | '2' | '3' | '4' | '6' | 'a' | 'B' | 'f' | 'g' | 'i' | 'j' | 'J' | 'l' | 'M' | 'N'
        | 'O' | 'p' | 'q' | 'R' | 's' | 'S' | 'v' | 'V' | 'Z' | '#' => "silent",
        _ => "",
    }
}

#[derive(Default)]
struct Parts {
    urls: Vec<String>,
    method: Option<String>,
    headers: Vec<ApiParam>,
    /// Pieces of the body, joined with `&`.
    data: Vec<String>,
    data_file: bool,
    json: bool,
    query: Vec<ApiParam>,
    form: Vec<ApiFormField>,
    user: Option<String>,
    scheme: Option<ApiAuthKind>,
    bearer: Option<String>,
    aws: Option<String>,
    cookies: Vec<String>,
    get: bool,
    head: bool,
    upload: bool,
    settings: ApiSettings,
    stdin: Option<String>,
}

fn build(command: shell::Command, notes: &mut Notes) -> Result<ApiRequest> {
    let mut parts = Parts {
        stdin: command.stdin,
        ..Parts::default()
    };
    let mut args = command.args.into_iter().skip(1);
    let missing = || Error::invalid("an option of the command has no value");
    let mut only_urls = false;
    while let Some(arg) = args.next() {
        if only_urls || !arg.starts_with('-') || arg == "-" {
            parts.urls.push(arg);
            continue;
        }
        if arg == "--" {
            only_urls = true;
            continue;
        }
        if let Some(name) = arg.strip_prefix("--") {
            // cURL does not take `--name=value`, but pages have it.
            let (name, joined) = match name.split_once('=') {
                Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
                None => (name.to_owned(), None),
            };
            if takes_value(&name) {
                let value = joined.or_else(|| args.next()).ok_or_else(missing)?;
                parts.option(&name, value, notes);
            } else if name == "next" {
                notes.skipped(ApiNoteCode::UnsupportedRequest, "--next");
                break;
            } else {
                parts.flag(&name, notes);
            }
            continue;
        }
        let mut end = false;
        for (at, c) in arg.char_indices().skip(1) {
            let name = long_name(c);
            if name.is_empty() {
                notes.skipped(ApiNoteCode::UnsupportedField, format!("-{c}"));
            } else if SHORT_WITH_VALUE.contains(c) {
                let joined = &arg[at + c.len_utf8()..];
                let value = match joined.is_empty() {
                    true => args.next().ok_or_else(missing)?,
                    false => joined.to_owned(),
                };
                parts.option(name, value, notes);
                break;
            } else if name == "next" {
                notes.skipped(ApiNoteCode::UnsupportedRequest, "--next");
                end = true;
            } else {
                parts.flag(name, notes);
            }
        }
        if end {
            break;
        }
    }
    parts.finish(notes)
}

fn takes_value(name: &str) -> bool {
    const USED: &[&str] = &[
        "request",
        "header",
        "data",
        "data-ascii",
        "data-raw",
        "data-binary",
        "data-urlencode",
        "json",
        "form",
        "form-string",
        "user",
        "oauth2-bearer",
        "aws-sigv4",
        "cookie",
        "user-agent",
        "referer",
        "url",
        "url-query",
        "max-time",
        "max-redirs",
        "range",
        "upload-file",
    ];
    USED.contains(&name)
        || IGNORED_WITH_VALUE.contains(&name)
        || UNSUPPORTED_WITH_VALUE.contains(&name)
}

fn header(key: &str, value: &str) -> ApiParam {
    ApiParam {
        key: key.into(),
        value: value.into(),
        enabled: true,
        ..ApiParam::default()
    }
}

impl Parts {
    fn flag(&mut self, name: &str, notes: &mut Notes) {
        match name {
            "get" => self.get = true,
            "head" => self.head = true,
            "location" => self.settings.follow_redirects = Some(true),
            "location-trusted" => {
                self.settings.follow_redirects = Some(true);
                notes.lossy(ApiNoteCode::UnsupportedField, "--location-trusted");
            }
            "no-location" => self.settings.follow_redirects = Some(false),
            "post301" | "post302" | "post303" => self.settings.keep_method = Some(true),
            "insecure" => notes.skipped(ApiNoteCode::TlsCheckOff, "--insecure"),
            "digest" => self.scheme = Some(ApiAuthKind::Digest),
            "ntlm" => self.scheme = Some(ApiAuthKind::Ntlm),
            "http1.0" | "http1.1" => self.settings.http_version = Some(ApiHttpVersion::Http1),
            "http2" => self.settings.http_version = Some(ApiHttpVersion::Http2),
            "http2-prior-knowledge" => {
                self.settings.http_version = Some(ApiHttpVersion::Http2);
                notes.lossy(ApiNoteCode::UnsupportedField, "--http2-prior-knowledge");
            }
            name if IGNORED.contains(&name) => {}
            "negotiate" | "anyauth" => {
                notes.lossy(ApiNoteCode::UnsupportedAuth, format!("--{name}"));
            }
            name => notes.skipped(
                ApiNoteCode::UnsupportedField,
                format!("--{}", shorten(name, 40)),
            ),
        }
    }

    fn option(&mut self, name: &str, value: String, notes: &mut Notes) {
        match name {
            "request" => self.method = Some(value),
            "url" => self.urls.push(value),
            "header" => self.header(&value, notes),
            "user-agent" => self.replace_header("User-Agent", &value),
            "referer" => {
                let value = value.strip_suffix(";auto").unwrap_or(&value);
                self.replace_header("Referer", value);
            }
            "range" => self.replace_header("Range", &format!("bytes={value}")),
            "cookie" if value.contains('=') => self.cookies.push(value),
            "cookie" => notes.skipped(ApiNoteCode::LocalFile, "--cookie"),
            "data" | "data-ascii" => match value.strip_prefix('@') {
                Some("-") if self.stdin.is_some() => {
                    // Without the line breaks, as cURL reads a file here.
                    let text = self.stdin.take().unwrap_or_default();
                    self.data.push(text.replace(['\r', '\n'], ""));
                }
                Some(_) => self.file(notes),
                None => self.data.push(value),
            },
            "data-binary" => match value.strip_prefix('@') {
                Some("-") if self.stdin.is_some() => self.data.extend(self.stdin.take()),
                Some(_) => self.file(notes),
                None => self.data.push(value),
            },
            "data-raw" => self.data.push(value),
            "json" => {
                self.json = true;
                let text = match value.strip_prefix('@') {
                    Some("-") if self.stdin.is_some() => self.stdin.take(),
                    Some(_) => {
                        self.file(notes);
                        None
                    }
                    None => Some(value),
                };
                // Pieces of JSON are put together without `&`.
                match (text, self.data.last_mut()) {
                    (Some(text), Some(last)) => last.push_str(&text),
                    (Some(text), None) => self.data.push(text),
                    (None, _) => {}
                }
            }
            "data-urlencode" => match urlencoded(&value) {
                Some(piece) => self.data.push(piece),
                None => self.file(notes),
            },
            "url-query" => match value.strip_prefix('+') {
                Some(raw) => self.query.extend(parse_query(raw)),
                None => match urlencoded(&value) {
                    Some(piece) => self.query.extend(parse_query(&piece)),
                    None => self.file(notes),
                },
            },
            "form" => self.field(&value, notes),
            "form-string" => {
                let (key, value) = value.split_once('=').unwrap_or((&value, ""));
                self.form.push(ApiFormField {
                    key: key.into(),
                    value: value.into(),
                    enabled: true,
                    ..ApiFormField::default()
                });
            }
            "user" => self.user = Some(value),
            "oauth2-bearer" => self.bearer = Some(value),
            "aws-sigv4" => self.aws = Some(value),
            "max-redirs" => self.settings.max_redirects = value.parse().ok(),
            "max-time" => {
                let seconds: Option<f64> = value.parse().ok().filter(|s| *s >= 0.0);
                self.settings.timeout_ms = seconds.map(|s| (s * 1000.0) as u32);
            }
            "upload-file" => {
                self.upload = true;
                self.file(notes);
            }
            name if UNSUPPORTED_WITH_VALUE.contains(&name) => {
                notes.skipped(ApiNoteCode::UnsupportedField, format!("--{name}"));
            }
            _ => {}
        }
    }

    /// The path is not brought in: a command from a page must not be able to send a local file.
    fn file(&mut self, notes: &mut Notes) {
        self.data_file = true;
        notes.info(ApiNoteCode::LocalFile, "body");
    }

    fn header(&mut self, text: &str, notes: &mut Notes) {
        if text.starts_with('@') {
            notes.skipped(ApiNoteCode::LocalFile, "--header");
            return;
        }
        match text.split_once(':') {
            Some((key, value)) => self.headers.push(header(key.trim(), value.trim())),
            // `Name;` sends it empty.
            None => {
                if let Some(key) = text.trim().strip_suffix(';') {
                    self.headers.push(header(key, ""));
                }
            }
        }
    }

    fn replace_header(&mut self, key: &str, value: &str) {
        self.headers.retain(|h| !h.key.eq_ignore_ascii_case(key));
        self.headers.push(header(key, value));
    }

    /// `name=value;type=text/plain`, `name=@file;filename=x`, `name=<file`.
    fn field(&mut self, text: &str, notes: &mut Notes) {
        let (key, rest) = text.split_once('=').unwrap_or((text, ""));
        let mut field = ApiFormField {
            key: key.into(),
            enabled: true,
            ..ApiFormField::default()
        };
        let mut pieces = split_quoted(rest).into_iter();
        let content = pieces.next().unwrap_or_default();
        for piece in pieces {
            match piece.trim().split_once('=') {
                Some(("type", kind)) => field.content_type = Some(kind.to_owned()),
                // With a file, the name goes with the file chosen again.
                Some(("filename", _)) => {}
                Some((name @ ("headers" | "encoder"), _)) => {
                    notes.skipped(ApiNoteCode::UnsupportedField, format!("--form {name}"));
                }
                // Not an attribute: the text has a `;`.
                _ => {}
            }
        }
        if content.starts_with(['@', '<']) {
            field.file = content.starts_with('@');
            notes.info(ApiNoteCode::LocalFile, key);
        } else {
            let known = |p: &str| {
                ["type=", "filename=", "headers=", "encoder="]
                    .iter()
                    .any(|a| p.trim_start().starts_with(a))
            };
            let all = split_quoted(rest);
            let own = all
                .iter()
                .position(|p| known(p))
                .unwrap_or(all.len())
                .max(1);
            field.value = all[..own.min(all.len())].join(";");
        }
        self.form.push(field);
    }

    fn finish(mut self, notes: &mut Notes) -> Result<ApiRequest> {
        if self.urls.is_empty() {
            return Err(Error::invalid("the command has no address"));
        }
        if self.urls.len() > 1 {
            notes.skipped(ApiNoteCode::UnsupportedRequest, "more than one address");
        }
        let mut address = self.urls.swap_remove(0).trim().to_owned();
        if !address.contains("://") && !address.starts_with("{{") {
            // The default of cURL.
            address = format!("http://{address}");
        }
        let has_body = !self.data.is_empty() || self.data_file || !self.form.is_empty();
        let method = match self.method.take().filter(|m| !m.trim().is_empty()) {
            Some(method) => method.trim().to_owned(),
            None if self.head => "HEAD".into(),
            None if self.get => "GET".into(),
            None if self.upload => "PUT".into(),
            None if has_body => "POST".into(),
            None => "GET".into(),
        };
        let mut auth = self.auth(notes);
        take_user(&mut address, &mut auth);
        let (url, query) = split_url(&address);
        let mut query = query.map(parse_query).unwrap_or_default();
        if self.get {
            for piece in std::mem::take(&mut self.data) {
                query.extend(parse_query(&piece));
            }
        }
        query.append(&mut self.query);
        if !self.cookies.is_empty() {
            let cookies = self.cookies.join("; ");
            self.headers.push(header("Cookie", &cookies));
        }
        let body = self.body();
        self.bearer_header(&mut auth);
        notes.plain_secrets(&self.headers);
        notes.plain_secrets(&query);
        notes.plain_secrets(&body.url_encoded);
        Ok(ApiRequest {
            name: name_of(url),
            method,
            url: url.to_owned(),
            query,
            headers: self.headers,
            body,
            auth,
            settings: self.settings,
            ..ApiRequest::default()
        })
    }

    fn auth(&mut self, notes: &mut Notes) -> ApiAuth {
        // Without any, the request must not take that of the collection it goes to.
        let mut auth = ApiAuth {
            kind: ApiAuthKind::None,
            ..ApiAuth::default()
        };
        let mut put = |key: &str, value: &str| {
            auth.params.insert(key.into(), ApiValue::plain(value));
        };
        if let Some(token) = &self.bearer {
            put("token", token);
            auth.kind = ApiAuthKind::Bearer;
            return auth;
        }
        let Some(user) = &self.user else {
            if self.aws.is_some() || self.scheme.is_some() {
                notes.lossy(ApiNoteCode::UnsupportedAuth, "--user");
            }
            return auth;
        };
        let (name, password) = user.split_once(':').unwrap_or((user, ""));
        if let Some(aws) = &self.aws {
            // provider1:provider2:region:service
            let mut fields = aws.split(':').skip(2);
            put("accessKey", name);
            put("secretKey", password);
            put("region", fields.next().unwrap_or_default());
            put("service", fields.next().unwrap_or_default());
            auth.kind = ApiAuthKind::AwsV4;
            return auth;
        }
        put("username", name);
        put("password", password);
        auth.kind = self.scheme.unwrap_or(ApiAuthKind::Basic);
        auth
    }

    /// `Authorization: Bearer x` becomes the authentication, so that the token goes to the vault.
    fn bearer_header(&mut self, auth: &mut ApiAuth) {
        if auth.kind != ApiAuthKind::None {
            return;
        }
        let token = |h: &ApiParam| {
            let (scheme, token) = h.value.split_once(' ')?;
            let token = token.trim();
            let bearer = h.key.eq_ignore_ascii_case("authorization")
                && scheme.eq_ignore_ascii_case("bearer")
                && !token.is_empty()
                && !token.contains(' ');
            bearer.then(|| token.to_owned())
        };
        let found = self
            .headers
            .iter()
            .enumerate()
            .find_map(|(i, h)| Some((i, token(h)?)));
        if let Some((at, token)) = found {
            self.headers.remove(at);
            auth.kind = ApiAuthKind::Bearer;
            auth.params.insert("token".into(), ApiValue::plain(token));
        }
    }

    fn content_type(&self) -> Option<String> {
        self.headers
            .iter()
            .find(|h| h.key.eq_ignore_ascii_case("content-type"))
            .map(|h| h.value.clone())
    }

    fn remove_content_type(&mut self) {
        self.headers
            .retain(|h| !h.key.eq_ignore_ascii_case("content-type"));
    }

    fn body(&mut self) -> ApiBody {
        let mut body = ApiBody::default();
        if !self.form.is_empty() {
            body.mode = ApiBodyMode::FormData;
            body.form = std::mem::take(&mut self.form);
            return body;
        }
        if self.json {
            for (key, value) in [
                ("Content-Type", "application/json"),
                ("Accept", "application/json"),
            ] {
                if !self.headers.iter().any(|h| h.key.eq_ignore_ascii_case(key)) {
                    self.headers.push(header(key, value));
                }
            }
        }
        if self.data_file && self.data.is_empty() {
            body.mode = ApiBodyMode::File;
            return body;
        }
        if self.data.is_empty() {
            return body;
        }
        let text = self.data.join("&");
        const FORM: &str = "application/x-www-form-urlencoded";
        let given = self.content_type();
        let kind = given.as_deref().unwrap_or(FORM).to_owned();
        if kind.eq_ignore_ascii_case(FORM)
            && let Some(fields) = decode_form(&text)
        {
            self.remove_content_type();
            body.mode = ApiBodyMode::UrlEncoded;
            body.url_encoded = fields;
            return body;
        }
        if let Some(form) = decode_multipart(&kind, &text) {
            self.remove_content_type();
            body.mode = ApiBodyMode::FormData;
            body.form = form;
            return body;
        }
        if given.is_none() {
            self.headers.push(header("Content-Type", FORM));
        }
        body.mode = ApiBodyMode::Raw;
        body.language = match language_of(&kind) {
            ApiLanguage::Text => guess_language(&text),
            language => language,
        };
        body.raw = text;
        body
    }
}

/// `http://user:password@host` is an authentication, not part of the address.
fn take_user(address: &mut String, auth: &mut ApiAuth) {
    let Some(start) = address.find("://").map(|at| at + 3) else {
        return;
    };
    let end = address[start..]
        .find(['/', '?', '#'])
        .map_or(address.len(), |e| start + e);
    let Some(at) = address[start..end].rfind('@') else {
        return;
    };
    let user = address[start..start + at].to_owned();
    address.replace_range(start..=start + at, "");
    if auth.kind == ApiAuthKind::None {
        let (name, password) = user.split_once(':').unwrap_or((&user, ""));
        auth.kind = ApiAuthKind::Basic;
        for (key, value) in [("username", name), ("password", password)] {
            let value = percent_decode(value, false).unwrap_or_else(|| value.to_owned());
            auth.params.insert(key.into(), ApiValue::plain(value));
        }
    }
}

/// Address without the scheme, short.
fn name_of(url: &str) -> String {
    let name = url.split_once("://").map_or(url, |u| u.1);
    shorten(name.trim_end_matches('/'), 80)
}

/// Pieces between `;`, with quotes around the ones that have it inside.
fn split_quoted(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = text.chars();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        let last = out.len() - 1;
        match c {
            '"' if quoted
                || out[last].is_empty()
                || matches!(out[last].as_str(), "@" | "<" | "filename=" | "type=") =>
            {
                quoted = !quoted;
            }
            '\\' if quoted => out[last].extend(chars.next()),
            ';' if !quoted => out.push(String::new()),
            c => out[last].push(c),
        }
    }
    out
}

/// The forms of `--data-urlencode`. `None` for a file.
fn urlencoded(text: &str) -> Option<String> {
    let equals = text.find('=');
    let at = text.find('@');
    if at.is_some_and(|at| equals.is_none_or(|e| at < e)) {
        return None;
    }
    Some(match text.split_once('=') {
        Some(("", value)) => percent_encode(value),
        Some((name, value)) => format!("{name}={}", percent_encode(value)),
        None => percent_encode(text),
    })
}

/// Everything but the unreserved characters. Variables stay as they are.
pub(crate) fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("{{")
            && let Some(end) = rest.find("}}")
        {
            out.push_str(&rest[..end + 2]);
            rest = &rest[end + 2..];
            continue;
        }
        let (now, after) = rest.split_at(c.len_utf8());
        rest = after;
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~') {
            out.push(c);
        } else {
            out.extend(now.bytes().map(|b| format!("%{b:02X}")));
        }
    }
    out
}

/// `None` when it is not valid or not text.
fn percent_decode(text: &str, plus: bool) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b'%' => {
                let digit = |b: Option<u8>| char::from(b?).to_digit(16);
                let (high, low) = (digit(bytes.next())?, digit(bytes.next())?);
                out.push((high * 16 + low) as u8);
            }
            b'+' if plus => out.push(b' '),
            b => out.push(b),
        }
    }
    String::from_utf8(out).ok()
}

/// Fields of a form, decoded. `None` when the text is something else, which has to go as it is.
fn decode_form(text: &str) -> Option<Vec<ApiParam>> {
    if text.trim_start().starts_with(['{', '[', '<', '"']) && !text.starts_with("{{") {
        return None;
    }
    text.split('&')
        .map(|pair| {
            let (key, value) = pair.split_once('=')?;
            Some(header(
                &percent_decode(key, true)?,
                &percent_decode(value, true)?,
            ))
        })
        .collect()
}

/// Browsers copy a form with files as the text that was sent.
fn decode_multipart(kind: &str, text: &str) -> Option<Vec<ApiFormField>> {
    if !kind.to_ascii_lowercase().starts_with("multipart/form-data") {
        return None;
    }
    let boundary = kind
        .split(';')
        .find_map(|p| p.trim().strip_prefix("boundary="))?;
    let boundary = boundary.trim_matches('"');
    let text = text.replace("\r\n", "\n");
    let mut out = Vec::new();
    for part in text.split(&format!("--{boundary}")).skip(1) {
        if part.starts_with("--") {
            return Some(out);
        }
        let (head, content) = part.strip_prefix('\n')?.split_once("\n\n")?;
        let mut field = ApiFormField {
            enabled: true,
            ..ApiFormField::default()
        };
        for line in head.lines() {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("content-type") {
                field.content_type = Some(value.trim().into());
            } else if name.eq_ignore_ascii_case("content-disposition") {
                for piece in split_disposition(value) {
                    match piece {
                        ("name", v) => field.key = v,
                        ("filename", _) => field.file = true,
                        _ => {}
                    }
                }
            }
        }
        if !field.file {
            field.value = content.strip_suffix('\n').unwrap_or(content).into();
        }
        out.push(field);
    }
    None
}

fn split_disposition(value: &str) -> Vec<(&str, String)> {
    value
        .split("; ")
        .filter_map(|p| p.trim().split_once('='))
        .map(|(k, v)| (k, v.trim_matches('"').replace("%22", "\"")))
        .collect()
}
