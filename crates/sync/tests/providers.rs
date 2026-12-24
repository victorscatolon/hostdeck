//! Providers against real services (`docker/compose.yml`) and a local folder.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;

use async_trait::async_trait;
use common::{PASSWORD, pw};
use hmac::{Hmac, KeyInit, Mac};
use hostdeck_core::model::Host;
use hostdeck_core::ssh::{BoxStream, RemoteProcess, SshChannels};
use hostdeck_core::sync::SyncProviderConfig;
use hostdeck_core::{Error, ErrorCode, Result, Secret, new_id};
use hostdeck_store::Store;
use hostdeck_sync::oauth::OAuthClients;
use hostdeck_sync::{
    ProviderFactory, Providers, SshConnector, SyncEngine, SyncOptions, SyncProvider,
};
use hostdeck_vault::KdfParams;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

struct AcceptAny;
impl russh::client::Handler for AcceptAny {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        _: &russh::keys::PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        Ok(true)
    }
}

struct TestSsh(russh::client::Handle<AcceptAny>);

#[async_trait]
impl SshChannels for TestSsh {
    async fn open_subsystem(&self, name: &str) -> Result<BoxStream> {
        let channel = self.0.channel_open_session().await.unwrap();
        channel.request_subsystem(true, name).await.unwrap();
        Ok(Box::new(channel.into_stream()))
    }
    async fn open_tcp(&self, _: &str, _: u16) -> Result<BoxStream> {
        Err(Error::internal("unused"))
    }
    async fn exec(&self, _: &str) -> Result<RemoteProcess> {
        Err(Error::internal("unused"))
    }
}

struct Connector;
#[async_trait]
impl SshConnector for Connector {
    async fn connect(&self, host_id: &str) -> Result<Arc<dyn SshChannels>> {
        assert_eq!(host_id, "test-host");
        let config = Arc::new(russh::client::Config::default());
        let mut handle = russh::client::connect(config, ("127.0.0.1", 42022), AcceptAny)
            .await
            .unwrap();
        let auth = handle
            .authenticate_password("deck", "deck-test")
            .await
            .unwrap();
        assert!(auth.success());
        Ok(Arc::new(TestSsh(handle)))
    }
}

struct Device {
    _dir: TempDir,
    store: Store,
    engine: SyncEngine,
    providers: Arc<Providers>,
}

async fn device(name: &str) -> Device {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
    store
        .create_vault_with(pw(PASSWORD), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    let providers = Arc::new(Providers::new(
        store.clone(),
        Arc::new(Connector),
        OAuthClients::default(),
    ));
    let mut options = SyncOptions::new(name, "test");
    options.compact_after = 3;
    Device {
        _dir: dir,
        engine: SyncEngine::new(store.clone(), providers.clone(), options),
        store,
        providers,
    }
}

async fn check_contract(p: &dyn SyncProvider) {
    let big: Vec<u8> = (0..=255u8).cycle().take(3_000_000).collect();
    p.put("aa-1", big.clone()).await.unwrap();
    p.put("aa-2", b"two".to_vec()).await.unwrap();
    p.put("bb-1", b"three".to_vec()).await.unwrap();
    assert_eq!(
        p.put("aa-1", b"other".to_vec()).await.unwrap_err().code,
        ErrorCode::AlreadyExists
    );
    assert!(p.get("aa-1").await.unwrap() == big);
    let mut names = p.list("aa-").await.unwrap();
    names.sort();
    assert_eq!(names, ["aa-1", "aa-2"]);
    assert_eq!(
        p.get("missing").await.unwrap_err().code,
        ErrorCode::NotFound
    );
    for name in ["aa-1", "aa-2", "bb-1", "bb-1"] {
        p.delete(name).await.unwrap();
    }
    assert!(p.list("").await.unwrap().is_empty());
}

/// The provider contract and, on top of it, two devices with compaction, removal and key rotation.
async fn check(config: SyncProviderConfig) {
    let cancel = CancellationToken::new();
    let a = device("a").await;
    let raw = a.providers.open(&config).await.unwrap();
    check_contract(&*raw).await;

    a.engine
        .configure(config.clone(), false, &cancel)
        .await
        .unwrap();
    for i in 0..5 {
        let host = Host {
            id: format!("h{i}"),
            name: format!("host {i}"),
            ..Host::default()
        };
        a.store.save(&host).await.unwrap();
        a.engine.sync_once(&cancel).await.unwrap();
    }
    let names = raw.list("").await.unwrap();
    assert!(names.iter().any(|n| n.contains("-s-")), "{names:?}");
    let b = device("b").await;
    b.engine
        .join(config.clone(), pw(PASSWORD), &cancel)
        .await
        .unwrap();
    b.engine.sync_once(&cancel).await.unwrap();
    b.store.delete::<Host>("h0").await.unwrap();
    b.engine.sync_once(&cancel).await.unwrap();
    a.engine.sync_once(&cancel).await.unwrap();
    assert_eq!(a.store.list::<Host>().await.unwrap().len(), 4);
    assert_eq!(
        a.store.sync_snapshot().await.unwrap(),
        b.store.sync_snapshot().await.unwrap()
    );
    let devices = a.engine.devices(&cancel).await.unwrap();
    assert_eq!(devices.len(), 2);
    a.engine
        .remove_device(&b.store.device_id(), &cancel)
        .await
        .unwrap();
    a.engine.rotate_key(pw(PASSWORD), &cancel).await.unwrap();
    assert!(b.engine.sync_once(&cancel).await.is_err());

    for name in raw.list("").await.unwrap() {
        raw.delete(&name).await.unwrap();
    }
    assert!(raw.list("").await.unwrap().is_empty());
}

#[tokio::test]
async fn local_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("nested/sync");
    std::fs::create_dir_all(&root).unwrap();
    // Foreign files and leftovers from other programs are ignored.
    check(SyncProviderConfig::Folder {
        path: root.to_str().unwrap().into(),
    })
    .await;
    let relative = SyncProviderConfig::Folder {
        path: "relative".into(),
    };
    let d = device("x").await;
    assert!(d.providers.open(&relative).await.is_err());
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn sftp() {
    let root = format!("hostdeck-sync-{}/nested", new_id());
    check(SyncProviderConfig::Sftp {
        host_id: "test-host".into(),
        root: format!("~/{root}"),
    })
    .await;
    let ssh = Connector.connect("test-host").await.unwrap();
    let stream = ssh.open_subsystem("sftp").await.unwrap();
    let session = russh_sftp::client::SftpSession::new(stream).await.unwrap();
    session.remove_dir(&*root).await.unwrap();
    session
        .remove_dir(root.trim_end_matches("/nested"))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn webdav() {
    let root = format!("hostdeck-sync-{}", new_id());
    let config = |password: &str| SyncProviderConfig::WebDav {
        endpoint: "http://127.0.0.1:48080".into(),
        username: "deck".into(),
        password: Secret::new(password),
        root: format!("/{root}/nested"),
    };
    check(config("deck-test")).await;
    let d = device("x").await;
    let err = d
        .engine
        .configure(config("wrong"), false, &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(!format!("{err:?}").contains("wrong"));
    let response = reqwest::Client::new()
        .delete(format!("http://127.0.0.1:48080/{root}"))
        .basic_auth("deck", Some("deck-test"))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
}

/// OpenDAL does not create buckets: sign (SigV4) a direct request to MinIO.
async fn bucket(method: reqwest::Method, name: &str) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    // Civil date from the days since 1970.
    let (days, rest) = (secs / 86400, secs % 86400);
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let date = format!("{year:04}{month:02}{:02}", doy - (153 * mp + 2) / 5 + 1);
    let stamp = format!(
        "{date}T{:02}{:02}{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    );
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let sign = |key: &[u8], msg: &str| -> Vec<u8> {
        let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap();
        m.update(msg.as_bytes());
        m.finalize().into_bytes().to_vec()
    };
    let empty = hex(&Sha256::digest(b""));
    let request = format!(
        "{method}\n/{name}\n\nhost:127.0.0.1:49000\nx-amz-content-sha256:{empty}\n\
         x-amz-date:{stamp}\n\nhost;x-amz-content-sha256;x-amz-date\n{empty}"
    );
    let scope = format!("{date}/us-east-1/s3/aws4_request");
    let text = format!(
        "AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{}",
        hex(&Sha256::digest(&request))
    );
    let mut key = sign(b"AWS4hostdeck-test", &date);
    for part in ["us-east-1", "s3", "aws4_request"] {
        key = sign(&key, part);
    }
    let auth = format!(
        "AWS4-HMAC-SHA256 Credential=hostdeck/{scope}, \
         SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature={}",
        hex(&sign(&key, &text))
    );
    let response = reqwest::Client::new()
        .request(method, format!("http://127.0.0.1:49000/{name}"))
        .header("x-amz-content-sha256", empty)
        .header("x-amz-date", stamp)
        .header("Authorization", auth)
        .send()
        .await
        .unwrap();
    let status = response.status();
    assert!(
        status.is_success(),
        "{status}: {}",
        response.text().await.unwrap()
    );
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn s3_on_minio() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let name = format!("hostdeck-{}", new_id());
    bucket(reqwest::Method::PUT, &name).await;
    let config = |secret: &str| SyncProviderConfig::S3 {
        endpoint: Some("http://127.0.0.1:49000".into()),
        region: String::new(),
        bucket: name.clone(),
        prefix: "some/prefix".into(),
        access_key_id: "hostdeck".into(),
        secret_access_key: Secret::new(secret),
    };
    check(config("hostdeck-test")).await;
    let d = device("x").await;
    let err = d
        .engine
        .configure(config("wrong"), false, &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::PermissionDenied);
    bucket(reqwest::Method::DELETE, &name).await;
}
