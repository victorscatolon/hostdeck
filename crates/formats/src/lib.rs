//! Reads and writes the files of other API clients. No network and no vault: secrets come and go in
//! `ApiValue::value`, and the caller decides what to do with them.
use hostdeck_core::api::{
    ApiCollection, ApiConversionNote, ApiEnvironment, ApiExample, ApiFolder, ApiFormat, ApiRequest,
    ApiSpec,
};
use std::path::PathBuf;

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
