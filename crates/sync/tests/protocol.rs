#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;

use common::{Cloud, Device, NOW, PASSWORD, assert_converged, place, pw};
use portopus_core::ErrorCode;
use portopus_core::model::Host;
use portopus_core::sync::SyncPhase;
use portopus_sync::{detail, export_backup, import_backup};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn never() -> CancellationToken {
    CancellationToken::new()
}

async fn pair() -> (Arc<Cloud>, Device, Device) {
    let cloud = Arc::new(Cloud::default());
    let a = Device::new(&cloud, "a").await;
    a.create().await;
    let b = Device::new(&cloud, "b").await;
    b.join().await;
    (cloud, a, b)
}

#[tokio::test]
async fn joining_merges_data_that_existed_on_both_sides() {
    let cloud = Arc::new(Cloud::default());
    let a = Device::new(&cloud, "a").await;
    let b = Device::new(&cloud, "b").await;
    a.save_host("h1", |h| h.name = "from a".into()).await;
    b.save_host("h2", |h| h.name = "from b".into()).await;
    a.create().await;
    b.join().await;
    a.sync().await.unwrap();
    assert_eq!(a.host_names().await, ["from a", "from b"]);
    assert_converged(&[&a, &b]).await;
}

#[tokio::test]
async fn storage_reveals_nothing() {
    let (cloud, a, b) = pair().await;
    a.engine.set_include_secrets(true).await.unwrap();
    a.save_host("host-identifier", |h| {
        h.name = "MY-SERVER".into();
        h.address = "203.0.113.9".into();
    })
    .await;
    a.store
        .secret_set(Some("secret-identifier"), &pw("MY-SECRET"))
        .await
        .unwrap();
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    let ids = [a.store.device_id(), b.store.device_id()];
    let objects = cloud.objects("a");
    assert!(objects.len() >= 4);
    for (name, data) in objects {
        assert!(
            name.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        );
        let mut needles = vec![
            "MY-SERVER",
            "203.0.113.9",
            "MY-SECRET",
            "host-identifier",
            "secret-identifier",
            PASSWORD,
        ];
        needles.extend(ids.iter().map(String::as_str));
        for needle in needles {
            assert!(!name.contains(needle));
            assert!(!data.windows(needle.len()).any(|w| w == needle.as_bytes()));
        }
    }
}

#[tokio::test]
async fn devices_write_only_under_their_own_prefix() {
    let (_cloud, a, b) = pair().await;
    for i in 0..3 {
        a.save_host("h", |h| h.name = format!("a{i}")).await;
        a.sync().await.unwrap();
        b.save_host("h", |h| h.name = format!("b{i}")).await;
        b.sync().await.unwrap();
    }
    let streams = |d: &Device| {
        let mut s: Vec<String> = d
            .link
            .written
            .lock()
            .unwrap()
            .iter()
            .filter(|n| !n.starts_with("meta"))
            .map(|n| n[..33].to_owned())
            .collect();
        s.sort();
        s.dedup();
        s
    };
    assert_eq!(streams(&a).len(), 1);
    assert_eq!(streams(&b).len(), 1);
    assert_ne!(streams(&a), streams(&b));
}

#[tokio::test]
async fn only_concurrent_edits_become_conflicts() {
    let (_cloud, a, b) = pair().await;
    a.save_host("h", |h| h.name = "one".into()).await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    b.save_host("h", |h| h.name = "two".into()).await;
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert!(a.store.conflicts().await.unwrap().is_empty());
    assert!(b.store.conflicts().await.unwrap().is_empty());

    // Different fields add up; on the same field there is a loser, the same on both sides.
    b.clock.fetch_add(10, Ordering::SeqCst);
    a.save_host("h", |h| {
        h.name = "loser".into();
        h.notes = "kept".into();
    })
    .await;
    b.save_host("h", |h| {
        h.name = "winner".into();
        h.address = "kept too".into();
    })
    .await;
    for d in [&a, &b, &a] {
        d.sync().await.unwrap();
    }
    assert_converged(&[&a, &b]).await;
    let h = a.store.get::<Host>("h").await.unwrap();
    assert_eq!(
        (&*h.name, &*h.notes, &*h.address),
        ("winner", "kept", "kept too")
    );
    let (ca, cb) = (
        a.store.conflicts().await.unwrap(),
        b.store.conflicts().await.unwrap(),
    );
    assert_eq!((ca.len(), cb.len()), (1, 1));
    assert_eq!(ca[0].id, cb[0].id);
    assert_eq!(ca[0].losing_value, "loser");
    a.store.restore_conflict(&ca[0].id).await.unwrap();
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    assert_eq!(b.store.get::<Host>("h").await.unwrap().name, "loser");
}

#[tokio::test]
async fn device_offline_during_compactions_catches_up() {
    let cloud = Arc::new(Cloud::default());
    let small = |o: &mut portopus_sync::SyncOptions| {
        o.compact_after = 3;
        // Forces the snapshot to have several parts.
        o.batch_bytes = 800;
    };
    let a = Device::with(&cloud, "a", 1, NOW, small).await;
    a.create().await;
    let b = Device::with(&cloud, "b", 2, NOW, small).await;
    b.join().await;
    a.save_host("gone", |h| h.name = "gone".into()).await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    // `b` stays offline, with a pending edit, through several compactions by `a`.
    b.save_host("offline", |h| h.name = "offline".into()).await;
    a.store.delete::<Host>("gone").await.unwrap();
    for i in 0..20 {
        a.save_host(&format!("h{}", i % 6), |h| h.name = format!("v{i}"))
            .await;
        a.sync().await.unwrap();
    }
    let names: Vec<String> = cloud.objects("a").into_keys().collect();
    let snapshots = names.iter().filter(|n| n.contains("-s-")).count();
    assert!(snapshots > 1, "{names:?}");
    assert!(
        !names.iter().any(|n| n.ends_with("-l-000000000001")),
        "{names:?}"
    );
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert_converged(&[&a, &b]).await;
    assert!(b.store.get::<Host>("gone").await.is_err());
    assert_eq!(
        a.store.get::<Host>("offline").await.unwrap().name,
        "offline"
    );
}

#[tokio::test]
async fn compaction_during_a_read_is_tolerated() {
    let cloud = Arc::new(Cloud::default());
    let a = Arc::new(Device::with(&cloud, "a", 1, NOW, |o| o.compact_after = 5).await);
    a.create().await;
    let b = Device::new(&cloud, "b").await;
    b.join().await;
    for i in 0..3 {
        a.save_host(&format!("h{i}"), |h| h.name = format!("v{i}"))
            .await;
        a.sync().await.unwrap();
    }
    // Between `b`'s listing and read, `a` compacts and deletes what was listed.
    let writer = a.clone();
    *b.link.before_get.lock().unwrap() = Some(Box::new(move || {
        Box::pin(async move {
            for i in 3..6 {
                writer
                    .save_host(&format!("h{i}"), |h| h.name = format!("v{i}"))
                    .await;
                writer.sync().await.unwrap();
            }
        })
    }));
    b.sync().await.unwrap();
    assert!(cloud.objects("a").keys().any(|n| n.contains("-s-")));
    assert_converged(&[&a, &b]).await;
}

#[tokio::test]
async fn secrets_travel_only_after_opting_in() {
    let (cloud, a, b) = pair().await;
    let id = a.store.secret_set(None, &pw("hunter2")).await.unwrap();
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    assert!(b.store.secret_get(&id).await.is_err());

    a.engine.set_include_secrets(true).await.unwrap();
    assert!(a.engine.status().borrow().include_secrets);
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    assert_eq!(b.store.secret_get(&id).await.unwrap().expose(), "hunter2");

    // Without the option on `b`, its secret remains local.
    let mine = b.store.secret_set(None, &pw("mine")).await.unwrap();
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert!(a.store.secret_get(&mine).await.is_err());
    drop(cloud);
}

#[tokio::test]
async fn configure_and_join_report_what_to_do() {
    let cloud = Arc::new(Cloud::default());
    let a = Device::new(&cloud, "a").await;
    let err = a.engine.join(place("a"), pw("x"), &never()).await;
    assert_eq!(
        err.unwrap_err().detail.as_deref(),
        Some(detail::REPOSITORY_MISSING)
    );
    assert!(!a.engine.is_configured().await.unwrap());
    a.create().await;
    // Repeating the setup of the same place only updates the credentials.
    a.engine
        .configure(place("a"), false, &never())
        .await
        .unwrap();

    let b = Device::new(&cloud, "b").await;
    let err = b.engine.configure(place("a"), false, &never()).await;
    let err = err.unwrap_err();
    assert_eq!(err.code, ErrorCode::AlreadyExists);
    assert_eq!(err.detail.as_deref(), Some(detail::REPOSITORY_EXISTS));
    let err = b.engine.join(place("a"), pw("wrong"), &never()).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::WrongPassword);
    assert!(b.engine.sync_once(&never()).await.is_err());

    a.engine.disable().await.unwrap();
    assert!(matches!(a.engine.status().borrow().phase, SyncPhase::Off));
    b.join().await;
}

#[tokio::test]
async fn password_change_reaches_the_storage() {
    let (cloud, a, b) = pair().await;
    a.store
        .change_password(pw(PASSWORD), pw("changed"))
        .await
        .unwrap();
    a.sync().await.unwrap();
    let metas = cloud
        .objects("a")
        .into_keys()
        .filter(|n| n.starts_with("meta"))
        .count();
    assert_eq!(metas, 1, "the old envelope must be gone");
    // Whoever was already in does not notice; whoever joins uses the new password.
    b.save_host("h", |h| h.name = "x".into()).await;
    b.sync().await.unwrap();
    let c = Device::new(&cloud, "c").await;
    let err = c.engine.join(place("a"), pw(PASSWORD), &never()).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::WrongPassword);
    c.engine
        .join(place("a"), pw("changed"), &never())
        .await
        .unwrap();
    c.sync().await.unwrap();
    assert_eq!(c.host_names().await, ["x"]);
}

#[tokio::test]
async fn key_rotation_locks_others_out_until_they_rejoin() {
    let (cloud, a, b) = pair().await;
    a.save_host("h", |h| h.name = "x".into()).await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    let before = cloud.objects("a");
    b.save_host("pending", |h| h.name = "pending".into()).await;

    let err = a.engine.rotate_key(pw("wrong"), &never()).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::WrongPassword);
    a.engine.rotate_key(pw(PASSWORD), &never()).await.unwrap();
    let after = cloud.objects("a");
    assert!(before.keys().all(|n| !after.contains_key(n)));

    let err = b.sync().await.unwrap_err();
    assert_eq!(err.detail.as_deref(), Some(detail::KEY_ROTATED));
    assert!(matches!(
        b.engine.status().borrow().phase,
        SyncPhase::Failed { .. }
    ));
    b.join().await;
    a.sync().await.unwrap();
    assert_eq!(a.host_names().await, ["pending", "x"]);
    assert_converged(&[&a, &b]).await;
}

#[tokio::test]
async fn interrupted_rotation_is_finished_later() {
    // On each attempt the crash happens at a different point.
    for seed in 1..25 {
        let cloud = Arc::new(Cloud::default());
        let mut a = Device::with(&cloud, "a", seed, NOW, |_| {}).await;
        a.create().await;
        a.save_host("h", |h| h.name = "x".into()).await;
        a.link.fault_rate.store(15, Ordering::SeqCst);
        let token = never();
        *a.link.crash.lock().unwrap() = token.clone();
        let _ = a.engine.rotate_key(pw(PASSWORD), &token).await;
        a.link.fault_rate.store(0, Ordering::SeqCst);
        a.restart().await;
        a.sync().await.unwrap();
        a.sync().await.unwrap();
        let b = Device::new(&cloud, "b").await;
        b.join().await;
        assert_eq!(b.host_names().await, ["x"], "seed {seed}");
    }
}

#[tokio::test]
async fn removing_a_device_keeps_its_data() {
    let (cloud, a, b) = pair().await;
    b.save_host("h", |h| h.name = "by b".into()).await;
    b.sync().await.unwrap();
    let list = a.engine.devices(&never()).await.unwrap();
    assert_eq!(list.len(), 2);
    assert!(list[0].current && list[0].name == "a");
    assert_eq!(list[1].name, "b");

    let own = a.store.device_id();
    assert!(a.engine.remove_device(&own, &never()).await.is_err());
    let target = b.store.device_id();
    a.engine.remove_device(&target, &never()).await.unwrap();
    assert_eq!(a.engine.devices(&never()).await.unwrap().len(), 1);
    let err = b.sync().await.unwrap_err();
    assert_eq!(err.detail.as_deref(), Some(detail::DEVICE_REMOVED));

    let c = Device::new(&cloud, "c").await;
    c.join().await;
    assert_eq!(c.host_names().await, ["by b"]);

    b.save_host("h2", |h| h.name = "later".into()).await;
    b.join().await;
    a.sync().await.unwrap();
    assert_eq!(a.host_names().await, ["by b", "later"]);
    assert_eq!(a.engine.devices(&never()).await.unwrap().len(), 3);
}

#[tokio::test]
async fn interrupted_removal_is_finished_later() {
    for seed in 1..25 {
        let cloud = Arc::new(Cloud::default());
        let mut a = Device::with(&cloud, "a", seed, NOW, |_| {}).await;
        a.create().await;
        let b = Device::new(&cloud, "b").await;
        b.join().await;
        b.save_host("h", |h| h.name = "by b".into()).await;
        b.sync().await.unwrap();
        let target = b.store.device_id();
        a.link.fault_rate.store(15, Ordering::SeqCst);
        let token = never();
        *a.link.crash.lock().unwrap() = token.clone();
        let _ = a.engine.remove_device(&target, &token).await;
        a.link.fault_rate.store(0, Ordering::SeqCst);
        a.restart().await;
        a.sync().await.unwrap();
        let c = Device::new(&cloud, "c").await;
        c.join().await;
        assert_eq!(c.host_names().await, ["by b"], "seed {seed}");
    }
}

#[tokio::test]
async fn migration_moves_everything_and_warns_the_others() {
    let (cloud, a, b) = pair().await;
    b.save_host("h", |h| h.name = "only on storage".into())
        .await;
    b.sync().await.unwrap();
    a.engine
        .configure(place("new"), true, &never())
        .await
        .unwrap();
    a.sync().await.unwrap();
    assert_eq!(a.host_names().await, ["only on storage"]);
    b.save_host("h2", |h| h.name = "pending".into()).await;
    let err = b.sync().await.unwrap_err();
    assert_eq!(err.detail.as_deref(), Some(detail::MOVED));
    b.engine
        .join(place("new"), pw(PASSWORD), &never())
        .await
        .unwrap();
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert_eq!(a.host_names().await, ["only on storage", "pending"]);
    // Back to the abandoned place: it becomes a new repository.
    a.engine
        .configure(place("a"), true, &never())
        .await
        .unwrap();
    a.sync().await.unwrap();
    b.join().await;
    assert_converged(&[&a, &b]).await;
    drop(cloud);
}

#[tokio::test]
async fn newer_format_stops_without_touching_anything() {
    let (cloud, a, b) = pair().await;
    a.save_host("h", |h| h.name = "x".into()).await;
    a.sync().await.unwrap();
    let mut name = cloud
        .objects("a")
        .into_keys()
        .rfind(|n| n.contains("-l-"))
        .unwrap();
    name.replace_range(name.len() - 12.., "000000000002");
    // The next item in someone's log was written by a version that changed the format.
    let stream = &name[..33];
    let last = cloud
        .objects("a")
        .into_keys()
        .filter(|n| n.starts_with(stream) && n.contains("-l-"))
        .count();
    let next = format!("{stream}-l-{:012}", last + 1);
    cloud.insert("a", &next, b"HDK\x02\x02future".to_vec());
    let reader = if a.link.written.lock().unwrap()[1].starts_with(stream) {
        &b
    } else {
        &a
    };
    let before = cloud.objects("a");
    for _ in 0..2 {
        let err = reader.sync().await.unwrap_err();
        assert_eq!(err.code, ErrorCode::NewerFormat);
    }
    assert_eq!(cloud.objects("a"), before);

    let c = Device::new(&cloud, "c").await;
    cloud.insert(
        "a",
        "meta-0000000099-0011223344556677",
        br#"{"format":2,"minReader":2}"#.to_vec(),
    );
    let err = c.engine.join(place("a"), pw(PASSWORD), &never()).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::NewerFormat);
}

#[tokio::test]
async fn damaged_object_blocks_only_its_own_log() {
    let (cloud, a, b) = pair().await;
    let c = Device::new(&cloud, "c").await;
    c.join().await;
    a.save_host("ha", |h| h.name = "from a".into()).await;
    a.sync().await.unwrap();
    b.save_host("hb", |h| h.name = "from b".into()).await;
    b.sync().await.unwrap();
    let name = b.link.written.lock().unwrap().last().unwrap().clone();
    let good = cloud.objects("a")[&name].clone();
    let mut bad = good.clone();
    *bad.last_mut().unwrap() ^= 1;
    cloud.insert("a", &name, bad);
    c.save_host("hc", |h| h.name = "from c".into()).await;
    assert_eq!(c.sync().await.unwrap_err().code, ErrorCode::Corrupted);
    assert_eq!(c.host_names().await, ["from a", "from c"]);
    a.sync().await.unwrap_err();
    assert_eq!(a.host_names().await, ["from a", "from c"]);
    cloud.insert("a", &name, good);
    c.sync().await.unwrap();
    assert_eq!(c.host_names().await, ["from a", "from b", "from c"]);
}

#[tokio::test]
async fn copied_database_gets_its_own_identity() {
    let (cloud, a, b) = pair().await;
    a.save_host("h", |h| h.name = "x".into()).await;
    a.sync().await.unwrap();
    // Copy of `a`'s database on another machine: same device, same prefix.
    let mut copy = Device::new(&cloud, "copy").await;
    a.store.close().await;
    copy.store.close().await;
    for file in std::fs::read_dir(copy.dir.path()).unwrap() {
        std::fs::remove_file(file.unwrap().path()).unwrap();
    }
    std::fs::copy(
        a.dir.path().join("deck.db"),
        copy.dir.path().join("deck.db"),
    )
    .unwrap();
    let mut a = a;
    a.restart().await;
    copy.restart().await;
    assert_eq!(a.store.device_id(), copy.store.device_id());

    a.save_host("ha", |h| h.name = "original".into()).await;
    copy.save_host("hc", |h| h.name = "copy".into()).await;
    a.sync().await.unwrap();
    copy.sync().await.unwrap();
    assert_ne!(a.store.device_id(), copy.store.device_id());
    for d in [&a, &b, &copy] {
        d.sync().await.unwrap();
        assert_eq!(d.host_names().await, ["copy", "original", "x"]);
    }
    assert_converged(&[&a, &b, &copy]).await;
}

#[tokio::test]
async fn cancelling_returns_promptly_and_keeps_pending_work() {
    let (_cloud, a, b) = pair().await;
    a.save_host("h", |h| h.name = "x".into()).await;
    let token = never();
    token.cancel();
    let err = a.engine.sync_once(&token).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::Cancelled);
    assert!(matches!(a.engine.status().borrow().phase, SyncPhase::Idle));
    assert_eq!(a.store.pending_ops().await.unwrap(), 1);
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    assert_eq!(b.host_names().await, ["x"]);
}

async fn eventually(what: &str, mut check: impl AsyncFnMut() -> bool) {
    for _ in 0..200 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("did not happen: {what}");
}

#[tokio::test]
async fn scheduler_reacts_to_changes_unlocking_and_requests() {
    let (_cloud, a, b) = pair().await;
    let _a = a.engine.start(Duration::from_millis(60));
    let b_scheduler = b.engine.start(Duration::from_millis(60));
    // A local change is sent on its own; `b` receives when asked.
    a.save_host("h", |h| h.name = "auto".into()).await;
    eventually("automatic send", async || {
        a.store.pending_ops().await.unwrap() == 0
    })
    .await;
    b.engine.request_sync();
    eventually("receiving", async || b.host_names().await == ["auto"]).await;
    // The status comes out at the end of the round, after the outbox has already emptied in the
    // database.
    eventually("status final", async || {
        let status = a.engine.status().borrow().clone();
        status.last_sync.is_some()
            && status.pending_ops == 0
            && matches!(status.phase, SyncPhase::Idle)
    })
    .await;
    assert_eq!(a.engine.status().borrow().provider.as_deref(), Some("a"));

    // Locked, it neither syncs nor reports an error; on unlocking, it resumes.
    b.store.lock();
    b.engine.request_sync();
    a.save_host("h", |h| h.name = "second".into()).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!matches!(
        b.engine.status().borrow().phase,
        SyncPhase::Failed { .. }
    ));
    // Ensures there is something to receive: `b` only tries once on unlocking.
    eventually("second upload", async || {
        a.store.pending_ops().await.unwrap() == 0
    })
    .await;
    b.store.unlock(pw(PASSWORD)).await.unwrap();
    eventually("resumption", async || b.host_names().await == ["second"]).await;

    // Dropping ends it.
    drop(b_scheduler);
    b.save_host("h", |h| h.name = "third".into()).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(b.store.pending_ops().await.unwrap(), 1);
}

#[tokio::test]
async fn backup_file_round_trip() {
    let cloud = Arc::new(Cloud::default());
    let a = Device::new(&cloud, "a").await;
    a.save_host("h", |h| h.name = "BACKUPNAME".into()).await;
    let secret = a.store.secret_set(None, &pw("s3cret")).await.unwrap();
    let path = a.dir.path().join("deck.hdbackup");
    export_backup(&a.store, &path, pw("file password"))
        .await
        .unwrap();
    export_backup(&a.store, &path, pw("file password"))
        .await
        .unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert!(!bytes.windows(10).any(|w| w == b"BACKUPNAME"));

    let b = Device::new(&cloud, "b").await;
    let err = import_backup(&b.store, &path, pw("nope")).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::WrongPassword);
    assert_eq!(
        import_backup(&b.store, &path, pw("file password"))
            .await
            .unwrap(),
        2
    );
    assert_eq!(b.host_names().await, ["BACKUPNAME"]);
    assert_eq!(
        b.store.secret_get(&secret).await.unwrap().expose(),
        "s3cret"
    );
}

/// Tauri commands require `Send` futures; here it only has to compile.
#[tokio::test]
async fn operations_can_run_in_tauri_commands() {
    fn send<T: Send>(_: T) {}
    let cloud = Arc::new(Cloud::default());
    let a = Device::new(&cloud, "a").await;
    let token = never();
    send(a.engine.configure(place("a"), true, &token));
    send(a.engine.join(place("a"), pw("x"), &token));
    send(a.engine.sync_once(&token));
    send(a.engine.devices(&token));
    send(a.engine.remove_device("x", &token));
    send(a.engine.rotate_key(pw("x"), &token));
    send(a.engine.disable());
    send(a.store.save(&Host::default()));
    send(
        a.store
            .save_json(portopus_core::model::EntityKind::Host, "x".into()),
    );
    send(a.store.set_keymap(&portopus_core::model::Keymap::default()));
    send(a.store.change_password(pw("a"), pw("b")));
    send(a.store.restore_conflict("x"));
    send(export_backup(&a.store, a.dir.path(), pw("x")));
    send(import_backup(&a.store, a.dir.path(), pw("x")));
}
