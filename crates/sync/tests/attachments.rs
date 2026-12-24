//! Contents of attachments (ADR 0071) with several devices: interruptions, removal, key rotation,
//! migration and garbage.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;

use common::{Cloud, Device, Link, NOW, PASSWORD, assert_converged, place, pw};
use futures::StreamExt;
use hostdeck_core::notes::{Note, NoteFile, NoteRecord, Notebook};
use hostdeck_core::sync::SyncPhase;
use hostdeck_core::{ErrorCode, Result};
use hostdeck_sync::{export_backup, import_backup};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio_util::sync::CancellationToken;

const DAY: u64 = 24 * 60 * 60 * 1000;
const PART: usize = 1000;

fn never() -> CancellationToken {
    CancellationToken::new()
}

async fn device(cloud: &Arc<Cloud>, name: &str) -> Device {
    Device::with(cloud, name, 7, NOW, |o| o.blob_part_bytes = PART).await
}

async fn pair() -> (Arc<Cloud>, Device, Device) {
    let cloud = Arc::new(Cloud::default());
    let a = device(&cloud, "a").await;
    a.create().await;
    let b = device(&cloud, "b").await;
    b.join().await;
    (cloud, a, b)
}

/// Every byte value, with a size that is not a multiple of the part.
fn bytes(seed: u8, len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 7) as u8 ^ seed).collect()
}

fn blobs(cloud: &Cloud, at: &str) -> Vec<String> {
    let names = cloud.objects(at).into_keys();
    names.filter(|n| n.contains("-b-")).collect()
}

async fn purge(d: &Device, id: &str) {
    let file = d.store.get::<NoteFile>(id).await.unwrap();
    d.store
        .notes_delete(&[NoteRecord::File(file)])
        .await
        .unwrap();
}

async fn purge_note(d: &Device, id: &str) {
    let note = d.store.get::<Note>(id).await.unwrap();
    d.store
        .notes_delete(&[NoteRecord::Note(note)])
        .await
        .unwrap();
}

#[tokio::test]
async fn contents_travel_in_parts_and_only_once() {
    let (cloud, a, b) = pair().await;
    let sizes = [0, 1, PART, 2 * PART + 1];
    for (i, size) in sizes.iter().enumerate() {
        a.add_file(&format!("f{i}"), &bytes(i as u8, *size)).await;
    }
    // Four records and four contents.
    a.engine.refresh_status().await.unwrap();
    assert_eq!(a.engine.status().borrow().pending_ops, 8);
    a.sync().await.unwrap();
    assert_eq!(a.engine.status().borrow().pending_ops, 0);
    assert_eq!(blobs(&cloud, "a").len(), 1 + 1 + 1 + 3);
    b.sync().await.unwrap();
    for (i, size) in sizes.iter().enumerate() {
        let data = b.read_file(&format!("f{i}")).await;
        assert_eq!(data, Some(bytes(i as u8, *size)));
    }
    let before = blobs(&cloud, "a");
    for d in [&a, &b, &a] {
        assert_eq!(d.sync().await.unwrap().sent, 0);
        assert_eq!(d.store.pending_blobs().await.unwrap(), 0);
    }
    assert_eq!(blobs(&cloud, "a"), before);
    for data in cloud.objects("a").values() {
        let plain = bytes(3, 2 * PART + 1);
        assert!(!data.windows(32).any(|w| w == &plain[..32]));
    }
}

#[tokio::test]
async fn a_missing_content_waits_without_failing() {
    let (cloud, a, b) = pair().await;
    *a.link.deny.lock().unwrap() = Some("-b-");
    a.add_file("f", &bytes(1, 2500)).await;
    assert_eq!(a.sync().await.unwrap_err().code, ErrorCode::Network);
    // The records did not wait for it.
    b.sync().await.unwrap();
    assert_eq!(b.read_file("f").await, None);
    assert!(matches!(b.engine.status().borrow().phase, SyncPhase::Idle));
    a.engine.refresh_status().await.unwrap();
    assert_eq!(a.engine.status().borrow().pending_ops, 1);

    // Nor does an upload that stopped halfway count as a content.
    *a.link.deny.lock().unwrap() = Some("-00002-00003");
    a.sync().await.unwrap_err();
    assert_eq!(blobs(&cloud, "a").len(), 2);
    b.sync().await.unwrap();
    assert_eq!(b.read_file("f").await, None);

    // The retry only sends what is missing: of what is there, it checks the last part.
    *a.link.deny.lock().unwrap() = None;
    a.link.written.lock().unwrap().clear();
    a.sync().await.unwrap();
    let written = a.link.written.lock().unwrap().clone();
    assert!(!written.iter().any(|n| n.ends_with("-00000-00003")));
    b.sync().await.unwrap();
    assert_eq!(b.read_file("f").await, Some(bytes(1, 2500)));
}

#[tokio::test]
async fn a_damaged_content_is_reported_and_blocks_nothing() {
    let (cloud, a, b) = pair().await;
    a.add_file("bad", &bytes(1, 2500)).await;
    a.add_file("good", &bytes(2, 2500)).await;
    a.save_host("h", |h| h.name = "from a".into()).await;
    a.sync().await.unwrap();
    let id = a.store.get::<NoteFile>("bad").await.unwrap().content_id;
    let name = blobs(&cloud, "a")
        .into_iter()
        .find(|n| n.contains(&id) && n.ends_with("-00001-00003"))
        .unwrap();
    let intact = cloud.objects("a")[&name].clone();
    cloud.insert("a", &name, intact[..intact.len() / 2].to_vec());
    b.save_host("h2", |h| h.name = "from b".into()).await;
    assert_eq!(b.sync().await.unwrap_err().code, ErrorCode::Corrupted);
    assert!(matches!(
        b.engine.status().borrow().phase,
        SyncPhase::Failed { .. }
    ));
    assert_eq!(b.host_names().await, ["from a", "from b"]);
    assert_eq!(b.read_file("bad").await, None);
    assert_eq!(b.read_file("good").await, Some(bytes(2, 2500)));
    a.sync().await.unwrap();
    assert_eq!(a.host_names().await, ["from a", "from b"]);

    // It does not prevent rotating the key either, and whoever has it sends it again.
    b.engine.rotate_key(pw(PASSWORD), &never()).await.unwrap();
    a.join().await;
    b.sync().await.unwrap();
    assert_eq!(b.read_file("bad").await, Some(bytes(1, 2500)));
}

#[tokio::test]
async fn a_content_that_does_not_match_its_record_is_refused() {
    let (_cloud, a, b) = pair().await;
    let mut file = a.add_file("f", &bytes(1, 2500)).await;
    file.sha256 = "0".repeat(64);
    a.store.save(&file).await.unwrap();
    a.sync().await.unwrap();
    for _ in 0..2 {
        assert_eq!(b.sync().await.unwrap_err().code, ErrorCode::Corrupted);
        assert_eq!(b.read_file("f").await, None);
    }
}

#[tokio::test]
async fn records_do_not_wait_for_many_attachments() {
    let (_cloud, a, b) = pair().await;
    for i in 0..4 {
        a.add_file(&format!("f{i}"), &bytes(i, 2500)).await;
    }
    // Something is edited while the first attachment is being sent.
    let store = a.store.clone();
    *a.link.before_put.lock().unwrap() = Some((
        "-b-",
        Box::new(move || {
            Box::pin(async move {
                let host = hostdeck_core::model::Host {
                    name: "meanwhile".into(),
                    ..Default::default()
                };
                store.save(&host).await.unwrap();
            })
        }),
    ));
    a.sync().await.unwrap();
    let written = a.link.written.lock().unwrap().clone();
    let record = written.iter().rposition(|n| n.contains("-l-")).unwrap();
    let last = written.iter().rposition(|n| n.contains("-b-")).unwrap();
    assert!(record < last, "{written:?}");
    b.sync().await.unwrap();
    assert_eq!(b.host_names().await, ["meanwhile"]);
    assert_eq!(b.read_file("f3").await, Some(bytes(3, 2500)));
}

#[tokio::test]
async fn unused_contents_are_deleted_only_after_the_grace_period() {
    let (cloud, a, b) = pair().await;
    let file = a.add_file("f", &bytes(1, 2500)).await;
    a.add_file("kept", &bytes(2, 10)).await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    // The trash still uses it.
    let mut trashed = file.clone();
    trashed.trashed_at = Some(1);
    a.store.save(&trashed).await.unwrap();
    for d in [&a, &b] {
        d.clock.fetch_add(40 * DAY, Ordering::SeqCst);
        d.sync().await.unwrap();
    }
    assert_eq!(blobs(&cloud, "a").len(), 4);

    purge(&b, "f").await;
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert!(a.store.has_blob(&file.content_id).await.unwrap());
    a.clock.fetch_add(29 * DAY, Ordering::SeqCst);
    a.sync().await.unwrap();
    assert_eq!(blobs(&cloud, "a").len(), 4);
    a.clock.fetch_add(2 * DAY, Ordering::SeqCst);
    a.sync().await.unwrap();
    assert_eq!(blobs(&cloud, "a").len(), 1);
    assert!(!a.store.has_blob(&file.content_id).await.unwrap());
    assert_eq!(a.read_file("kept").await, Some(bytes(2, 10)));
}

#[tokio::test]
async fn a_record_that_comes_back_recovers_its_content() {
    let (cloud, a, b) = pair().await;
    let file = a.add_file("f", &bytes(1, 2500)).await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    // `b` is offline for longer than the grace period, with a pending edit newer than the deletion.
    purge(&a, "f").await;
    assert!(!a.store.has_blob(&file.content_id).await.unwrap());
    b.clock.fetch_add(DAY, Ordering::SeqCst);
    let mut renamed = file.clone();
    renamed.name = "renamed".into();
    b.store.save(&renamed).await.unwrap();
    a.sync().await.unwrap();
    a.clock.fetch_add(31 * DAY, Ordering::SeqCst);
    a.sync().await.unwrap();
    assert!(blobs(&cloud, "a").is_empty());
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert_eq!(a.read_file("f").await, Some(bytes(1, 2500)));
    assert_eq!(a.store.get::<NoteFile>("f").await.unwrap().name, "renamed");
}

#[tokio::test]
async fn removing_a_device_copies_what_only_it_had() {
    let (cloud, a, b) = pair().await;
    let c = device(&cloud, "c").await;
    c.join().await;
    b.add_file("f", &bytes(1, 2500)).await;
    b.sync().await.unwrap();
    // `a` knows the record, but never got the content.
    let good = cloud.objects("a");
    for name in blobs(&cloud, "a") {
        cloud.insert("a", &name, b"broken".to_vec());
    }
    a.sync().await.unwrap_err();
    let target = b.store.device_id();
    let writer = cloud.clone();
    *a.link.before_put.lock().unwrap() = Some((
        "-r-",
        Box::new(move || {
            Box::pin(async move {
                for (name, data) in good {
                    writer.insert("a", &name, data);
                }
            })
        }),
    ));
    a.engine.remove_device(&target, &never()).await.unwrap();
    let streams: BTreeSet<String> = blobs(&cloud, "a")
        .iter()
        .map(|n| n[17..33].to_owned())
        .collect();
    assert_eq!(streams.len(), 1);
    assert_eq!(blobs(&cloud, "a").len(), 3);
    a.sync().await.unwrap();
    c.sync().await.unwrap();
    for d in [&a, &c] {
        assert_eq!(d.read_file("f").await, Some(bytes(1, 2500)));
    }
}

#[tokio::test]
async fn removal_also_applies_what_came_after_a_damaged_item() {
    let (cloud, a, b) = pair().await;
    for i in 0..3 {
        b.save_host(&format!("h{i}"), |h| h.name = format!("v{i}"))
            .await;
        b.sync().await.unwrap();
    }
    let written = b.link.written.lock().unwrap().clone();
    let logs: Vec<_> = written.iter().filter(|n| n.contains("-l-")).collect();
    cloud.insert("a", logs[logs.len() - 2], b"broken".to_vec());
    a.sync().await.unwrap_err();
    assert_eq!(a.host_names().await, ["v0"]);
    let target = b.store.device_id();
    a.engine.remove_device(&target, &never()).await.unwrap();
    a.sync().await.unwrap();
    assert_eq!(a.host_names().await, ["v0", "v2"]);
}

#[tokio::test]
async fn rotation_saves_a_content_that_is_only_in_the_old_epoch() {
    let (cloud, a, b) = pair().await;
    *b.link.deny.lock().unwrap() = Some("-b-");
    b.add_file("f", &bytes(1, 2500)).await;
    b.sync().await.unwrap_err();
    // `b` finishes the upload after `a` read everything and before the new key is in force.
    *b.link.deny.lock().unwrap() = None;
    let b = Arc::new(b);
    let writer = b.clone();
    *a.link.before_put.lock().unwrap() = Some((
        "meta",
        Box::new(move || {
            Box::pin(async move {
                writer.sync().await.unwrap();
            })
        }),
    ));
    a.engine.rotate_key(pw(PASSWORD), &never()).await.unwrap();
    let epochs: BTreeSet<String> = cloud
        .objects("a")
        .into_keys()
        .filter(|n| !n.starts_with("meta"))
        .map(|n| n[..16].to_owned())
        .collect();
    assert_eq!(epochs.len(), 1);
    a.sync().await.unwrap();
    assert_eq!(a.read_file("f").await, Some(bytes(1, 2500)));
    let c = device(&cloud, "c").await;
    c.join().await;
    assert_eq!(c.read_file("f").await, Some(bytes(1, 2500)));
}

#[tokio::test]
async fn a_new_identity_keeps_the_contents() {
    let (cloud, a, b) = pair().await;
    a.add_file("f", &bytes(1, 2500)).await;
    a.sync().await.unwrap();
    // Someone else wrote to the stream of `a`.
    let names = cloud.objects("a").into_keys();
    let mut log = names.filter(|n| n.contains("-l-")).collect::<Vec<_>>();
    let own = a.link.written.lock().unwrap().clone();
    log.retain(|n| own.contains(n));
    let next = format!("{}-l-{:012}", &log[0][..33], 90);
    cloud.insert("a", &next, b"other".to_vec());
    let device = a.store.device_id();
    a.sync().await.unwrap();
    assert_ne!(a.store.device_id(), device);
    a.add_file("g", &bytes(2, 10)).await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    assert_eq!(b.read_file("f").await, Some(bytes(1, 2500)));
    assert_eq!(b.read_file("g").await, Some(bytes(2, 10)));
}

/// Runs `operation` once for each point where it can be interrupted, in each way, and checks that
/// afterwards everything is still there for whoever joins.
async fn at_every_step<F>(
    operation: impl Fn(Arc<Device>, String) -> F + Clone + Send + Sync + 'static,
) where
    F: Future<Output = Result<()>> + Send,
{
    let mut kinds = Vec::new();
    for kind in 0..Link::INTERRUPTIONS {
        let operation = operation.clone();
        kinds.push(tokio::spawn(async move {
            // Mostly waiting for the disk: several steps at once.
            let mut results = futures::stream::iter(0..)
                .map(|step| interrupted_at(&operation, step, kind))
                .buffered(6);
            let mut steps = 0;
            while results.next().await == Some(true) {
                steps += 1;
            }
            assert!(steps > 5, "only {steps} steps");
        }));
    }
    for kind in kinds {
        kind.await.unwrap();
    }
}

async fn interrupted_at<F>(
    operation: &impl Fn(Arc<Device>, String) -> F,
    step: usize,
    kind: usize,
) -> bool
where
    F: Future<Output = Result<()>>,
{
    let (cloud, a, b) = pair().await;
    a.add_file("fa", &bytes(1, 1500)).await;
    a.sync().await.unwrap();
    b.add_file("fb", &bytes(2, 1500)).await;
    b.save_note("n", |n| n.body = "text".into()).await;
    b.sync().await.unwrap();
    // Still to be sent when the operation starts.
    a.add_file("new", &bytes(3, 1500)).await;

    a.link.interrupt(step, kind);
    let a = Arc::new(a);
    let result = operation(a.clone(), b.store.device_id()).await;
    let finished = a.link.uninterrupt();
    if finished {
        result.unwrap();
    }
    let mut a = Arc::into_inner(a).unwrap();
    a.restart().await;
    a.sync().await.unwrap();
    a.sync().await.unwrap();
    let context = format!("step {step}, kind {kind}");
    let at = a.engine.status().borrow().provider.clone().unwrap();
    // `b` never comes back: what it had must be in the storage.
    let c = device(&cloud, "c").await;
    c.engine
        .join(place(&at), pw(PASSWORD), &never())
        .await
        .unwrap();
    c.sync().await.unwrap_or_else(|e| panic!("{context}: {e}"));
    for d in [&a, &c] {
        for (id, seed) in [("fa", 1), ("fb", 2), ("new", 3)] {
            let data = d.read_file(id).await;
            assert_eq!(data, Some(bytes(seed, 1500)), "{context}: {id}");
        }
        assert_eq!(d.store.get::<Note>("n").await.unwrap().body, "text");
        assert_eq!(d.store.pending_blobs().await.unwrap(), 0, "{context}");
    }
    assert_converged(&[&a, &c]).await;
    !finished
}

fn token(d: &Device) -> CancellationToken {
    let token = never();
    *d.link.crash.lock().unwrap() = token.clone();
    token
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_interrupted_synchronization_loses_no_content() {
    at_every_step(|a, _| async move { a.sync().await.map(drop) }).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_interrupted_removal_loses_no_content() {
    at_every_step(|a, b| async move { a.engine.remove_device(&b, &token(&a)).await }).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_interrupted_rotation_loses_no_content() {
    at_every_step(|a, _| async move { a.engine.rotate_key(pw(PASSWORD), &token(&a)).await }).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_interrupted_migration_loses_no_content() {
    at_every_step(|a, _| async move {
        a.engine.configure(place("new"), true, &token(&a)).await?;
        a.sync().await.map(drop)
    })
    .await;
}

#[tokio::test]
async fn concurrent_texts_become_one_conflict() {
    let (_cloud, a, b) = pair().await;
    a.save_note("n", |n| n.body = "first".into()).await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    b.clock.fetch_add(1000, Ordering::SeqCst);
    a.save_note("n", |n| n.body = "loser".into()).await;
    b.save_note("n", |n| n.body = "winner".into()).await;
    for d in [&a, &b, &a] {
        d.sync().await.unwrap();
    }
    assert_converged(&[&a, &b]).await;
    for d in [&a, &b] {
        let conflicts = d.store.conflicts().await.unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].field, "body");
        assert_eq!(conflicts[0].losing_value, "loser");
    }
    let id = b.store.conflicts().await.unwrap()[0].id.clone();
    b.store.restore_conflict(&id).await.unwrap();
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert_eq!(a.store.get::<Note>("n").await.unwrap().body, "loser");
}

#[tokio::test]
async fn trash_and_deletion_never_lose_a_concurrent_edit() {
    let (_cloud, a, b) = pair().await;
    for id in ["edited", "renamed", "restored"] {
        a.save_note(id, |n| {
            n.body = "text".into();
            n.trashed_at = (id == "restored").then_some(1);
        })
        .await;
    }
    a.sync().await.unwrap();
    b.sync().await.unwrap();

    // Trash against edit: both apply, without a conflict.
    a.save_note("edited", |n| n.trashed_at = Some(5)).await;
    b.save_note("edited", |n| n.body = "more text".into()).await;
    // Deletion against a later edit of another field: the note stays, with its text.
    purge_note(&a, "renamed").await;
    b.clock.fetch_add(1000, Ordering::SeqCst);
    b.save_note("renamed", |n| n.name = "new name".into()).await;
    for d in [&a, &b, &a] {
        d.sync().await.unwrap();
    }
    assert_converged(&[&a, &b]).await;
    let edited = a.store.get::<Note>("edited").await.unwrap();
    assert_eq!((&*edited.body, edited.trashed_at), ("more text", Some(5)));
    let renamed = a.store.get::<Note>("renamed").await.unwrap();
    assert_eq!((&*renamed.body, &*renamed.name), ("text", "new name"));
    assert!(a.store.conflicts().await.unwrap().is_empty());
    assert!(b.store.conflicts().await.unwrap().is_empty());

    // Deletion newer than a restore from the trash: it wins, and whoever restored gets the text.
    b.save_note("restored", |n| n.trashed_at = None).await;
    a.clock.fetch_add(5000, Ordering::SeqCst);
    purge_note(&a, "restored").await;
    for d in [&a, &b, &a] {
        d.sync().await.unwrap();
    }
    assert!(b.store.get::<Note>("restored").await.is_err());
    let conflicts = b.store.conflicts().await.unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].losing_value, "text");
    b.store.restore_conflict(&conflicts[0].id).await.unwrap();
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    let back = a.store.get::<Note>("restored").await.unwrap();
    assert_eq!((&*back.body, back.trashed_at), ("text", None));
}

#[tokio::test]
async fn backup_carries_attachments_and_detects_any_damage() {
    let cloud = Arc::new(Cloud::default());
    let a = device(&cloud, "a").await;
    // More than one piece.
    let large = bytes(5, 2_500_000);
    a.add_file("large", &large).await;
    a.add_file("empty", &[]).await;
    a.save_note("n", |n| n.body = "BACKUPBODY".into()).await;
    a.save_note("n", |n| n.body = "BACKUPBODY 2".into()).await;
    assert_eq!(a.store.note_versions("n").await.unwrap().len(), 1);
    let path = a.dir.path().join("deck.hdbackup");
    export_backup(&a.store, &path, pw("file password"))
        .await
        .unwrap();
    let data = std::fs::read(&path).unwrap();
    assert_eq!(&data[..5], b"HDBK\x02");
    assert!(!data.windows(10).any(|w| w == b"BACKUPBODY"));

    let b = device(&cloud, "b").await;
    let broken = b.dir.path().join("broken.hdbackup");
    // Frames start after the envelope: `size | sealed`.
    let mut frames = vec![9 + u32::from_le_bytes(data[5..9].try_into().unwrap()) as usize];
    while *frames.last().unwrap() < data.len() {
        let at = *frames.last().unwrap();
        let len = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        frames.push(at + 4 + len);
    }
    let count = frames.len();
    let mut swapped = data[..frames[2]].to_vec();
    swapped.extend_from_slice(&data[frames[3]..frames[4]]);
    swapped.extend_from_slice(&data[frames[2]..frames[3]]);
    swapped.extend_from_slice(&data[frames[4]..]);
    let mut flipped = data.clone();
    flipped[frames[2] + 100] ^= 1;
    let cases = [
        data[..7].to_vec(),
        data[..frames[0]].to_vec(),
        // Cut exactly between frames, without the end mark and without the records.
        data[..frames[count - 2]].to_vec(),
        data[..frames[count - 3]].to_vec(),
        data[..data.len() - 1].to_vec(),
        [&data[..], b"x"].concat(),
        swapped,
        flipped,
    ];
    for (i, case) in cases.iter().enumerate() {
        std::fs::write(&broken, case).unwrap();
        let err = import_backup(&b.store, &broken, pw("file password")).await;
        assert_eq!(err.unwrap_err().code, ErrorCode::Corrupted, "case {i}");
        assert!(b.store.blob_ids().await.unwrap().is_empty());
        assert!(b.store.note_contents().await.unwrap().is_empty());
    }
    let mut newer = data.clone();
    newer[4] = 3;
    std::fs::write(&broken, newer).unwrap();
    let err = import_backup(&b.store, &broken, pw("file password")).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::NewerFormat);

    for changed in [3, 0] {
        let result = import_backup(&b.store, &path, pw("file password")).await;
        assert_eq!(result.unwrap(), changed);
    }
    assert_eq!(b.read_file("large").await, Some(large));
    assert_eq!(b.read_file("empty").await, Some(Vec::new()));
    assert_eq!(b.store.get::<Note>("n").await.unwrap().body, "BACKUPBODY 2");
    assert!(b.store.note_versions("n").await.unwrap().is_empty());
}

/// File written by the version that only had format 1.
#[tokio::test]
async fn backup_format_1_is_still_read() {
    let cloud = Arc::new(Cloud::default());
    let a = device(&cloud, "a").await;
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/backup-1.hdbackup");
    let err = import_backup(&a.store, &path, pw("other")).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::WrongPassword);
    let changed = import_backup(&a.store, &path, pw("file password")).await;
    assert_eq!(changed.unwrap(), 2);
    assert_eq!(a.host_names().await, ["from format 1"]);
    let secret = a.store.secret_get("s1").await.unwrap();
    assert_eq!(secret.expose(), "old secret");
    let data = std::fs::read(&path).unwrap();
    let cut = a.dir.path().join("cut.hdbackup");
    std::fs::write(&cut, &data[..data.len() - 1]).unwrap();
    let err = import_backup(&a.store, &cut, pw("file password")).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::Corrupted);
}

#[tokio::test]
async fn the_content_of_a_conflict_outlives_the_grace_period() {
    let (_cloud, a, b) = pair().await;
    let base = a.add_file("f", b"base").await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    a.store
        .note_file_add(base.clone(), b"from a")
        .await
        .unwrap();
    b.clock.fetch_add(1000, Ordering::SeqCst);
    b.store.note_file_add(base, b"from b").await.unwrap();
    for _ in 0..2 {
        for d in [&b, &a, &b, &a] {
            d.sync().await.unwrap();
        }
        for d in [&a, &b] {
            d.clock.fetch_add(31 * DAY, Ordering::SeqCst);
        }
    }
    // Also where the losing content did not come from.
    let id = b.store.conflicts().await.unwrap()[0].id.clone();
    b.store.restore_conflict(&id).await.unwrap();
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    for d in [&a, &b] {
        assert_eq!(d.read_file("f").await, Some(b"from a".to_vec()));
    }
}

#[tokio::test]
async fn a_deletion_is_never_split_between_batches() {
    let cloud = Arc::new(Cloud::default());
    let a = Device::with(&cloud, "a", 7, NOW, |o| o.batch_bytes = 1).await;
    a.create().await;
    let b = device(&cloud, "b").await;
    b.join().await;
    a.save_note("n", |n| n.body = "precious".into()).await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    purge_note(&a, "n").await;
    b.clock.fetch_add(1000, Ordering::SeqCst);
    b.save_note("n", |n| n.name = "renamed".into()).await;
    for d in [&a, &b, &a] {
        d.sync().await.unwrap();
    }
    assert_converged(&[&a, &b]).await;
    assert_eq!(a.store.get::<Note>("n").await.unwrap().body, "precious");
}

#[tokio::test]
async fn a_notebook_deleted_during_an_edit_comes_back_everywhere() {
    let (_cloud, a, b) = pair().await;
    let book = Notebook {
        id: "book".into(),
        name: "Work".into(),
        color: Some("red".into()),
        ..Notebook::default()
    };
    a.store.save(&book).await.unwrap();
    a.save_note("n", |n| n.body = "base".into()).await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    purge_note(&a, "n").await;
    a.store
        .notes_delete(&[NoteRecord::Notebook(book.clone())])
        .await
        .unwrap();
    b.clock.fetch_add(1000, Ordering::SeqCst);
    b.save_note("n", |n| n.body = "hours of work".into()).await;
    for d in [&a, &b, &a] {
        d.sync().await.unwrap();
    }
    for d in [&a, &b] {
        let found = d.store.deleted_notebooks(&["book".into()]).await.unwrap();
        assert_eq!(found, std::slice::from_ref(&book));
        d.store.save(&found[0]).await.unwrap();
    }
    for d in [&a, &b, &a] {
        d.sync().await.unwrap();
    }
    assert_converged(&[&a, &b]).await;
    for d in [&a, &b] {
        assert_eq!(d.store.get::<Notebook>("book").await.unwrap(), book);
        assert_eq!(
            d.store.get::<Note>("n").await.unwrap().body,
            "hours of work"
        );
        assert!(d.store.conflicts().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn an_abandoned_upload_does_not_look_damaged_forever() {
    let (cloud, a, b) = pair().await;
    let base = a.add_file("f", b"base").await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    // The last part of the losing content is cut, and `a` replaces it before resuming.
    let lost = a.store.note_file_add(base.clone(), b"lost").await.unwrap();
    *a.link.deny.lock().unwrap() = Some("-b-");
    a.sync().await.unwrap_err();
    let own = a.link.written.lock().unwrap().last().unwrap()[..33].to_owned();
    let part = format!("{own}-b-{}-00000-00001", lost.content_id);
    cloud.insert("a", &part, b"cut".to_vec());
    b.clock.fetch_add(1000, Ordering::SeqCst);
    b.store.note_file_add(base, b"from b").await.unwrap();
    assert_eq!(b.sync().await.unwrap_err().code, ErrorCode::Corrupted);
    a.store.note_file_add(lost, b"newer").await.unwrap();
    *a.link.deny.lock().unwrap() = None;
    a.sync().await.unwrap();
    assert!(!cloud.objects("a").contains_key(&part));
    b.sync().await.unwrap();
    assert!(b.read_file("f").await.is_some());
}
