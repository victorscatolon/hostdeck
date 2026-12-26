//! OpenCollection 1.0, in one file or a folder, and the `.bru` folders of Bruno. Everything becomes
//! the value of one bundled OpenCollection file, which is what is read and written.
use crate::Document;
use crate::common::unsupported;
use crate::detect::{FolderKind, Source};
use portopus_core::api::ApiFormat;
use portopus_core::{Error, Result};
use std::path::Path;

mod auth;
mod bru;
mod build;
mod folder;
mod from_bru;
mod write;

pub use write::{write, write_bundled};

/// Key of what has no equivalent here, in `extra`.
const EXTRA: &str = "opencollection";

pub fn read(source: &Source) -> Result<Vec<Document>> {
    let root = source
        .value
        .as_ref()
        .ok_or_else(|| Error::invalid("the file is not YAML"))?;
    Ok(vec![build::collection(
        ApiFormat::OpenCollection,
        root,
        Vec::new(),
    )?])
}

/// One `.bru` file: a request, or an environment.
pub fn read_bru(source: &Source) -> Result<Vec<Document>> {
    let name = source.name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = name.strip_suffix(".bru").unwrap_or(name);
    let file = bru::parse(&source.text);
    if file.block("vars").is_some() || file.block("vars:secret").is_some() {
        let value = from_bru::environment(&file, if name.is_empty() { "Bruno" } else { name });
        return Ok(vec![build::environment(ApiFormat::Bruno, &value)?]);
    }
    let request = from_bru::request(&file, name)
        .ok_or_else(|| unsupported("the file has no request of Bruno"))?;
    let root = serde_json::json!({
        "info": {"name": crate::assemble::text(&request["info"], "name")},
        "items": [request],
    });
    Ok(vec![build::collection(
        ApiFormat::Bruno,
        &root,
        Vec::new(),
    )?])
}

pub fn read_folder(root: &Path, kind: FolderKind) -> Result<Vec<Document>> {
    let (format, value, broken) = match kind {
        FolderKind::Bruno => {
            let (value, broken) = folder::bruno(root)?;
            (ApiFormat::Bruno, value, broken)
        }
        _ => {
            let (value, broken) = folder::open_collection(root)?;
            (ApiFormat::OpenCollection, value, broken)
        }
    };
    Ok(vec![build::collection(format, &value, broken)?])
}
