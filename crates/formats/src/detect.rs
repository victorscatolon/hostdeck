//! Recognises a file by its content; the name only breaks ties.
use crate::common::{MAX_FILES, MAX_FOLDER_BYTES, unsupported};
use crate::{Input, MAX_FILE, environment, yaml};
use portopus_core::api::ApiFormat;
use portopus_core::{Error, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// A file in memory. `value` is its content when it is JSON or YAML.
#[derive(Debug, Clone)]
pub struct Source {
    /// Name of the file, possibly empty.
    pub name: String,
    /// Only when it came from the disk: base for relative references.
    pub path: Option<PathBuf>,
    pub text: String,
    pub value: Option<Value>,
}

/// What a folder is, as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderKind {
    Postman3,
    Bruno,
    OpenCollection,
    /// Files with no relation between them.
    Loose,
}

pub fn extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((_, ext)) => ext.to_ascii_lowercase(),
        None => String::new(),
    }
}

/// Reads a file of up to [`MAX_FILE`], in UTF-8 or, with its mark, UTF-16.
pub fn read_text(path: &Path) -> Result<String> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let mut data = Vec::new();
    // The size announced may not be the real one, as in a pipe or a file still growing.
    file.take(MAX_FILE + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_FILE {
        return Err(Error::invalid("the file is too large"));
    }
    decode(data)
}

pub fn decode(data: Vec<u8>) -> Result<String> {
    let wide = |little: bool| {
        let units = data[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(move |b| match little {
                true => u16::from_le_bytes(*b),
                false => u16::from_be_bytes(*b),
            });
        char::decode_utf16(units)
            .collect::<std::result::Result<String, _>>()
            .map_err(|_| Error::invalid("the file is not text"))
    };
    match data.as_slice() {
        // What `>` writes in Windows PowerShell.
        [0xff, 0xfe, ..] => wide(true),
        [0xfe, 0xff, ..] => wide(false),
        [0xef, 0xbb, 0xbf, ..] => String::from_utf8(data[3..].to_vec())
            .map_err(|_| Error::invalid("the file is not text")),
        _ => String::from_utf8(data).map_err(|_| Error::invalid("the file is not text")),
    }
}

impl Source {
    pub fn open(input: &Input) -> Result<Self> {
        match input {
            Input::Path(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                Ok(Self::new(name, read_text(path)?).at(path.clone()))
            }
            Input::Text { name, text } => {
                if text.len() as u64 > MAX_FILE {
                    return Err(Error::invalid("the text is too large"));
                }
                Ok(Self::new(name.as_str(), text.clone()))
            }
        }
    }

    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            path: None,
            text: text.into(),
            value: None,
        }
    }

    pub fn at(mut self, path: PathBuf) -> Self {
        self.path = Some(path);
        self
    }

    /// Fills `value` when the text is JSON or YAML.
    pub fn recognise(&mut self) -> Result<ApiFormat> {
        let text = self.text.trim_start_matches('\u{feff}').trim_start();
        let ext = extension(&self.name);
        if crate::curl::looks_like(text) {
            return Ok(ApiFormat::Curl);
        }
        if ext == "bru" || looks_like_bru(text) {
            return Ok(ApiFormat::Bruno);
        }
        let json = text.starts_with(['{', '[']);
        if !json
            && (environment::is_dotenv(&self.name)
                || (self.name.is_empty() && environment::looks_like_dotenv(text)))
        {
            return Ok(ApiFormat::Dotenv);
        }
        if !json && (matches!(ext.as_str(), "http" | "rest") || looks_like_http(text)) {
            return Ok(ApiFormat::HttpFile);
        }
        // JSON is almost entirely valid YAML, but the errors of its own reader are better.
        let value = if json && !matches!(ext.as_str(), "yaml" | "yml") {
            serde_json::from_str(text).map_err(Error::from)?
        } else if json {
            serde_json::from_str(text).or_else(|_| yaml::parse(text))?
        } else {
            yaml::parse(text)?
        };
        // The files of version 3 have no other mark.
        let name = self.name.to_ascii_lowercase();
        let globals = name.ends_with(".globals.yaml") || name.ends_with(".globals.yml");
        let format = match environment::of_value(&name, &value) {
            Some(format) => format,
            None => match of_value(&value)? {
                ApiFormat::PostmanEnvironment if globals => ApiFormat::PostmanGlobals,
                format => format,
            },
        };
        self.value = Some(value);
        Ok(format)
    }
}

/// `meta {` and the methods are the blocks a `.bru` starts with.
fn looks_like_bru(text: &str) -> bool {
    let first = text.lines().next().unwrap_or_default().trim_end();
    matches!(
        first,
        "meta {" | "vars {" | "headers {" | "auth {" | "get {" | "post {" | "put {" | "delete {"
    )
}

fn looks_like_http(text: &str) -> bool {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| {
            !l.is_empty() && !l.starts_with('#') && !l.starts_with("//") && !l.starts_with('@')
        })
        .unwrap_or_default();
    let mut words = line.split_ascii_whitespace();
    let method = words.next().unwrap_or_default();
    let url = words.next().unwrap_or_default();
    let known = [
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
    known.contains(&method)
        && (url.contains("://")
            || url.starts_with("{{")
            || url.starts_with('/')
            || url.contains('.'))
}

/// `{"collection": {...}}` is how the Postman API answers; the content is what matters.
pub fn unwrap_envelope(value: &Value) -> &Value {
    if let Value::Object(map) = value
        && map.len() <= 2
    {
        for key in ["collection", "environment"] {
            if let Some(inner @ Value::Object(_)) = map.get(key) {
                return inner;
            }
        }
    }
    value
}

pub fn of_value(value: &Value) -> Result<ApiFormat> {
    let value = unwrap_envelope(value);
    let text = |key: &str| match value.get(key) {
        Some(Value::String(s)) => s.clone(),
        // `swagger: 2.0` without quotes.
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let has = |key: &str| value.get(key).is_some();

    let openapi = text("openapi");
    if !openapi.is_empty() {
        return match openapi.as_str() {
            v if v.starts_with("3.0") || v == "3" => Ok(ApiFormat::Openapi30),
            v if v.starts_with("3.1") => Ok(ApiFormat::Openapi31),
            v if v.starts_with("3.2") => Ok(ApiFormat::Openapi32),
            _ => Err(unsupported("this version of OpenAPI is not supported")),
        };
    }
    let swagger = text("swagger");
    if !swagger.is_empty() {
        return match swagger.starts_with('2') {
            true => Ok(ApiFormat::Swagger20),
            false => Err(unsupported("this version of Swagger is not supported")),
        };
    }
    if has("opencollection") {
        return Ok(ApiFormat::OpenCollection);
    }
    if has("$kind") {
        return Ok(ApiFormat::Postman3);
    }
    if let Some(info) = value.get("info") {
        let schema = info
            .get("schema")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if schema.contains("/v1.") {
            return Err(unsupported(
                "version 1 of the Postman collection is not supported",
            ));
        }
        if schema.contains("/v2.0") {
            return Ok(ApiFormat::Postman20);
        }
        if schema.contains("/v2.") || value.get("item").is_some_and(Value::is_array) {
            return Ok(ApiFormat::Postman21);
        }
    }
    if has("requests") && (has("order") || has("folders_order")) {
        return Err(unsupported(
            "version 1 of the Postman collection is not supported",
        ));
    }
    if value.pointer("/log/entries").is_some_and(Value::is_array) {
        return Ok(ApiFormat::Har);
    }
    let kind = text("type");
    if kind.contains("insomnia.rest/5") {
        return Ok(ApiFormat::Insomnia5);
    }
    if text("_type") == "export" && has("resources") {
        return match value.get("__export_format").and_then(Value::as_u64) {
            Some(4) | None => Ok(ApiFormat::Insomnia4),
            _ => Err(unsupported(
                "this version of the Insomnia export is not supported",
            )),
        };
    }
    match text("_postman_variable_scope").as_str() {
        "globals" => return Ok(ApiFormat::PostmanGlobals),
        "environment" => return Ok(ApiFormat::PostmanEnvironment),
        _ => {}
    }
    if value.get("values").is_some_and(Value::is_array) && has("name") {
        return Ok(ApiFormat::PostmanEnvironment);
    }
    Err(unsupported("the format of the file was not recognised"))
}

/// Name of a file or folder of a linked folder or of a program, which is not content.
pub fn is_hidden(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules"
}

pub fn folder_kind(root: &Path) -> FolderKind {
    let has = |name: &str| root.join(name).is_file();
    if has("opencollection.yml") || has("opencollection.yaml") {
        FolderKind::OpenCollection
    } else if has("bruno.json") {
        FolderKind::Bruno
    } else if crate::postman::v3::is_root(root) {
        FolderKind::Postman3
    } else {
        FolderKind::Loose
    }
}

/// Files under `root`, in order of name and without following links, up to the limits.
pub fn walk(root: &Path, max_depth: usize, keep: &dyn Fn(&Path) -> bool) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut total = 0u64;
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    let mut seen = 0usize;
    while let Some((folder, depth)) = pending.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            seen += 1;
            if seen > MAX_FILES * 5 || out.len() > MAX_FILES {
                return Err(Error::invalid("the folder has too many files"));
            }
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                if depth < max_depth && !is_hidden(&entry.file_name().to_string_lossy()) {
                    pending.push((path, depth + 1));
                }
            } else if kind.is_file() && keep(&path) {
                total = total.saturating_add(entry.metadata()?.len());
                if total > MAX_FOLDER_BYTES {
                    return Err(Error::invalid("the folder is too large"));
                }
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}
