//! `.http` and `.rest` files, in the dialects of the REST Client of VS Code and of JetBrains.
mod read;
mod write;

pub use read::read;
pub use write::write;

/// Environments next to the file, in the format of JetBrains.
const ENVIRONMENTS: &str = "http-client.env.json";
/// The same, for what does not go to the repository.
const PRIVATE: &str = "http-client.private.env.json";
