//! Collection v3: a folder of YAML, one file per request.
//!
//! ```text
//! Shop API/.resources/definition.yaml                          collection
//! Shop API/Login.request.yaml                                  request
//! Shop API/Orders/.resources/definition.yaml                   folder
//! Shop API/Orders/.resources/List.resources/examples/OK.example.yaml
//! environments/Local.environment.yaml                          next to the collections
//! ```
//!
//! [`scan`] and the `write_*` functions are for a collection linked to a folder, where each file is
//! edited on its own; [`read_folder`] and [`write_document`] import and export everything at once.
//!
//! A secret never goes to a file. A variable has `secret: true` and no value, as Postman does it. An
//! authentication parameter has [`secret_reference`], which is how Postman refers to its own vault:
//! it opens the file without complaints and asks for the value.
use super::patch::{self, Differ};
use crate::common::*;
use crate::detect::{Source, extension};
use crate::{Document, OutFile, WriteOptions};
use portopus_core::api::*;
use portopus_core::{Error, Result};
use serde_json::{Map, Value, json};
use std::path::Path;

mod export;
mod read;
mod tree;
mod write;

pub use super::names::Names;
pub use export::write_document;
pub use tree::{Scan, scan, scan_environments};
pub use write::{
    Existing, write_collection, write_environment, write_example, write_folder, write_request,
};

/// `sort` of the items whose file has no `order`, from here on: they go last, by name.
pub const UNORDERED: f64 = 1e17;

const EXTRA: &str = "postman3";
const DEFINITION: &str = ".resources/definition.yaml";
const REQUEST: &str = ".request.yaml";
const EXAMPLE: &str = ".example.yaml";
const ENVIRONMENT: &str = ".environment.yaml";
const GLOBALS: &str = ".globals.yaml";

// ---------------------------------------------------------------------------------------------
// Paths, always relative to the root and with `/`
// ---------------------------------------------------------------------------------------------

fn join(folder: &str, name: &str) -> String {
    match folder.is_empty() {
        true => name.to_owned(),
        false => format!("{folder}/{name}"),
    }
}

/// `taken` has the names of the requests already in the folder.
pub fn request_path(folder: &str, name: &str, taken: &mut Names) -> String {
    join(folder, &format!("{}{REQUEST}", taken.unique(name)))
}

/// `taken` has the names of the folders already in the folder.
pub fn folder_path(folder: &str, name: &str, taken: &mut Names) -> String {
    join(folder, &taken.unique(name))
}

/// File with the name, authentication and scripts of a folder; "" is the collection.
pub fn definition_path(folder: &str) -> String {
    join(folder, DEFINITION)
}

/// Folder with what belongs to a request. It goes along when the request is moved or renamed.
pub fn resources_path(request: &str) -> String {
    let (folder, file) = request.rsplit_once('/').unwrap_or(("", request));
    join(folder, &format!(".resources/{}.resources", stem(file)))
}

pub fn example_path(request: &str, name: &str, taken: &mut Names) -> String {
    let folder = resources_path(request);
    format!("{folder}/examples/{}{EXAMPLE}", taken.unique(name))
}

pub fn environment_path(folder: &str, name: &str, global: bool, taken: &mut Names) -> String {
    let suffix = if global { GLOBALS } else { ENVIRONMENT };
    join(folder, &format!("{}{suffix}", taken.unique(name)))
}

/// "Login" of "Auth/Login.request.yaml".
pub fn stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    [REQUEST, EXAMPLE, ENVIRONMENT, GLOBALS]
        .iter()
        .find_map(|suffix| {
            let short = suffix.strip_suffix(".yaml").unwrap_or(suffix);
            strip_end(file, suffix).or_else(|| strip_end(file, &format!("{short}.yml")))
        })
        .unwrap_or(file)
}

fn strip_end<'a>(text: &'a str, end: &str) -> Option<&'a str> {
    let at = text.len().checked_sub(end.len())?;
    let same = text.get(at..)?.eq_ignore_ascii_case(end);
    (same && at > 0).then(|| &text[..at])
}

fn is_file_of(name: &str, suffix: &str) -> bool {
    let short = suffix.strip_suffix(".yaml").unwrap_or(suffix);
    strip_end(name, suffix).is_some() || strip_end(name, &format!("{short}.yml")).is_some()
}

/// Identifies the content of a file, to notice a change.
pub fn revision(text: &str) -> String {
    patch::fingerprint(&Value::from(text))
}

// ---------------------------------------------------------------------------------------------
// Secrets
// ---------------------------------------------------------------------------------------------

/// Written in the place of a secret. The prefix tells ours from a `{{vault:…}}` the user typed.
pub fn secret_reference(name: &str) -> String {
    format!("{{{{vault:{PREFIX}{name}}}}}")
}
const PREFIX: &str = "portopus-";
/// Prefix in the files written before the app was renamed.
const OLD_PREFIX: &str = "hostdeck-";

/// Name in a reference made by [`secret_reference`].
pub fn referenced_secret(value: &str) -> Option<&str> {
    let name = value.trim().strip_prefix("{{vault:")?;
    name.strip_prefix(PREFIX)
        .or_else(|| name.strip_prefix(OLD_PREFIX))?
        .strip_suffix("}}")
        .filter(|name| !name.is_empty())
}

// ---------------------------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------------------------

/// What each `$kind` of request is here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Http,
    Graphql,
    WebSocket,
    Grpc,
}

impl Kind {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "http-request" | "" => Self::Http,
            "graphql-request" => Self::Graphql,
            "websocket-request" => Self::WebSocket,
            "grpc-request" => Self::Grpc,
            _ => return None,
        })
    }
    fn name(self) -> &'static str {
        match self {
            Self::Http => "http-request",
            Self::Graphql => "graphql-request",
            Self::WebSocket => "websocket-request",
            Self::Grpc => "grpc-request",
        }
    }
    /// The one of the file is kept while it can hold the request.
    fn of(request: &ApiRequest, before: Option<Self>) -> Self {
        match request.kind {
            ApiRequestKind::WebSocket => Self::WebSocket,
            ApiRequestKind::Grpc => Self::Grpc,
            ApiRequestKind::Http
                if before == Some(Self::Graphql) && request.body.mode == ApiBodyMode::Graphql =>
            {
                Self::Graphql
            }
            ApiRequestKind::Http => Self::Http,
        }
    }
}

/// A folder that is a collection.
fn is_collection(folder: &Path) -> bool {
    if ["yaml", "yml"].iter().any(|e| {
        folder
            .join(".resources/definition")
            .with_extension(e)
            .is_file()
    }) {
        return true;
    }
    names_in(folder).iter().any(|n| is_file_of(n, REQUEST))
}

fn names_in(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut out: Vec<String> = entries
        .take(MAX_FILES)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

fn has_environments(folder: &Path) -> bool {
    let mine = |n: &String| is_file_of(n, ENVIRONMENT) || is_file_of(n, GLOBALS);
    names_in(folder).iter().any(mine)
}

/// Collections and folders of environments up to four levels down: a collection, the `postman`
/// folder of a repository or the repository itself.
fn find(root: &Path) -> (Vec<std::path::PathBuf>, Vec<std::path::PathBuf>) {
    let (mut collections, mut environments) = (Vec::new(), Vec::new());
    let mut pending = vec![(root.to_path_buf(), 0)];
    let mut seen = 0;
    while let Some((folder, depth)) = pending.pop() {
        seen += 1;
        if seen > MAX_FILES {
            break;
        }
        if has_environments(&folder) {
            environments.push(folder.clone());
        }
        if is_collection(&folder) {
            collections.push(folder);
            continue;
        }
        if depth == 4 {
            continue;
        }
        for name in names_in(&folder) {
            let path = folder.join(&name);
            // `symlink_metadata` does not follow links.
            let real = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
            if real && !crate::detect::is_hidden(&name) && name != "target" {
                pending.push((path, depth + 1));
            }
        }
    }
    collections.sort();
    environments.sort();
    (collections, environments)
}

pub fn is_root(root: &Path) -> bool {
    let (collections, environments) = find(root);
    !collections.is_empty() || !environments.is_empty()
}

pub fn read_folder(root: &Path) -> Result<Vec<Document>> {
    let (collections, environments) = find(root);
    let mut out = Vec::new();
    for path in collections {
        out.push(tree::import(&path)?);
    }
    let mut doc = Document {
        format: ApiFormat::Postman3,
        ..Document::default()
    };
    for path in environments {
        let (entries, problems) = tree::environments(&path, true)?;
        doc.environments.extend(entries.into_iter().map(|e| e.1));
        doc.notes
            .extend(problems.into_iter().map(tree::problem_note));
    }
    for (i, env) in doc.environments.iter_mut().enumerate() {
        env.sort = sort_at(i);
    }
    if !doc.environments.is_empty() || !doc.notes.is_empty() {
        out.push(doc);
    }
    Ok(out)
}

/// One file of the format, or a whole collection in one, which is how its schema describes it.
pub fn read_document(source: &Source) -> Result<Vec<Document>> {
    let map = source
        .value
        .as_ref()
        .and_then(Value::as_object)
        .ok_or_else(|| Error::invalid("the file is not an object"))?;
    let file = match extension(&source.name).as_str() {
        "json" => source.name.trim_end_matches(".json"),
        _ => stem(&source.name),
    };
    let mut reader = read::Reader::import();
    let kind = str_field(map, "$kind");
    let id = new_id();
    let mut doc = Document {
        format: ApiFormat::Postman3,
        ..Document::default()
    };
    let collection = match kind {
        "collection" => {
            let mut collection = reader.collection(map, file);
            collection.id = id.clone();
            reader.items(map.get("items"), &id, None, 0, &mut doc)?;
            collection
        }
        "http-example" => {
            return Err(unsupported(
                "an example is not imported without its request",
            ));
        }
        _ => {
            let item = json!([map]);
            reader.items(Some(&item), &id, None, 0, &mut doc)?;
            if doc.requests.is_empty() {
                return Err(unsupported("this kind of request is not supported"));
            }
            ApiCollection {
                id,
                name: doc.requests[0].name.clone(),
                ..ApiCollection::default()
            }
        }
    };
    doc.collection = Some(collection);
    doc.notes = reader.notes.into_list();
    Ok(vec![doc])
}

/// Difference between what we write and the file, for `extra`.
fn residue(notes: &mut Notes, kind: Option<Kind>, ours: &Value, theirs: &Value) -> ApiExtra {
    let mut differ = Differ::default();
    let mut kept = Map::new();
    if let Some(patch) = patch::diff(&mut differ, ours, theirs) {
        kept.insert("patch".into(), patch);
    }
    for name in differ.secrets {
        notes.lossy(ApiNoteCode::SecretLeftOut, name);
    }
    if let Some(Kind::Graphql) = kind {
        kept.insert("kind".into(), Kind::Graphql.name().into());
    }
    let mut extra = ApiExtra::new();
    keep(&mut extra, EXTRA, kept);
    extra
}

/// The patch of `extra` over what we write.
fn restored(ours: Value, extra: &ApiExtra) -> Value {
    match extra.get(EXTRA).and_then(|e| e.get("patch")) {
        Some(patch) => patch::apply(ours, patch),
        None => ours,
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    #[test]
    fn reads_what_was_written_before_the_rename() {
        assert_eq!(referenced_secret(&secret_reference("a")), Some("a"));
        assert_eq!(referenced_secret("{{vault:hostdeck-a}}"), Some("a"));
        assert_eq!(referenced_secret("{{vault:other-a}}"), None);
    }
}
