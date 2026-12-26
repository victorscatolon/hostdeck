use async_trait::async_trait;
use portopus_core::ssh::SshChannels;
use portopus_core::{Error, ErrorCode, Result};
use russh_sftp::client::{SftpSession, error::Error as SftpError};
use russh_sftp::protocol::{OpenFlags, StatusCode};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;

use super::{SyncProvider, already_exists};

/// Folder on an SSH server.
pub struct Sftp {
    session: SftpSession,
    root: String,
    /// Keeps the connection alive while the provider exists.
    _ssh: Arc<dyn SshChannels>,
}

fn convert(e: SftpError) -> Error {
    let code = match &e {
        SftpError::Status(s) => match s.status_code {
            StatusCode::NoSuchFile => ErrorCode::NotFound,
            StatusCode::PermissionDenied => ErrorCode::PermissionDenied,
            StatusCode::NoConnection | StatusCode::ConnectionLost => ErrorCode::Network,
            _ => ErrorCode::Io,
        },
        SftpError::Timeout => ErrorCode::Timeout,
        _ => ErrorCode::Network,
    };
    Error::new(code, "SFTP storage error")
}

impl Sftp {
    /// A relative `root` (or one with `~/`) starts from the user's home folder. It is created if
    /// missing.
    pub async fn new(ssh: Arc<dyn SshChannels>, root: &str) -> Result<Self> {
        let stream = ssh.open_subsystem("sftp").await?;
        let session = SftpSession::new(stream).await.map_err(convert)?;
        session.set_timeout(60);
        let root = root.trim();
        let root = root
            .strip_prefix("~/")
            .unwrap_or(root)
            .trim_end_matches('/');
        let mut path = String::new();
        for part in root.split('/') {
            if !path.is_empty() || root.starts_with('/') {
                path.push('/');
            }
            path.push_str(part);
            if !part.is_empty() && !session.try_exists(&*path).await.map_err(convert)? {
                session.create_dir(&*path).await.map_err(convert)?;
            }
        }
        Ok(Self {
            session,
            root: match root {
                "" | "~" => ".".into(),
                root => root.into(),
            },
            _ssh: ssh,
        })
    }

    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.root)
    }
}

#[async_trait]
impl SyncProvider for Sftp {
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<()> {
        let path = self.path(name);
        if self.session.try_exists(&*path).await.map_err(convert)? {
            return Err(already_exists());
        }
        let temp = self.path(&format!(".{name}.tmp"));
        let mut file = self
            .session
            .open_with_flags(
                &*temp,
                OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE,
            )
            .await
            .map_err(convert)?;
        file.write_all(&data).await?;
        file.close().await?;
        self.session.rename(&*temp, &*path).await.map_err(convert)
    }

    async fn get(&self, name: &str) -> Result<Vec<u8>> {
        self.session.read(self.path(name)).await.map_err(convert)
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        Ok(self
            .session
            .read_dir(&*self.root)
            .await
            .map_err(convert)?
            .map(|e| e.file_name().to_string())
            .filter(|n| n.starts_with(prefix))
            .collect())
    }

    async fn delete(&self, name: &str) -> Result<()> {
        match self.session.remove_file(self.path(name)).await {
            Ok(()) => Ok(()),
            Err(e) => match convert(e) {
                e if e.code == ErrorCode::NotFound => Ok(()),
                e => Err(e),
            },
        }
    }
}
