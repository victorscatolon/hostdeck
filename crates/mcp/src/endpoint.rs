//! How the process started by an agent finds the running app.
use hostdeck_core::Result;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;

/// In the data folder, only while the server is on.
pub const FILE: &str = "mcp.json";

/// The token is new each time the server starts, so a file left behind by a crash is useless.
#[derive(Clone, Serialize, Deserialize)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
}

impl Endpoint {
    pub fn write(&self, dir: &Path) -> Result<()> {
        let path = dir.join(FILE);
        // Created again, so that the permissions are those asked for here.
        Self::remove(dir);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(path)?
            .write_all(&serde_json::to_vec(self)?)
            .map_err(Into::into)
    }

    /// `None` when the server is off.
    pub fn read(dir: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(dir.join(FILE)).ok()?).ok()
    }

    pub fn remove(dir: &Path) {
        let _ = std::fs::remove_file(dir.join(FILE));
    }
}
