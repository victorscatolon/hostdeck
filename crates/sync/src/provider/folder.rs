use async_trait::async_trait;
use hostdeck_core::{Error, ErrorCode, Result};
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

use super::{SyncProvider, already_exists};

/// Local folder, including one kept by iCloud Drive, Syncthing and the like.
pub struct Folder {
    root: PathBuf,
}

impl Folder {
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        if !root.is_absolute() {
            return Err(Error::invalid("sync folder must be an absolute path"));
        }
        Ok(Self { root })
    }
}

#[async_trait]
impl SyncProvider for Folder {
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<()> {
        tokio::fs::create_dir_all(&self.root).await?;
        let path = self.root.join(name);
        if tokio::fs::try_exists(&path).await? {
            return Err(already_exists());
        }
        // Whoever lists never sees a half-written file; leftovers from a crash are rewritten on the
        // retry.
        let temp = self.root.join(format!(".{name}.tmp"));
        let mut file = tokio::fs::File::create(&temp).await?;
        file.write_all(&data).await?;
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(&temp, &path).await?;
        Ok(())
    }

    async fn get(&self, name: &str) -> Result<Vec<u8>> {
        Ok(tokio::fs::read(self.root.join(name)).await?)
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let mut dir = match tokio::fs::read_dir(&self.root).await {
            Ok(dir) => dir,
            // An unmounted disk must not be mistaken for an empty repository.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::new(
                    ErrorCode::NotFound,
                    "sync folder does not exist",
                ));
            }
            Err(e) => return Err(e.into()),
        };
        let mut names = Vec::new();
        while let Some(entry) = dir.next_entry().await? {
            if let Ok(name) = entry.file_name().into_string()
                && name.starts_with(prefix)
            {
                names.push(name);
            }
        }
        Ok(names)
    }

    async fn delete(&self, name: &str) -> Result<()> {
        match tokio::fs::remove_file(self.root.join(name)).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}
