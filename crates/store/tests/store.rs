#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::db::QueryHistoryItem;
use portopus_core::model::{EntityKind, Environment, Group, Host, Keymap, Preferences, VaultState};
use portopus_core::ssh::HostKeyInfo;
use portopus_core::{ErrorCode, Hlc, Secret};
use portopus_store::{Cell, Change, Store, StoreEvent};
use portopus_vault::KdfParams;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use tempfile::TempDir;

fn pw(s: &str) -> Secret {
    Secret::new(s)
}

async fn open(dir: &Path) -> Store {
    Store::open(&dir.join("deck.db")).await.unwrap()
}

async fn new_store() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path()).await;
    store
        .create_vault_with(pw("master"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    (dir, store)
}

fn host(name: &str, address: &str) -> Host {
    Host {
        name: name.into(),
        address: address.into(),
        port: 22,
        ..Host::default()
    }
}

/// Edit coming from another device, which only knows its own writes.
fn remote(kind: &str, id: &str, field: &str, value: serde_json::Value, ms: u64) -> Change {
    let mut c = Change::new(kind, id);
    c.fields.insert(
        field.into(),
        Cell {
            value,
            at: Hlc {
                ms,
                counter: 0,
                device: "remote".into(),
            },
            seen: Arc::new(BTreeMap::from([("remote".into(), (ms, 0))])),
        },
    );
    c
}
const FUTURE: u64 = 4_000_000_000_000;

fn host_key(address: &str, key: &str) -> HostKeyInfo {
    HostKeyInfo {
        address: address.into(),
        port: 22,
        algorithm: "ssh-ed25519".into(),
        fingerprint: "SHA256:x".into(),
        public_key: key.into(),
    }
}

#[tokio::test]
async fn vault_life_cycle_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path()).await;
    assert_eq!(
        store.vault_status().await.unwrap().state,
        VaultState::Missing
    );
    assert_eq!(
        store.unlock(pw("x")).await.unwrap_err().code,
        ErrorCode::VaultMissing
    );
    let kit = store
        .create_vault_with(pw("one"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    assert_eq!(
        store.create_vault(pw("x")).await.unwrap_err().code,
        ErrorCode::VaultExists
    );
    let saved = store.save(&host("web", "10.1.2.3")).await.unwrap();
    store.change_password(pw("one"), pw("two")).await.unwrap();
    let device = store.device_id();
    store.close().await;

    let store = open(dir.path()).await;
    assert_eq!(store.device_id(), device);
    assert_eq!(
        store.list::<Host>().await.unwrap_err().code,
        ErrorCode::VaultLocked
    );
    assert_eq!(
        store.save(&host("a", "b")).await.unwrap_err().code,
        ErrorCode::VaultLocked
    );
    assert_eq!(
        store.unlock(pw("one")).await.unwrap_err().code,
        ErrorCode::WrongPassword
    );
    store.unlock(pw("two")).await.unwrap();
    assert_eq!(store.get::<Host>(&saved.id).await.unwrap(), saved);
    store.lock();
    let kit2 = store.recover(kit.clone(), pw("three")).await.unwrap();
    assert_ne!(kit.expose(), kit2.expose());
    assert_eq!(store.list::<Host>().await.unwrap(), vec![saved]);
    store.verify_password(pw("three")).await.unwrap();
    assert!(store.verify_password(pw("two")).await.is_err());
}

#[tokio::test]
async fn nothing_readable_in_database_files() {
    let (dir, store) = new_store().await;
    store
        .sync_attach("sync", &json!({"bucket": "BUCKETNAME"}))
        .await
        .unwrap();
    store.set_include_secrets(true).await.unwrap();
    let mut h = host("FINANCE-SERVER", "203.0.113.77");
    h.username = "ROOTUSER".into();
    let h = store.save(&h).await.unwrap();
    store
        .secret_set(None, &pw("TOP-SECRET-PASSWORD"))
        .await
        .unwrap();
    store
        .remember_host_key(&host_key("203.0.113.77", "ssh-ed25519 PUBLICKEYDATA"))
        .await
        .unwrap();
    store
        .history_add(&QueryHistoryItem {
            id: "h".into(),
            connection_id: "LOCAL-CONNECTION".into(),
            sql: "SELECT CONFIDENTIALTABLE".into(),
            executed_at: 1,
            elapsed_ms: 1,
            rows: 1,
            error: None,
        })
        .await
        .unwrap();
    // A conflict also stores content.
    store
        .apply_remote(
            vec![remote("host", &h.id, "name", json!("ANOTHERNAME"), 5)],
            None,
        )
        .await
        .unwrap();
    assert_eq!(store.conflicts().await.unwrap().len(), 1);

    let scan = |when: &str| {
        let mut total = 0;
        for entry in std::fs::read_dir(dir.path()).unwrap() {
            let path = entry.unwrap().path();
            let bytes = std::fs::read(&path).unwrap();
            total += bytes.len();
            for needle in [
                "FINANCE-SERVER",
                "203.0.113.77",
                "ROOTUSER",
                "TOP-SECRET-PASSWORD",
                "PUBLICKEYDATA",
                "LOCAL-CONNECTION",
                "CONFIDENTIALTABLE",
                "ANOTHERNAME",
                "BUCKETNAME",
                "master",
            ] {
                let wide: Vec<u8> = needle.bytes().flat_map(|b| [b, 0]).collect();
                for n in [needle.as_bytes(), &wide] {
                    assert!(
                        !bytes.windows(n.len()).any(|w| w == n),
                        "{needle} readable in {path:?} ({when})"
                    );
                }
            }
        }
        assert!(total > 4096);
    };
    // With the WAL still on disk, and after the checkpoint.
    scan("open");
    store.close().await;
    scan("closed");
}

#[tokio::test]
async fn saving_records_only_changed_fields() {
    let (_dir, store) = new_store().await;
    store.sync_attach("sync", &1).await.unwrap();
    let mut h = store.save(&host("a", "1.1.1.1")).await.unwrap();
    let batch = store.outbox_batch(1 << 20).await.unwrap().unwrap();
    store.outbox_ack(batch.last, "sync", &2).await.unwrap();
    assert_eq!(store.pending_ops().await.unwrap(), 0);

    assert_eq!(store.save(&h).await.unwrap(), h);
    assert_eq!(store.pending_ops().await.unwrap(), 0);

    h.name = "b".into();
    h.environment = Environment::Production;
    store.save(&h).await.unwrap();
    let batch = store.outbox_batch(1 << 20).await.unwrap().unwrap();
    let fields: Vec<_> = batch.changes[0].fields.keys().cloned().collect();
    assert_eq!(fields, ["environment", "name"]);

    store.delete::<Host>(&h.id).await.unwrap();
    assert_eq!(
        store.get::<Host>(&h.id).await.unwrap_err().code,
        ErrorCode::NotFound
    );
    assert!(store.delete::<Host>(&h.id).await.is_err());
    assert!(store.list::<Host>().await.unwrap().is_empty());
}

#[tokio::test]
async fn data_from_newer_versions_survives_rewriting() {
    let (_dir, store) = new_store().await;
    let mut h = host("a", "1.1.1.1");
    h.id = "h1".into();
    store.save(&h).await.unwrap();
    store
        .apply_remote(
            vec![
                remote("host", "h1", "futureField", json!({"x": 1}), FUTURE),
                remote("host", "h1", "environment", json!("quantum"), FUTURE),
                remote(
                    "host",
                    "h1",
                    "auth",
                    json!({"methods": [], "futureAuth": true}),
                    FUTURE,
                ),
                remote("futureKind", "f1", "name", json!("n"), FUTURE),
            ],
            None,
        )
        .await
        .unwrap();
    // The unknown variant does not hide the host.
    let mut h = store.get::<Host>("h1").await.unwrap();
    assert_eq!(h.environment, Environment::None);
    h.name = "renamed".into();
    h.auth.key_path = Some("~/.ssh/id".into());
    store.save(&h).await.unwrap();

    let records = store.export_records().await.unwrap();
    let raw = &records.iter().find(|r| r.id == "h1").unwrap().fields;
    assert_eq!(raw["futureField"], json!({"x": 1}));
    assert_eq!(raw["environment"], json!("quantum"));
    assert_eq!(raw["auth"]["futureAuth"], json!(true));
    assert_eq!(raw["auth"]["keyPath"], json!("~/.ssh/id"));
    assert_eq!(raw["name"], json!("renamed"));
    // The unknown type is also resent to a new repository.
    store.sync_attach("sync", &1).await.unwrap();
    let batch = store.outbox_batch(1 << 20).await.unwrap().unwrap();
    assert!(batch.changes.iter().any(|c| c.kind == "futureKind"));
}

#[tokio::test]
async fn conflicts_are_listed_restored_and_dismissed() {
    let (_dir, store) = new_store().await;
    let mut h = host("local", "1.1.1.1");
    h.id = "h1".into();
    store.save(&h).await.unwrap();
    let theirs = remote("host", "h1", "name", json!("remote"), FUTURE);
    for _ in 0..2 {
        store
            .apply_remote(vec![theirs.clone()], None)
            .await
            .unwrap();
    }
    let list = store.conflicts().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].field, "name");
    assert_eq!(list[0].losing_value, json!("local"));
    assert_eq!(list[0].winning_value, json!("remote"));
    assert_eq!(list[0].losing_device, store.device_id());

    store.restore_conflict(&list[0].id).await.unwrap();
    assert_eq!(store.get::<Host>("h1").await.unwrap().name, "local");
    // The restore knew the winner: it does not create another conflict, not even when the winner is
    // redelivered.
    store.apply_remote(vec![theirs], None).await.unwrap();
    assert!(store.conflicts().await.unwrap().is_empty());
    assert!(store.restore_conflict(&list[0].id).await.is_err());

    let old = remote("host", "h1", "address", json!("9.9.9.9"), 1);
    store.apply_remote(vec![old.clone()], None).await.unwrap();
    let id = store.conflicts().await.unwrap()[0].id.clone();
    store.dismiss_conflict(&id).await.unwrap();
    store.apply_remote(vec![old], None).await.unwrap();
    assert!(store.conflicts().await.unwrap().is_empty());
}

#[tokio::test]
async fn edit_lost_to_deletion_can_be_restored() {
    let (_dir, store) = new_store().await;
    let mut h = host("name", "1.1.1.1");
    h.id = "h1".into();
    store.save(&h).await.unwrap();
    store
        .apply_remote(vec![remote("host", "h1", "notes", json!("n"), 5)], None)
        .await
        .unwrap();
    let id = store.conflicts().await.unwrap()[0].id.clone();
    store.dismiss_conflict(&id).await.unwrap();
    store.delete::<Host>("h1").await.unwrap();
    store
        .apply_remote(
            vec![remote("host", "h1", "address", json!("2.2.2.2"), 6)],
            None,
        )
        .await
        .unwrap();
    // The losing address is the remote one, which whoever deleted never saw... but the local one
    // was newer.
    let list = store.conflicts().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].winning_value, json!(null));
    store.restore_conflict(&list[0].id).await.unwrap();
    let back = store.get::<Host>("h1").await.unwrap();
    assert_eq!(
        (back.name.as_str(), back.address.as_str()),
        ("name", "2.2.2.2")
    );
}

#[tokio::test]
async fn secret_values_never_appear_in_conflicts() {
    let (_dir, store) = new_store().await;
    let id = store.secret_set(None, &pw("mine")).await.unwrap();
    store
        .apply_remote(
            vec![remote("secret", &id, "value", json!("theirs"), FUTURE)],
            None,
        )
        .await
        .unwrap();
    assert_eq!(store.secret_get(&id).await.unwrap().expose(), "theirs");
    let list = store.conflicts().await.unwrap();
    assert_eq!(list[0].losing_value, json!(null));
    assert_eq!(list[0].winning_value, json!(null));
    store.restore_conflict(&list[0].id).await.unwrap();
    assert_eq!(store.secret_get(&id).await.unwrap().expose(), "mine");
    store.secret_delete(&id).await.unwrap();
    assert_eq!(
        store.secret_get(&id).await.unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[tokio::test]
async fn outbox_respects_kind_and_secret_option() {
    let (_dir, store) = new_store().await;
    store.save(&host("before", "x")).await.unwrap();
    assert_eq!(store.pending_ops().await.unwrap(), 0);
    store.secret_set(Some("s1"), &pw("p")).await.unwrap();
    store.sync_attach("sync", &1).await.unwrap();
    assert_eq!(store.pending_ops().await.unwrap(), 1);
    store.secret_set(Some("s2"), &pw("p")).await.unwrap();
    store.remember_host_key(&host_key("a", "k")).await.unwrap();
    store
        .save_json(
            EntityKind::Workspace,
            json!({"id": "", "name": "w", "layout": {}, "updatedAt": 1}),
        )
        .await
        .unwrap();
    assert_eq!(store.pending_ops().await.unwrap(), 1);
    store.set_include_secrets(true).await.unwrap();
    assert_eq!(store.pending_ops().await.unwrap(), 3);
    store.set_include_secrets(false).await.unwrap();
    assert_eq!(store.pending_ops().await.unwrap(), 1);
    store.sync_detach(&["sync"]).await.unwrap();
    assert_eq!(store.pending_ops().await.unwrap(), 0);
    assert_eq!(store.state_get::<u8>("sync").await.unwrap(), None);
}

#[tokio::test]
async fn local_only_kinds_are_refused_from_remote() {
    let (_dir, store) = new_store().await;
    let forged = remote("knownHost", "x", "keys", json!(["evil"]), FUTURE);
    let err = store.apply_remote(vec![forged], Some(("s", 3))).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::Corrupted);
    // The whole transaction rolls back, including the cursor.
    assert!(store.cursors().await.unwrap().is_empty());
}

#[tokio::test]
async fn singletons_store_only_differences() {
    let (_dir, store) = new_store().await;
    store.sync_attach("sync", &1).await.unwrap();
    assert_eq!(store.preferences().await.unwrap(), Preferences::default());
    store
        .set_preferences(&Preferences::default())
        .await
        .unwrap();
    assert_eq!(store.pending_ops().await.unwrap(), 0);
    let custom = Preferences {
        theme: "dark".into(),
        ..Preferences::default()
    };
    store.set_preferences(&custom).await.unwrap();
    assert_eq!(store.preferences().await.unwrap(), custom);
    let batch = store.outbox_batch(1 << 20).await.unwrap().unwrap();
    assert_eq!(batch.changes[0].fields.len(), 1);
    // Going back to the default has to be written, since a different value is stored.
    store
        .set_preferences(&Preferences::default())
        .await
        .unwrap();
    assert_eq!(store.preferences().await.unwrap(), Preferences::default());

    let keys = |items: &[(&str, &str)]| -> Keymap {
        items
            .iter()
            .map(|(a, b)| ((*a).into(), (*b).into()))
            .collect()
    };
    store
        .set_keymap(&keys(&[("palette", "Mod+K"), ("close", "Mod+W")]))
        .await
        .unwrap();
    store
        .set_keymap(&keys(&[("close", "Mod+Q")]))
        .await
        .unwrap();
    assert_eq!(store.keymap().await.unwrap(), keys(&[("close", "Mod+Q")]));
    store.set_keymap(&keys(&[("palette", "F1")])).await.unwrap();
    assert_eq!(store.keymap().await.unwrap(), keys(&[("palette", "F1")]));
}

#[tokio::test]
async fn known_hosts() {
    let (_dir, store) = new_store().await;
    let keys = async |a: &str| store.known_host_keys(a, 22).await.unwrap();
    assert!(keys("Srv").await.is_empty());
    store
        .remember_host_key(&host_key("Srv", "k1"))
        .await
        .unwrap();
    store
        .remember_host_key(&host_key("srv", "k2"))
        .await
        .unwrap();
    store
        .remember_host_key(&host_key("srv", "k2"))
        .await
        .unwrap();
    assert_eq!(keys("SRV").await, ["k1", "k2"]);
    assert!(store.known_host_keys("srv", 2222).await.unwrap().is_empty());
    store.forget_host_keys("srv", 22).await.unwrap();
    store.forget_host_keys("srv", 22).await.unwrap();
    assert!(keys("srv").await.is_empty());
    store
        .remember_host_key(&host_key("srv", "k3"))
        .await
        .unwrap();
    assert_eq!(keys("srv").await, ["k3"]);
}

#[tokio::test]
async fn json_api_validates_kind_and_shape() {
    let (_dir, store) = new_store().await;
    let saved = store
        .save_json(EntityKind::Group, json!({"id": "", "name": "g", "sort": 1}))
        .await
        .unwrap();
    let id = saved["id"].as_str().unwrap();
    assert!(!id.is_empty());
    assert_eq!(store.get::<Group>(id).await.unwrap().name, "g");
    assert_eq!(
        store.list_json(EntityKind::Group).await.unwrap(),
        vec![saved.clone()]
    );
    for kind in [
        EntityKind::Secret,
        EntityKind::SyncConfig,
        EntityKind::Setting,
    ] {
        assert_eq!(
            store.list_json(kind).await.unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }
    assert_eq!(
        store
            .save_json(EntityKind::Group, json!({"name": 5}))
            .await
            .unwrap_err()
            .code,
        ErrorCode::InvalidInput
    );
    store.delete_json(EntityKind::Group, id).await.unwrap();
}

#[tokio::test]
async fn history_searches_limits_and_clears() {
    let (_dir, store) = new_store().await;
    // More than one page of reading.
    let total = 250;
    let item = |i: u32| QueryHistoryItem {
        id: i.to_string(),
        connection_id: if i.is_multiple_of(2) { "even" } else { "odd" }.into(),
        sql: format!("SELECT {i} FROM Customers"),
        executed_at: u64::from(i),
        elapsed_ms: 1,
        rows: 0,
        error: None,
    };
    for i in 0..total {
        store.history_add(&item(i)).await.unwrap();
    }
    let all = store.history(None, "", u32::MAX).await.unwrap();
    assert_eq!(all.len(), 250);
    assert_eq!(all[0].id, "249");
    let found = store
        .history(Some("odd"), "select 7 from CUSTOMERS", 10)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(store.history(Some("even"), "", 3).await.unwrap().len(), 3);
    store.history_clear(Some("odd")).await.unwrap();
    assert!(store.history(Some("odd"), "", 3).await.unwrap().is_empty());
    assert_eq!(store.history(None, "", 3).await.unwrap().len(), 3);
    store.history_clear(None).await.unwrap();
    assert!(store.history(None, "", 3).await.unwrap().is_empty());
}

#[tokio::test]
async fn events_follow_commits() {
    let (_dir, store) = new_store().await;
    let mut events = store.subscribe();
    let h = store.save(&host("a", "b")).await.unwrap();
    assert_eq!(
        events.try_recv().unwrap(),
        StoreEvent::Changed {
            kind: EntityKind::Host,
            id: h.id.clone(),
            remote: false
        }
    );
    store
        .apply_remote(
            vec![remote("host", &h.id, "name", json!("z"), FUTURE)],
            None,
        )
        .await
        .unwrap();
    assert!(matches!(
        events.try_recv().unwrap(),
        StoreEvent::Changed { remote: true, .. }
    ));
    assert_eq!(events.try_recv().unwrap(), StoreEvent::Conflicts);
    store.lock();
    assert_eq!(
        events.try_recv().unwrap(),
        StoreEvent::Vault(VaultState::Locked)
    );
}

#[tokio::test]
async fn concurrent_writers_keep_every_change() {
    let (_dir, store) = new_store().await;
    let tasks: Vec<_> = (0..40)
        .map(|i| {
            let store = store.clone();
            tokio::spawn(async move { store.save(&host(&format!("h{i}"), "x")).await.unwrap() })
        })
        .collect();
    for t in tasks {
        t.await.unwrap();
    }
    assert_eq!(store.list::<Host>().await.unwrap().len(), 40);
}

#[tokio::test]
async fn database_from_newer_version_is_refused() {
    let (dir, store) = new_store().await;
    store.close().await;
    let path = dir.path().join("deck.db");
    let pool = sqlx::SqlitePool::connect(&format!("sqlite:{}", path.display()))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
         VALUES (9999, 'future', 1, x'00', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    assert_eq!(
        Store::open(&path).await.err().unwrap().code,
        ErrorCode::NewerFormat
    );
}

#[tokio::test]
async fn clock_stays_ahead_after_reopen_and_identity_reset() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.db");
    let store = Store::open_with_time(&path, || 1_000_000).await.unwrap();
    store
        .create_vault_with(pw("m"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    let mut h = store.save(&host("a", "b")).await.unwrap();
    store.close().await;
    // The system clock went far back in time.
    let store = Store::open_with_time(&path, || 5).await.unwrap();
    store.unlock(pw("m")).await.unwrap();
    h.name = "newer".into();
    store.save(&h).await.unwrap();
    assert_eq!(store.get::<Host>(&h.id).await.unwrap().name, "newer");
    let old = store.device_id();
    assert_ne!(store.reset_device_id().await.unwrap(), old);
    h.name = "newest".into();
    assert_eq!(store.save(&h).await.unwrap().name, "newest");
}

#[tokio::test]
async fn backup_records_restore_deleted_and_keep_the_rest() {
    let (_dir, a) = new_store().await;
    let kept = a.save(&host("kept", "1")).await.unwrap();
    let secret = a.secret_set(None, &pw("pw")).await.unwrap();
    a.remember_host_key(&host_key("srv", "k1")).await.unwrap();
    let backup = a.export_records().await.unwrap();
    let extra = a.save(&host("extra", "2")).await.unwrap();
    a.delete::<Host>(&kept.id).await.unwrap();
    a.secret_delete(&secret).await.unwrap();

    let text = serde_json::to_string(&backup).unwrap();
    let load = || serde_json::from_str(&text).unwrap();
    assert_eq!(a.import_records(load()).await.unwrap(), 2);
    assert_eq!(a.get::<Host>(&kept.id).await.unwrap(), kept);
    assert_eq!(a.get::<Host>(&extra.id).await.unwrap(), extra);
    assert_eq!(a.secret_get(&secret).await.unwrap().expose(), "pw");
    assert_eq!(a.import_records(load()).await.unwrap(), 0);

    // In another vault the server keys can still be found.
    let (_dir, b) = new_store().await;
    b.import_records(load()).await.unwrap();
    assert_eq!(b.known_host_keys("srv", 22).await.unwrap(), ["k1"]);
    assert_eq!(b.list::<Host>().await.unwrap(), vec![kept]);
}

#[cfg(feature = "keychain")]
#[tokio::test]
#[ignore = "uses the real system keychain"]
async fn keychain_unlock() {
    let (_dir, store) = new_store().await;
    store.set_keychain(true).await.unwrap();
    store.lock();
    store.unlock_with_keychain().await.unwrap();
    assert!(store.vault_status().await.unwrap().keychain_enabled);
    store.set_keychain(false).await.unwrap();
    store.lock();
    assert!(store.unlock_with_keychain().await.is_err());
}

#[tokio::test]
async fn credentials_go_with_their_values() {
    use portopus_core::model::{Credential, CredentialField};
    let (_dir, store) = new_store().await;
    let main = store.secret_set(None, &pw("ghp_Main0123")).await.unwrap();
    let extra = store
        .secret_set(None, &pw("line one is long\nSecond-Line-9"))
        .await
        .unwrap();
    let word = store.secret_set(None, &pw("postgres")).await.unwrap();
    let saved = store
        .save(&Credential {
            name: "GitHub".into(),
            secret_id: Some(main.clone()),
            fields: vec![CredentialField {
                id: "f".into(),
                label: "Recovery".into(),
                secret_id: Some(extra.clone()),
            }],
            // Not on this device.
            totp_secret_id: Some("missing".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(saved.value_id(None), Some(main.as_str()));
    assert_eq!(saved.value_id(Some("f")), Some(extra.as_str()));
    assert_eq!(saved.value_id(Some("other")), None);

    for (text, reveals) in [
        ("export T=ghp_Main0123", true),
        ("echo Second-Line-9 | cat", true),
        ("psql -U postgres", false),
        ("ls", false),
    ] {
        assert_eq!(store.reveals_secret(text).await.unwrap(), reveals, "{text}");
    }

    store
        .delete_json(EntityKind::Credential, &saved.id)
        .await
        .unwrap();
    assert!(store.get::<Credential>(&saved.id).await.is_err());
    assert!(store.secret_get(&main).await.is_err());
    assert!(store.secret_get(&extra).await.is_err());
    assert!(store.secret_get(&word).await.is_ok());
    assert!(!store.reveals_secret("ghp_Main0123").await.unwrap());
}
