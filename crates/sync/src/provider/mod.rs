//! Storages suportados. Todos guardam os objetos em uma única pasta, sem subpastas.
mod drive;
mod dropbox;
mod folder;
pub(crate) mod http;
mod object_store;
mod onedrive;
mod sftp;

pub use drive::GoogleDrive;
pub use dropbox::Dropbox;
pub use folder::Folder;
pub use object_store::ObjectStore;
pub use onedrive::OneDrive;
pub use sftp::Sftp;

use async_trait::async_trait;
use hostdeck_core::ssh::SshChannels;
use hostdeck_core::sync::{OAuthService, SyncProviderConfig};
use hostdeck_core::{Error, ErrorCode, Result, Secret};
use hostdeck_store::Store;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

use crate::engine::ProviderFactory;
use crate::oauth::{self, OAuthClients, OAuthSession, TokenSaver};

/// Storage de objetos imutáveis. Os nomes têm só `[a-z0-9-]`.
#[async_trait]
pub trait SyncProvider: Send + Sync {
    /// Cria o objeto. `AlreadyExists` se já houver um com esse nome.
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<()>;
    /// `NotFound` se não existir.
    async fn get(&self, name: &str) -> Result<Vec<u8>>;
    /// Nomes que começam com `prefix`, em qualquer ordem. Pode incluir arquivos alheios.
    async fn list(&self, prefix: &str) -> Result<Vec<String>>;
    /// Não falha se já não existir.
    async fn delete(&self, name: &str) -> Result<()>;
}

/// Abre (ou reaproveita) a conexão SSH de um host cadastrado, para o provedor SFTP.
#[async_trait]
pub trait SshConnector: Send + Sync {
    async fn connect(&self, host_id: &str) -> Result<Arc<dyn SshChannels>>;
}

pub(crate) fn already_exists() -> Error {
    Error::new(ErrorCode::AlreadyExists, "sync object already exists")
}

/// Fábrica de provedores do app: resolve hosts SSH e tokens OAuth (guardados no banco cifrado).
pub struct Providers {
    store: Store,
    ssh: Arc<dyn SshConnector>,
    oauth: OAuthClients,
}

fn token_key(service: OAuthService) -> &'static str {
    match service {
        OAuthService::GoogleDrive => "oauth.googleDrive",
        OAuthService::Dropbox => "oauth.dropbox",
        OAuthService::OneDrive => "oauth.oneDrive",
    }
}

impl Providers {
    pub fn new(store: Store, ssh: Arc<dyn SshConnector>, oauth: OAuthClients) -> Self {
        Self { store, ssh, oauth }
    }

    /// Serviços com client id configurado nesta instalação.
    pub fn oauth_configured(&self) -> Vec<OAuthService> {
        self.oauth.configured()
    }

    /// Autoriza no navegador do sistema e guarda o refresh token cifrado. `open_url` recebe o
    /// endereço a abrir.
    pub async fn authorize(
        &self,
        service: OAuthService,
        open_url: impl FnOnce(&str) -> Result<()> + Send,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let token = oauth::authorize(service, self.oauth.get(service)?, open_url, cancel).await?;
        self.store
            .state_set(token_key(service), &token.expose())
            .await
    }

    /// Esquece o token salvo. O usuário ainda pode revogar o acesso na conta dele.
    pub async fn forget(&self, service: OAuthService) -> Result<()> {
        self.store.state_remove(token_key(service)).await
    }

    async fn session(&self, service: OAuthService) -> Result<OAuthSession> {
        let token: Secret = self
            .store
            .state_get(token_key(service))
            .await?
            .ok_or_else(oauth::expired)?;
        let store = self.store.clone();
        let save: TokenSaver = Arc::new(move |token: Secret| {
            let store = store.clone();
            Box::pin(async move { store.state_set(token_key(service), &token.expose()).await })
        });
        OAuthSession::new(service, self.oauth.get(service)?.clone(), token, save)
    }
}

#[async_trait]
impl ProviderFactory for Providers {
    async fn open(&self, config: &SyncProviderConfig) -> Result<Arc<dyn SyncProvider>> {
        Ok(match config {
            SyncProviderConfig::Folder { path } => Arc::new(Folder::new(path)?),
            SyncProviderConfig::S3 {
                endpoint,
                region,
                bucket,
                prefix,
                access_key_id,
                secret_access_key,
            } => Arc::new(ObjectStore::s3(
                endpoint.as_deref(),
                region,
                bucket,
                prefix,
                access_key_id,
                secret_access_key,
            )?),
            SyncProviderConfig::WebDav {
                endpoint,
                username,
                password,
                root,
            } => Arc::new(ObjectStore::webdav(endpoint, username, password, root)?),
            SyncProviderConfig::Sftp { host_id, root } => {
                Arc::new(Sftp::new(self.ssh.connect(host_id).await?, root).await?)
            }
            SyncProviderConfig::OAuth { service, root } => {
                let session = self.session(*service).await?;
                match service {
                    OAuthService::GoogleDrive => Arc::new(GoogleDrive::new(session, root)),
                    OAuthService::Dropbox => Arc::new(Dropbox::new(session, root)),
                    OAuthService::OneDrive => Arc::new(OneDrive::new(session, root)),
                }
            }
        })
    }
}

/// Descrição para a interface, sem credenciais.
pub(crate) fn describe(config: &SyncProviderConfig) -> String {
    let join = |name: &str, path: &str| match path.trim_matches('/') {
        "" => name.to_owned(),
        path => format!("{name} · {path}"),
    };
    match config {
        SyncProviderConfig::Folder { path } => path.clone(),
        SyncProviderConfig::S3 { bucket, prefix, .. } => join(&format!("S3 · {bucket}"), prefix),
        SyncProviderConfig::WebDav { endpoint, root, .. } => {
            // O endereço pode trazer usuário e senha embutidos.
            let host = reqwest::Url::parse(endpoint)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_default();
            join(&format!("WebDAV · {host}"), root)
        }
        SyncProviderConfig::Sftp { root, .. } => join("SFTP", root),
        SyncProviderConfig::OAuth { service, root } => join(
            match service {
                OAuthService::GoogleDrive => "Google Drive",
                OAuthService::Dropbox => "Dropbox",
                OAuthService::OneDrive => "OneDrive",
            },
            root,
        ),
    }
}
