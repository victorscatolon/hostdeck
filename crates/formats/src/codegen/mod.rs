//! "Copy as code": the request, already resolved, in several languages.
use crate::common::unsupported;
use portopus_core::api::ApiCodeTarget;
use portopus_core::{Error, Result};
use std::fmt::Write;

mod compiled;
mod quote;
mod script;
mod shell;

/// Without `Debug`: it may hold secrets. Everything is final: no variables, authentication already in the headers or in the address.
#[derive(Clone, Default)]
pub struct CodeRequest {
    /// Empty is GET.
    pub method: String,
    /// With the query.
    pub url: String,
    /// In order, repeated names included.
    pub headers: Vec<(String, String)>,
    pub body: CodeBody,
}

#[derive(Clone, Default)]
pub enum CodeBody {
    #[default]
    None,
    Text(String),
    /// Not encoded.
    UrlEncoded(Vec<(String, String)>),
    Multipart(Vec<CodePart>),
    /// Path of the file sent as the body.
    File(String),
}

#[derive(Clone, Default)]
pub struct CodePart {
    pub name: String,
    pub content_type: Option<String>,
    pub content: CodePartContent,
}

#[derive(Clone)]
pub enum CodePartContent {
    Text(String),
    /// Path. The name sent is that of the file.
    File(String),
}

impl Default for CodePartContent {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

type Generator = fn(&CodeRequest) -> Result<String>;

/// Id, name, language of the highlighting, generator.
const TARGETS: &[(&str, &str, &str, Generator)] = &[
    ("curl", "cURL (bash)", "shell", shell::curl_bash),
    ("curl-cmd", "cURL (Windows cmd)", "shell", shell::curl_cmd),
    ("powershell", "PowerShell", "powershell", shell::powershell),
    ("wget", "wget", "shell", shell::wget),
    ("httpie", "HTTPie", "shell", shell::httpie),
    ("http", "HTTP", "http", shell::http),
    (
        "javascript-fetch",
        "JavaScript (fetch)",
        "javascript",
        script::fetch,
    ),
    (
        "javascript-axios",
        "JavaScript (axios)",
        "javascript",
        script::axios,
    ),
    ("node", "Node.js (http)", "javascript", script::node),
    (
        "python-requests",
        "Python (requests)",
        "python",
        script::requests,
    ),
    ("python-httpx", "Python (httpx)", "python", script::httpx),
    ("go", "Go (net/http)", "go", compiled::go),
    ("rust", "Rust (reqwest)", "rust", compiled::rust),
    ("php-curl", "PHP (cURL)", "php", script::php_curl),
    ("php-guzzle", "PHP (Guzzle)", "php", script::guzzle),
    ("csharp", "C# (HttpClient)", "csharp", compiled::csharp),
    ("java", "Java (HttpClient)", "java", compiled::java),
    ("kotlin", "Kotlin (OkHttp)", "kotlin", compiled::kotlin),
    ("ruby", "Ruby (Net::HTTP)", "ruby", script::ruby),
    ("swift", "Swift (URLSession)", "swift", compiled::swift),
    ("dart", "Dart (http)", "dart", compiled::dart),
];

pub fn targets() -> Vec<ApiCodeTarget> {
    TARGETS
        .iter()
        .map(|(id, name, language, _)| ApiCodeTarget {
            id: (*id).into(),
            name: (*name).into(),
            language: (*language).into(),
        })
        .collect()
}

pub fn generate(target: &str, request: &CodeRequest) -> Result<String> {
    let found = TARGETS.iter().find(|t| t.0 == target);
    let generator = found.ok_or_else(|| unsupported("unknown language"))?.3;
    generator(&prepare(request)?)
}

const FORM: &str = "application/x-www-form-urlencoded";

/// The request in a form that every language can send, or an error if none could.
fn prepare(request: &CodeRequest) -> Result<CodeRequest> {
    let token = |text: &str| {
        !text.is_empty()
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
    };
    let method = match request.method.trim() {
        "" => "GET",
        method => method,
    };
    if !token(method) {
        return Err(Error::invalid("the method is not valid"));
    }
    let mut headers = Vec::new();
    for (name, value) in &request.headers {
        if !token(name) || value.contains(['\r', '\n', '\0']) {
            return Err(Error::invalid("a header is not valid"));
        }
        // They depend on the body and on the connection, which are up to each library.
        let own = ["content-length", "transfer-encoding", "connection"];
        // The boundary is only known when sending.
        let part = matches!(request.body, CodeBody::Multipart(_)) && is(name, "content-type");
        if !part && !own.iter().any(|o| is(name, o)) {
            headers.push((name.clone(), value.trim().to_owned()));
        }
    }
    let mut texts: Vec<&String> = Vec::new();
    match &request.body {
        CodeBody::None => {}
        CodeBody::Text(text) | CodeBody::File(text) => texts.push(text),
        CodeBody::UrlEncoded(fields) => {
            texts.extend(fields.iter().flat_map(|f| [&f.0, &f.1]));
            if !headers.iter().any(|h| is(&h.0, "content-type")) {
                headers.push(("Content-Type".into(), FORM.into()));
            }
        }
        CodeBody::Multipart(parts) => {
            for part in parts {
                texts.push(&part.name);
                match &part.content {
                    CodePartContent::Text(text) | CodePartContent::File(text) => texts.push(text),
                }
                if let Some(kind) = &part.content_type
                    && kind.contains(['\r', '\n', '"'])
                {
                    return Err(Error::invalid("the type of a field is not valid"));
                }
            }
        }
    }
    // No shell can pass it, and in the other languages it is never on purpose.
    if texts.iter().any(|t| t.contains('\0')) {
        return Err(unsupported("the body has characters that are not text"));
    }
    Ok(CodeRequest {
        method: method.to_owned(),
        url: address(&request.url)?,
        headers,
        body: request.body.clone(),
    })
}

fn is(name: &str, other: &str) -> bool {
    name.eq_ignore_ascii_case(other)
}

/// With a scheme, and with what is not valid in an address percent-encoded. `{{name}}` stays, for
/// whoever reads the code to replace.
fn address(url: &str) -> Result<String> {
    let url = url.trim();
    let url = match url.split_once("://") {
        Some((scheme, _)) if !scheme.contains(['/', '?', '#']) => url.to_owned(),
        _ if url.starts_with("{{") => url.to_owned(),
        _ => {
            let host = url.split(['/', ':', '?']).next().unwrap_or_default();
            let near = host == "localhost"
                || ["127.", "10.", "192.168."]
                    .iter()
                    .any(|p| host.starts_with(p))
                || url.starts_with("[::1]");
            format!("{}://{url}", if near { "http" } else { "https" })
        }
    };
    let start = url.find("://").map_or(0, |at| at + 3);
    let host = url[start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |e| start + e);
    let bad = |c: char| c.is_control() || c.is_whitespace() || "\"'<>`\\^".contains(c);
    if url[..host].contains(bad) || host == start {
        return Err(Error::invalid("the address is not valid"));
    }
    let mut out = url[..host].to_owned();
    let mut rest = &url[host..];
    while let Some(c) = rest.chars().next() {
        let variable = rest.starts_with("{{").then(|| rest.find("}}")).flatten();
        let length = variable.map_or(c.len_utf8(), |end| end + 2);
        let (now, after) = rest.split_at(length);
        rest = after;
        let escape = rest_is_hex(now, rest);
        let plain = now.len() > 4 && variable.is_some() && !now.contains(bad)
            || c.is_ascii_alphanumeric()
            || "-._~:/?#@!$&()*+,;=".contains(c)
            || escape;
        match plain {
            true => out.push_str(now),
            false => out.extend(now.bytes().map(|b| format!("%{b:02X}"))),
        }
    }
    Ok(out)
}

/// `%` at the start of an escape, and not one that somebody typed.
fn rest_is_hex(now: &str, rest: &str) -> bool {
    let hex = rest.as_bytes().get(..2);
    now == "%" && hex.is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit))
}

impl CodeRequest {
    fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|h| is(&h.0, name));
        found.map(|h| h.1.as_str())
    }

    /// One value per name, for the languages where headers are a dictionary.
    fn joined_headers(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for (name, value) in &self.headers {
            match out.iter_mut().find(|h| is(&h.0, name)) {
                Some(found) => {
                    let separator = if is(name, "cookie") { "; " } else { ", " };
                    found.1 = format!("{}{separator}{value}", found.1);
                }
                None => out.push((name.clone(), value.clone())),
            }
        }
        out
    }

    /// Of a body that is a text, encoded if it is a form.
    fn text(&self) -> Option<String> {
        match &self.body {
            CodeBody::Text(text) => Some(text.clone()),
            CodeBody::UrlEncoded(fields) => {
                let pair = |f: &(String, String)| format!("{}={}", encode(&f.0), encode(&f.1));
                Some(fields.iter().map(pair).collect::<Vec<_>>().join("&"))
            }
            _ => None,
        }
    }
}

/// Of a form. Everything is resolved, so `{{x}}` is text here.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte.into());
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Name of the file at the end of a path of any system.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Lines with the same indentation.
fn indented(lines: impl IntoIterator<Item = String>, by: usize) -> String {
    let pad = " ".repeat(by);
    lines.into_iter().map(|l| format!("{pad}{l}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (given, expected) in [
            (
                "https://x.y/a b?q=\"é\"&c=%20",
                "https://x.y/a%20b?q=%22%C3%A9%22&c=%20",
            ),
            ("localhost:3000/a", "http://localhost:3000/a"),
            ("example.com", "https://example.com"),
            ("http://x/%PATH%?a=50%", "http://x/%25PATH%25?a=50%25"),
            ("{{base}}/a/{{id}}", "{{base}}/a/{{id}}"),
            (
                "https://x/{a}{{\"}}'",
                "https://x/%7Ba%7D%7B%7B%22%7D%7D%27",
            ),
            ("http://[::1]:80/", "http://[::1]:80/"),
        ] {
            assert_eq!(address(given).unwrap(), expected);
        }
        for bad in ["https://a b/", "https://", "https://x\"y/", "http://a\n/"] {
            assert!(address(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn hostile_headers_and_methods_are_refused() {
        let with = |method: &str, header: (&str, &str)| CodeRequest {
            method: method.into(),
            url: "https://x".into(),
            headers: vec![(header.0.into(), header.1.into())],
            body: CodeBody::None,
        };
        for target in targets() {
            for request in [
                with("GET x", ("a", "b")),
                with("GET", ("a b", "c")),
                with("GET", ("a", "b\r\nc: d")),
            ] {
                assert!(generate(&target.id, &request).is_err(), "{}", target.id);
            }
            assert!(
                generate(&target.id, &with("", ("a", "b")))
                    .unwrap()
                    .contains("https://x")
                    || target.id == "http"
            );
        }
        assert!(generate("cobol", &with("", ("a", "b"))).is_err());
    }
}
