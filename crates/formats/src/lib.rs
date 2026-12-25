//! Reads and writes the files of other API clients. No network and no vault: secrets come and go in
//! `ApiValue::value`, and the caller decides what to do with them.
use hostdeck_core::Result;
use hostdeck_core::api::{
    ApiCollection, ApiConversionNote, ApiEnvironment, ApiExample, ApiFolder, ApiFormat, ApiRequest,
    ApiSpec,
};
use std::path::PathBuf;

// Available to the other crates: `codegen`, `curl` and `postman::v3` are used on their own.
mod assemble;
pub mod codegen;
pub mod common;
pub mod curl;
pub mod detect;
mod environment;
mod fill;
pub mod har;
pub mod httpfile;
pub mod insomnia;
pub mod openapi;
pub mod opencollection;
pub mod postman;
pub mod schema_check;
pub mod yaml;

use detect::{FolderKind, Source};

/// A collection with everything in it. Ids are new, unique within the document, and `sort` follows
/// the order of the file.
#[derive(Debug, Clone, Default)]
pub struct Document {
    pub format: ApiFormat,
    /// `None` in a file that only has environments.
    pub collection: Option<ApiCollection>,
    pub folders: Vec<ApiFolder>,
    pub requests: Vec<ApiRequest>,
    pub examples: Vec<ApiExample>,
    pub environments: Vec<ApiEnvironment>,
    pub spec: Option<ApiSpec>,
    pub notes: Vec<ApiConversionNote>,
}

#[derive(Debug, Clone, Default)]
pub struct ReadOptions {
    pub group_by_path: bool,
    /// Follows `$ref`s to other files, only inside the folder of the document.
    pub external_refs: bool,
}

#[derive(Debug, Clone, Default)]
pub struct WriteOptions {
    /// Writes the values of secrets. Otherwise they go out empty, with a note.
    pub secrets: bool,
    pub examples: bool,
}

/// Relative path, always with `/`.
#[derive(Debug, Clone)]
pub struct OutFile {
    pub path: String,
    pub data: Vec<u8>,
}

/// Input already in memory, or a path.
#[derive(Debug, Clone)]
pub enum Input {
    Path(PathBuf),
    /// `name` helps to recognise it and may be empty.
    Text {
        name: String,
        text: String,
    },
}

/// Largest file accepted.
pub const MAX_FILE: u64 = 64 << 20;
/// Larger example bodies are cut, with a note.
pub const MAX_EXAMPLE: usize = 2 << 20;

/// Recognises the input by its content and reads it. A folder without a format of its own gives
/// what is in each of its files.
pub fn read(input: &Input, options: &ReadOptions) -> Result<Vec<Document>> {
    if let Input::Path(path) = input
        && std::fs::metadata(path)?.is_dir()
    {
        return match detect::folder_kind(path) {
            FolderKind::Postman3 => postman::v3::read_folder(path),
            FolderKind::Loose => read_loose(path, options),
            kind @ (FolderKind::Bruno | FolderKind::OpenCollection) => {
                opencollection::read_folder(path, kind)
            }
        };
    }
    read_source(Source::open(input)?, options)
}

fn read_source(mut source: Source, options: &ReadOptions) -> Result<Vec<Document>> {
    let format = source.recognise()?;
    match format {
        ApiFormat::Postman20
        | ApiFormat::Postman21
        | ApiFormat::PostmanEnvironment
        | ApiFormat::PostmanGlobals => postman::read(&source, format),
        ApiFormat::Postman3 => postman::v3::read_document(&source),
        ApiFormat::Curl => curl::read(&source),
        ApiFormat::Openapi30
        | ApiFormat::Openapi31
        | ApiFormat::Openapi32
        | ApiFormat::Swagger20 => openapi::read(&source, options),
        ApiFormat::Har => har::read(&source),
        ApiFormat::HttpFile => httpfile::read(&source),
        ApiFormat::Insomnia4 | ApiFormat::Insomnia5 => insomnia::read(&source),
        ApiFormat::OpenCollection => opencollection::read(&source),
        ApiFormat::Bruno if source.value.is_some() => environment::read(&source, format),
        ApiFormat::Bruno => opencollection::read_bru(&source),
        ApiFormat::Hoppscotch
        | ApiFormat::ThunderClient
        | ApiFormat::HttpEnvironment
        | ApiFormat::Dotenv => environment::read(&source, format),
    }
}

/// Files that are not of a known format are left out; an error only if none is.
fn read_loose(root: &std::path::Path, options: &ReadOptions) -> Result<Vec<Document>> {
    const KNOWN: [&str; 7] = ["json", "yaml", "yml", "har", "http", "rest", "bru"];
    let files = detect::walk(root, 4, &|p| {
        KNOWN.contains(&detect::extension(&p.to_string_lossy()).as_str())
            || environment::is_dotenv(&p.file_name().unwrap_or_default().to_string_lossy())
    })?;
    let mut out = Vec::new();
    for path in files {
        match Source::open(&Input::Path(path)).and_then(|s| read_source(s, options)) {
            Ok(documents) => out.extend(documents),
            // The message has neither the path nor the content.
            Err(e) => tracing::debug!("file of the folder left out: {}", e.message),
        }
    }
    match out.is_empty() {
        true => Err(common::unsupported(
            "no file of a known format in the folder",
        )),
        false => Ok(out),
    }
}

/// Files of the document in `format`, and what could not be written.
pub fn write(
    doc: &Document,
    format: ApiFormat,
    options: &WriteOptions,
) -> Result<(Vec<OutFile>, Vec<ApiConversionNote>)> {
    match format {
        ApiFormat::Postman20
        | ApiFormat::Postman21
        | ApiFormat::PostmanEnvironment
        | ApiFormat::PostmanGlobals => postman::write(doc, format, options),
        ApiFormat::Postman3 => postman::v3::write_document(doc, options),
        ApiFormat::Openapi31 => openapi::write(doc, options),
        ApiFormat::Har => har::write(doc, options),
        ApiFormat::HttpFile => httpfile::write(doc, options),
        ApiFormat::OpenCollection => opencollection::write(doc, options),
        _ => Err(common::unsupported("this format cannot be written")),
    }
}
