use async_trait::async_trait;
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use opendal::layers::{RetryLayer, TimeoutLayer};
use opendal::{ErrorKind, OperationContext, Operator, services};
use std::time::Duration;

use super::{SyncProvider, already_exists, http};

/// S3-compatible and WebDAV, through Apache OpenDAL.
pub struct ObjectStore {
    op: Operator,
}

fn convert(e: opendal::Error) -> Error {
    let code = match e.kind() {
        ErrorKind::NotFound => ErrorCode::NotFound,
        ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
        ErrorKind::ConfigInvalid => ErrorCode::InvalidInput,
        ErrorKind::Unsupported => ErrorCode::Unsupported,
        ErrorKind::AlreadyExists | ErrorKind::ConditionNotMatch => ErrorCode::AlreadyExists,
        _ => ErrorCode::Network,
    };
    // Only the kind: the full text may carry the signed URL and the server's response.
    Error::new(code, format!("storage error: {}", e.kind()))
}

impl ObjectStore {
    pub fn s3(
        endpoint: Option<&str>,
        region: &str,
        bucket: &str,
        prefix: &str,
        access_key_id: &str,
        secret_access_key: &Secret,
    ) -> Result<Self> {
        let region = match region.trim() {
            "" => "us-east-1",
            r => r,
        };
        let mut builder = services::S3::default()
            .region(region)
            .bucket(bucket.trim())
            .root(prefix)
            .access_key_id(access_key_id)
            .secret_access_key(secret_access_key.expose())
            // Only the typed credentials: nothing from ~/.aws, environment variables or IMDS.
            .disable_config_load()
            .disable_ec2_metadata();
        if let Some(endpoint) = endpoint.map(str::trim).filter(|e| !e.is_empty()) {
            builder = builder.endpoint(endpoint);
        }
        Self::build(Operator::new(builder).map_err(convert)?)
    }

    pub fn webdav(endpoint: &str, username: &str, password: &Secret, root: &str) -> Result<Self> {
        let builder = services::Webdav::default()
            .endpoint(endpoint.trim())
            .username(username)
            .password(password.expose())
            .root(root);
        Self::build(Operator::new(builder).map_err(convert)?)
    }

    fn build(op: Operator) -> Result<Self> {
        let transport = opendal::HttpTransporter::new(
            opendal_http_transport_reqwest::ReqwestTransport::new(http::client()?),
        );
        let context = OperationContext::new().with_http_transport(transport);
        Ok(Self {
            op: op
                .with_context(context)
                .layer(
                    TimeoutLayer::new()
                        .with_timeout(Duration::from_secs(30))
                        .with_io_timeout(Duration::from_secs(60)),
                )
                .layer(RetryLayer::new().with_max_times(3).with_jitter()),
        })
    }
}

#[async_trait]
impl SyncProvider for ObjectStore {
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<()> {
        // A query instead of a conditional write, which not every server implements. There is no
        // race: only the prefix's owner writes to it.
        if self.op.exists(name).await.map_err(convert)? {
            return Err(already_exists());
        }
        self.op.write(name, data).await.map_err(convert)?;
        Ok(())
    }

    async fn get(&self, name: &str) -> Result<Vec<u8>> {
        Ok(self.op.read(name).await.map_err(convert)?.to_vec())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let entries = match self.op.list("/").await {
            Ok(entries) => entries,
            // In WebDAV the folder only comes into being on the first write.
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(convert(e)),
        };
        Ok(entries
            .into_iter()
            .filter(|e| e.metadata().is_file())
            .map(|e| e.name().to_owned())
            .filter(|n| n.starts_with(prefix))
            .collect())
    }

    async fn delete(&self, name: &str) -> Result<()> {
        match self.op.delete(name).await {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(convert(e)),
            _ => Ok(()),
        }
    }
}
