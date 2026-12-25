//! What every format needs: ids, order, notes, names of languages, detection of secrets.
use hostdeck_core::api::{
    ApiConversionNote, ApiExtra, ApiLanguage, ApiNoteCode, ApiNoteLevel, ApiParam, ApiValue,
};
use hostdeck_core::{Error, ErrorCode, Result};
use serde_json::{Map, Value};

/// Nesting of folders accepted when reading.
pub const MAX_FOLDER_DEPTH: usize = 64;
/// Folders, requests and examples of one document.
pub const MAX_ITEMS: usize = 100_000;
/// Files read from one folder, and their total size.
pub const MAX_FILES: usize = 20_000;
pub const MAX_FOLDER_BYTES: u64 = 256 << 20;
const MAX_NOTES: usize = 1000;

pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// `sort` of the item at `index`.
pub fn sort_at(index: usize) -> f64 {
    index as f64 + 1.0
}

pub fn unsupported(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::Unsupported, message)
}

/// Counts what a document creates, to refuse one made only to use up memory.
#[derive(Debug, Default)]
pub struct Budget(usize);

impl Budget {
    pub fn take(&mut self) -> Result<()> {
        self.0 += 1;
        if self.0 > MAX_ITEMS {
            return Err(Error::invalid("the file has too many items"));
        }
        Ok(())
    }
}

/// Conversion notes, with the place in the tree they refer to.
#[derive(Debug, Default)]
pub struct Notes {
    path: Vec<String>,
    list: Vec<ApiConversionNote>,
}

impl Notes {
    /// Enters a folder or request; [`Self::leave`] goes back.
    pub fn enter(&mut self, name: &str) {
        self.path.push(name.to_owned());
    }
    pub fn leave(&mut self) {
        self.path.pop();
    }
    /// Repeated ones are kept once. `detail` must never have a secret.
    pub fn add(&mut self, level: ApiNoteLevel, code: ApiNoteCode, detail: impl Into<String>) {
        let note = ApiConversionNote {
            level,
            code,
            place: self.path.join(" / "),
            detail: shorten(&detail.into(), 200),
        };
        if self.list.len() < MAX_NOTES && !self.list.iter().rev().take(50).any(|n| *n == note) {
            self.list.push(note);
        }
    }
    pub fn info(&mut self, code: ApiNoteCode, detail: impl Into<String>) {
        self.add(ApiNoteLevel::Info, code, detail);
    }
    pub fn lossy(&mut self, code: ApiNoteCode, detail: impl Into<String>) {
        self.add(ApiNoteLevel::Lossy, code, detail);
    }
    pub fn skipped(&mut self, code: ApiNoteCode, detail: impl Into<String>) {
        self.add(ApiNoteLevel::Skipped, code, detail);
    }
    /// Points out headers, parameters and fields with a literal that looks like a secret.
    pub fn plain_secrets(&mut self, params: &[ApiParam]) {
        for p in params {
            if looks_like_secret(&p.key, &p.value) {
                self.info(ApiNoteCode::SecretInPlainField, p.key.clone());
            }
        }
    }
    pub fn into_list(self) -> Vec<ApiConversionNote> {
        self.list
    }
}

/// First `max` characters.
pub fn shorten(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

/// Cuts the body of an example over [`crate::MAX_EXAMPLE`], with a note.
pub fn cut_example(mut body: String, notes: &mut Notes) -> String {
    if body.len() > crate::MAX_EXAMPLE {
        let end = body.floor_char_boundary(crate::MAX_EXAMPLE);
        body.truncate(end);
        notes.lossy(ApiNoteCode::BodyTooLarge, "example");
    }
    body
}

/// Language of a body, by its media type.
pub fn language_of(content_type: &str) -> ApiLanguage {
    let kind = content_type.split(';').next().unwrap_or_default();
    let kind = kind.trim().to_ascii_lowercase();
    let subtype = kind.rsplit('/').next().unwrap_or_default();
    if kind == "text/html" || kind == "application/xhtml+xml" {
        ApiLanguage::Html
    } else if subtype.contains("json") {
        ApiLanguage::Json
    } else if subtype == "xml" || subtype.ends_with("+xml") {
        ApiLanguage::Xml
    } else if subtype.ends_with("javascript") || subtype == "ecmascript" {
        ApiLanguage::Javascript
    } else {
        ApiLanguage::Text
    }
}

/// Media type a raw body of this language is sent with; `None` for plain text.
pub fn content_type_of(language: ApiLanguage) -> Option<&'static str> {
    match language {
        ApiLanguage::Text => None,
        ApiLanguage::Json => Some("application/json"),
        ApiLanguage::Xml => Some("application/xml"),
        ApiLanguage::Html => Some("text/html"),
        ApiLanguage::Javascript => Some("application/javascript"),
    }
}

/// "json", "xml"..., the names Postman and others use.
pub fn language_name(language: ApiLanguage) -> &'static str {
    match language {
        ApiLanguage::Text => "text",
        ApiLanguage::Json => "json",
        ApiLanguage::Xml => "xml",
        ApiLanguage::Html => "html",
        ApiLanguage::Javascript => "javascript",
    }
}

pub fn language_named(name: &str) -> Option<ApiLanguage> {
    Some(match name.to_ascii_lowercase().as_str() {
        "text" | "plain" => ApiLanguage::Text,
        "json" => ApiLanguage::Json,
        "xml" => ApiLanguage::Xml,
        "html" => ApiLanguage::Html,
        "javascript" | "js" => ApiLanguage::Javascript,
        _ => return None,
    })
}

/// By the content, when there is no media type.
pub fn guess_language(body: &str) -> ApiLanguage {
    let text = body.trim();
    let pair = (text.chars().next(), text.chars().next_back());
    if matches!(pair, (Some('{'), Some('}')) | (Some('['), Some(']'))) {
        ApiLanguage::Json
    } else if text
        .get(..5)
        .is_some_and(|t| t.eq_ignore_ascii_case("<html"))
        || text
            .get(..14)
            .is_some_and(|t| t.eq_ignore_ascii_case("<!doctype html"))
    {
        ApiLanguage::Html
    } else if text.starts_with("<?xml") || (text.starts_with('<') && text.ends_with('>')) {
        ApiLanguage::Xml
    } else {
        ApiLanguage::Text
    }
}

/// The text of a scalar; JSON for the rest, `None` for null.
pub fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// Text of a field; empty when it is missing or is not a text.
pub fn str_field<'a>(map: &'a Map<String, Value>, key: &str) -> &'a str {
    map.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Puts `value` in `extra` under the id of a format, if there is something to keep.
pub fn keep(extra: &mut ApiExtra, format: &str, value: Map<String, Value>) {
    if !value.is_empty() {
        extra.insert(format.to_owned(), Value::Object(value));
    }
}

/// Entirely made of variables: `{{token}}`, `Bearer {{token}}`.
pub fn is_reference(value: &str) -> bool {
    let value = strip_scheme(value.trim());
    value.starts_with("{{") && value.ends_with("}}")
}

fn strip_scheme(value: &str) -> &str {
    match value.split_once(' ') {
        Some((scheme, rest))
            if ["bearer", "basic", "token", "apikey", "digest"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s)) =>
        {
            rest.trim()
        }
        _ => value,
    }
}

/// A name that only a secret has, whatever the way it is written: `X-Api-Key`, `client_secret`.
pub fn secret_name(name: &str) -> bool {
    let flat: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    // Names of tokens that are public or only say what kind they are.
    if [
        "tokentype",
        "tokenurl",
        "tokenname",
        "csrftokenname",
        "tokenendpoint",
        "accesstokenurl",
    ]
    .iter()
    .any(|n| flat.ends_with(n))
    {
        return false;
    }
    matches!(
        flat.as_str(),
        "authorization" | "proxyauthorization" | "cookie" | "auth" | "pwd"
    ) || [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "apikey",
        "accesskey",
        "privatekey",
        "secretkey",
        "authkey",
        "token",
        "credential",
        "credentials",
        "sessionid",
    ]
    .iter()
    .any(|n| flat.ends_with(n))
}

/// A literal that is probably a secret in a field that is not made for one. Variables are not.
pub fn looks_like_secret(name: &str, value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value.contains("{{") || is_placeholder(value) {
        return false;
    }
    if known_token(strip_scheme(value)) {
        return true;
    }
    secret_name(name) && strip_scheme(value).chars().count() >= 6
}

fn is_placeholder(value: &str) -> bool {
    let bare = strip_scheme(value);
    (bare.starts_with('<') && bare.ends_with('>'))
        || (bare.starts_with("${") && bare.ends_with('}'))
        || bare
            .chars()
            .all(|c| matches!(c, '*' | 'x' | 'X' | '.' | '-'))
        || ["string", "changeme", "example", "undefined", "bearer"]
            .iter()
            .any(|p| bare.eq_ignore_ascii_case(p))
        || bare.to_ascii_lowercase().starts_with("your")
}

/// Formats of tokens that can be told by their beginning.
fn known_token(value: &str) -> bool {
    let token = |min: usize| {
        value.len() >= min
            && value.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'=' | b'/' | b'+')
            })
    };
    let jwt = value.starts_with("eyJ") && value.matches('.').count() == 2;
    (jwt && token(40))
        || value.contains("-----BEGIN") && value.contains("PRIVATE KEY")
        || ([
            "ghp_",
            "gho_",
            "ghu_",
            "ghs_",
            "ghr_",
            "github_pat_",
            "glpat-",
            "sk-",
            "sk_live_",
            "sk_test_",
            "rk_live_",
            "xoxb-",
            "xoxp-",
            "xoxa-",
            "xapp-",
            "AKIA",
            "ASIA",
            "AIza",
            "ya29.",
            "SG.",
            "npm_",
            "pypi-",
            "dop_v1_",
            "shpat_",
            "hf_",
            "PMAK-",
        ]
        .iter()
        .any(|p| value.starts_with(p))
            && token(20))
}

/// What goes out for a secret: its value only with `WriteOptions::secrets`.
pub fn secret_out(
    value: &ApiValue,
    options: &crate::WriteOptions,
    detail: &str,
    notes: &mut Notes,
) -> String {
    let linked = value.secret_id.is_some() || value.credential.is_some();
    if options.secrets || (is_reference(&value.value) && !linked) {
        return value.value.clone();
    }
    if linked || !value.value.is_empty() {
        notes.skipped(ApiNoteCode::SecretLeftOut, detail);
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_told_from_the_rest() {
        for (name, value) in [
            ("Authorization", "Bearer abcdef123456"),
            ("X-Api-Key", "9f8e7d6c5b"),
            ("client_secret", "s3cr3t-value"),
            ("x", "ghp_0123456789abcdefghijABCDEFGHIJ"),
            (
                "data",
                "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N",
            ),
        ] {
            assert!(looks_like_secret(name, value), "{name}");
        }
        for (name, value) in [
            ("Authorization", "Bearer {{token}}"),
            ("Authorization", "<token>"),
            ("X-Api-Key", ""),
            ("Accept", "application/json"),
            ("token_type", "Bearer12345"),
            ("password", "********"),
            ("api_key", "YOUR_API_KEY"),
            ("accessTokenUrl", "https://example.com/token"),
            ("page", "sk-1"),
        ] {
            assert!(!looks_like_secret(name, value), "{name}: {value}");
        }
    }

    #[test]
    fn languages() {
        assert_eq!(
            language_of("application/problem+json; charset=utf-8"),
            ApiLanguage::Json
        );
        assert_eq!(language_of("image/svg+xml"), ApiLanguage::Xml);
        assert_eq!(language_of("text/html"), ApiLanguage::Html);
        assert_eq!(language_of("text/plain"), ApiLanguage::Text);
        assert_eq!(guess_language(" [1] "), ApiLanguage::Json);
        assert_eq!(guess_language("<!DOCTYPE HTML><p>"), ApiLanguage::Html);
        assert_eq!(guess_language("é"), ApiLanguage::Text);
    }

    #[test]
    fn notes_have_the_place() {
        let mut notes = Notes::default();
        notes.enter("Orders");
        notes.enter("Create");
        notes.info(ApiNoteCode::LocalFile, "photo");
        notes.info(ApiNoteCode::LocalFile, "photo");
        notes.leave();
        let list = notes.into_list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].place, "Orders / Create");
    }
}
