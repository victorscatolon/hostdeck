//! From the source file to the vault, with made-up data in the real format of both programs.
#![allow(clippy::unwrap_used)]
use aes::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use hostdeck_core::import::{ImportPassword, ImportSource};
use hostdeck_core::model::{
    AuthMethodKind, DbConnection, DbDriver, Group, GroupScope, Host, HostProtocol,
};
use hostdeck_core::{ErrorCode, Secret};
use hostdeck_store::Store;
use hostdeck_vault::KdfParams;
use serde_json::json;
use std::path::PathBuf;
use tempfile::TempDir;

async fn new_store() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
    store
        .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    (dir, store)
}

fn hide(text: &str) -> String {
    let head = [0xFF, 0, u8::try_from(text.len()).unwrap(), 1, 7];
    let bytes = head.iter().chain(text.as_bytes());
    bytes.map(|b| format!("{:02X}", !b ^ 0xA3)).collect()
}

async fn password(store: &Store, id: Option<&String>) -> String {
    store.secret_get(id.unwrap()).await.unwrap().expose().into()
}

#[tokio::test]
async fn winscp() {
    let (dir, store) = new_store().await;
    let file = dir.path().join("WinSCP.ini");
    let text = [
        "[Configuration\\Security]\r\nUseMasterPassword=0\r\n".to_owned(),
        // The jump comes after whoever uses it, and is also a session with its own name.
        format!(
            "[Sessions\\Clients/internal]\r\nHostName=10.0.0.5\r\nUserName=root\r\nPassword={}\r\n\
             Tunnel=1\r\nTunnelHostName=gw\r\nTunnelUserName=ana\r\nTunnelPassword={}\r\n",
            hide("root10.0.0.5s3cret"),
            hide("anagwjump"),
        ),
        format!(
            "[Sessions\\Clients/Gateway]\r\nHostName=gw\r\nUserName=ana\r\nPassword={}\r\n",
            hide("anagwjump")
        ),
        format!(
            "[Sessions\\ftp]\r\nHostName=f\r\nUserName=u\r\nFSProtocol=5\r\nFtps=3\r\n\
             PortNumber=21\r\nPassword={}\r\n",
            hide("ufopen")
        ),
        "[Sessions\\s3]\r\nHostName=b\r\nUserName=u\r\nFSProtocol=7\r\n".into(),
        "[Sessions\\master]\r\nHostName=m\r\nUserName=u\r\nPassword=A35D00\r\n".into(),
    ]
    .concat();
    std::fs::write(&file, text).unwrap();
    let source = ImportSource::Winscp;
    let preview = hostdeck_import::preview(&store, source, Some(file.clone()), None, None)
        .await
        .unwrap();
    let by = |name: &str| {
        preview
            .entries
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .clone()
    };
    assert_eq!(preview.entries.len(), 5);
    assert_eq!(by("s3").unsupported.as_deref(), Some("S3"));
    assert_eq!(by("ftp").target, "ftps://u@f:21");
    assert_eq!(by("master").password, ImportPassword::Unreadable);
    assert_eq!(by("internal").via, ["ana@gw:22"]);
    assert_eq!(by("internal").password, ImportPassword::Saved);
    assert!(preview.entries.iter().all(|e| !e.exists));

    let ids = ["internal", "Gateway", "master", "ftp"].map(|n| by(n).id);
    let made = hostdeck_import::run(&store, source, Some(file.clone()), None, &ids, None)
        .await
        .unwrap();
    assert_eq!(
        (made.hosts, made.databases),
        (4, 0),
        "the jump is not duplicated"
    );
    let hosts: Vec<Host> = store.list().await.unwrap();
    let host = |name: &str| hosts.iter().find(|h| h.name == name).unwrap();
    assert_eq!(host("internal").jump_host_ids, [host("Gateway").id.clone()]);
    assert_eq!(
        password(&store, host("internal").auth.password_secret_id.as_ref()).await,
        "s3cret"
    );
    assert_eq!(
        password(&store, host("Gateway").auth.password_secret_id.as_ref()).await,
        "jump"
    );
    assert!(host("master").auth.password_secret_id.is_none());
    assert_eq!(
        host("master").auth.methods[0],
        AuthMethodKind::Password,
        "ask on connect"
    );
    assert_eq!(host("ftp").protocol, HostProtocol::Ftps);
    assert_eq!(host("ftp").auth.methods, [AuthMethodKind::Password]);
    assert_eq!(
        password(&store, host("ftp").auth.password_secret_id.as_ref()).await,
        "open"
    );
    let groups: Vec<Group> = store.list().await.unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(host("internal").group_id.as_ref(), Some(&groups[0].id));
    assert!(host("master").group_id.is_none());

    let again = hostdeck_import::preview(&store, source, Some(file.clone()), None, None)
        .await
        .unwrap();
    let repeated = again.entries.iter().filter(|e| e.exists).count();
    assert_eq!(repeated, 4);
    let error = hostdeck_import::run(&store, source, Some(file), None, &[by("s3").id], None).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::Unsupported);
}

#[tokio::test]
async fn dbeaver() {
    let (dir, store) = new_store().await;
    let project = dir.path().join(".dbeaver");
    std::fs::create_dir(&project).unwrap();
    let file: PathBuf = project.join("data-sources.json");
    let tunnel = json!({ "ssh_tunnel": { "enabled": true, "save-password": true, "properties": {
        "host": "gw", "port": 22, "authType": "PASSWORD", "jumpServer.count": 0
    } } });
    let sources = json!({ "folders": {}, "connections": {
        "a": { "provider": "postgresql", "driver": "postgres-jdbc", "name": "shop", "folder": "Clients/X",
               "save-password": true, "read-only": true,
               "configuration": { "host": "db", "port": "5433", "database": "app", "auth-model": "native", "type": "dev" } },
        "b": { "provider": "mysql", "driver": "mariaDB", "name": "through the tunnel", "save-password": true,
               "configuration": { "host": "localhost", "port": "3306", "handlers": tunnel } },
        "c": { "provider": "sqlite", "driver": "sqlite_jdbc", "name": "file",
               "configuration": { "database": "C:/data/x.db" } },
        "d": { "provider": "oracle", "driver": "oracle_thin", "name": "legado",
               "configuration": { "host": "o", "port": "1521" } }
    } });
    std::fs::write(&file, sources.to_string()).unwrap();
    let secrets = json!({
        "a": { "#connection": { "user": "app", "password": "pa" } },
        "b": { "#connection": { "user": "root", "password": "pb" },
               "network/ssh_tunnel": { "user": "bob", "password": "ps" } }
    });
    let key = *b"\xba\xbb\x4a\x9f\x77\x4a\xb8\x53\xc9\x6c\x2d\x65\x3d\xfe\x54\x4a";
    let iv = [7u8; 16];
    let plain = secrets.to_string();
    let mut body = vec![0; plain.len() + 16];
    body[..plain.len()].copy_from_slice(plain.as_bytes());
    let body = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into())
        .encrypt_padded::<Pkcs7>(&mut body, plain.len())
        .unwrap();
    let config = project.join("credentials-config.json");
    std::fs::write(&config, [&iv[..], body].concat()).unwrap();

    let source = ImportSource::Dbeaver;
    let preview = hostdeck_import::preview(&store, source, Some(file.clone()), None, None)
        .await
        .unwrap();
    let by = |name: &str| {
        preview
            .entries
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .clone()
    };
    assert_eq!(by("shop").target, "app@db:5433/app");
    assert_eq!(by("through the tunnel").via, ["bob@gw:22"]);
    assert_eq!(by("legado").unsupported.as_deref(), Some("oracle_thin"));
    let ids = ["shop", "through the tunnel", "file"].map(|n| by(n).id);
    let made = hostdeck_import::run(&store, source, Some(file.clone()), None, &ids, None)
        .await
        .unwrap();
    assert_eq!((made.hosts, made.databases), (1, 3));

    let list: Vec<DbConnection> = store.list().await.unwrap();
    let db = |name: &str| list.iter().find(|d| d.name == name).unwrap();
    let host = store.list::<Host>().await.unwrap().remove(0);
    assert_eq!(db("through the tunnel").host_id.as_ref(), Some(&host.id));
    assert_eq!(
        password(&store, host.auth.password_secret_id.as_ref()).await,
        "ps"
    );
    assert_eq!(
        password(&store, db("through the tunnel").password_secret_id.as_ref()).await,
        "pb"
    );
    assert_eq!(
        password(&store, db("shop").password_secret_id.as_ref()).await,
        "pa"
    );
    let groups = store.list::<Group>().await.unwrap();
    let group = |id: &Option<String>| groups.iter().find(|g| Some(&g.id) == id.as_ref()).unwrap();
    let inner = group(&db("shop").group_id);
    assert_eq!(
        (inner.name.as_str(), inner.scope),
        ("X", GroupScope::Database)
    );
    let outer = group(&inner.parent_id);
    assert_eq!((outer.name.as_str(), &outer.parent_id), ("Clients", &None));
    assert!(db("shop").read_only);
    assert_eq!(db("file").driver, DbDriver::Sqlite);
    assert_eq!(db("file").file_path.as_deref(), Some("C:/data/x.db"));
    let again = hostdeck_import::preview(&store, source, Some(file.clone()), None, None)
        .await
        .unwrap();
    assert_eq!(again.entries.iter().filter(|e| e.exists).count(), 3);

    // Master password on the project: the connections remain visible, only the passwords do not.
    std::fs::write(&config, [1u8; 48]).unwrap();
    let locked = hostdeck_import::preview(&store, source, Some(file.clone()), None, None)
        .await
        .unwrap();
    let shop = locked.entries.iter().find(|e| e.name == "shop").unwrap();
    assert_eq!(shop.password, ImportPassword::Unreadable);

    std::fs::write(&file, "{}").unwrap();
    let error = hostdeck_import::preview(&store, source, Some(file), None, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidInput);
    let missing =
        hostdeck_import::preview(&store, source, Some(dir.path().join("nothing")), None, None)
            .await;
    assert_eq!(missing.unwrap_err().code, ErrorCode::NotFound);
}
