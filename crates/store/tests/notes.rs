#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hostdeck_core::model::EntityKind;
use hostdeck_core::notes::{Note, NoteFile, NoteFolder, NoteRecord, Notebook};
use hostdeck_core::{ErrorCode, Secret};
use hostdeck_store::{BlobState, Change, NoteContent, Store, StoreEvent, note_revision};
use hostdeck_vault::KdfParams;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tempfile::TempDir;

const CHUNK: usize = 1024 * 1024;
const START: u64 = 1_000_000_000;

struct Device {
    dir: TempDir,
    store: Store,
    clock: Arc<AtomicU64>,
}

async fn open(dir: &Path, clock: &Arc<AtomicU64>) -> Store {
    let clock = clock.clone();
    Store::open_with_time(&dir.join("deck.db"), move || clock.load(Ordering::SeqCst))
        .await
        .unwrap()
}

async fn device() -> Device {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(AtomicU64::new(START));
    let store = open(dir.path(), &clock).await;
    store
        .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    Device { dir, store, clock }
}

impl Device {
    fn wait(&self, ms: u64) {
        self.clock.fetch_add(ms, Ordering::SeqCst);
    }
    /// Everything not sent yet, as another device would receive it.
    async fn take_outbox(&self) -> Vec<Change> {
        let mut out = Vec::new();
        while let Some(batch) = self.store.outbox_batch(1 << 20).await.unwrap() {
            out.extend(batch.changes);
            self.store.outbox_ack(batch.last, "sync", &1).await.unwrap();
        }
        out
    }
    async fn receive(&self, changes: &[Change]) {
        self.store
            .apply_remote(changes.to_vec(), None)
            .await
            .unwrap();
    }
}

async fn attached() -> Device {
    let d = device().await;
    d.store.sync_attach("sync", &1).await.unwrap();
    d
}

fn note(id: &str, body: &str) -> Note {
    Note {
        id: id.into(),
        notebook_id: "book".into(),
        name: id.into(),
        body: body.into(),
        created_at: 1,
        updated_at: 1,
        ..Note::default()
    }
}

fn file(id: &str) -> NoteFile {
    NoteFile {
        id: id.into(),
        notebook_id: "book".into(),
        name: format!("{id}.png"),
        ..NoteFile::default()
    }
}

fn bytes(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn described(file: &NoteFile) -> NoteContent {
    NoteContent {
        id: file.content_id.clone(),
        size: file.size,
        sha256: file.sha256.clone(),
        files: vec![file.id.clone()],
    }
}

#[tokio::test]
async fn saving_against_an_old_revision_is_refused() {
    let d = device().await;
    d.store
        .notes_save(&[NoteRecord::Note(note("n", "one"))])
        .await
        .unwrap();
    let saved = d
        .store
        .note_save_body("n", "two", &note_revision("one"))
        .await
        .unwrap();
    assert_eq!(saved.revision, note_revision("two"));
    let err = d
        .store
        .note_save_body("n", "three", &note_revision("one"))
        .await;
    assert_eq!(err.unwrap_err().code, ErrorCode::RemoteChanged);
    // The same text again is not a save.
    d.wait(5);
    let same = d
        .store
        .note_save_body("n", "two", "whatever")
        .await
        .unwrap();
    assert_eq!(same.updated_at, saved.updated_at);
    let err = d.store.note_save_body("missing", "x", "").await;
    assert_eq!(err.unwrap_err().code, ErrorCode::NotFound);
}

#[tokio::test]
async fn a_checked_batch_is_written_whole_or_not_at_all() {
    let d = attached().await;
    let save =
        |a: &str, b: &str| [("a", a), ("b", b)].map(|(id, body)| NoteRecord::Note(note(id, body)));
    let expect = |a: &str, b: &str| {
        [("a", a), ("b", b)].map(|(id, body)| (id.to_owned(), note_revision(body)))
    };
    let bodies = async || {
        let list = d.store.list::<Note>().await.unwrap();
        list.into_iter().map(|n| n.body).collect::<Vec<_>>()
    };
    d.store.notes_save(&save("a1", "b1")).await.unwrap();
    d.store
        .notes_save_checked(&save("a2", "b2"), &expect("a1", "b1"))
        .await
        .unwrap();
    assert_eq!(bodies().await, ["a2", "b2"]);

    // Only the last one is out of date, or gone.
    d.take_outbox().await;
    let mut missing = expect("a2", "b2");
    missing[1].0 = "missing".into();
    let mut events = d.store.subscribe();
    for expected in [expect("a2", "b1"), missing] {
        let err = d
            .store
            .notes_save_checked(&save("a3", "b3"), &expected)
            .await;
        assert_eq!(err.unwrap_err().code, ErrorCode::RemoteChanged);
    }
    d.store
        .notes_delete(&[NoteRecord::Note(note("b", ""))])
        .await
        .unwrap();
    let deleted = expect("a2", "");
    let err = d
        .store
        .notes_save_checked(&save("a3", "b3"), &deleted)
        .await;
    assert_eq!(err.unwrap_err().code, ErrorCode::RemoteChanged);
    assert_eq!(bodies().await, ["a2"]);
    assert_eq!(d.store.note_versions("a").await.unwrap().len(), 1);
    assert!(d.take_outbox().await.iter().all(|c| c.id == "b"));

    // Each event once, in the order of the batch.
    let mut changed = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let StoreEvent::Changed { id, .. } = event {
            changed.push(id);
        }
    }
    assert_eq!(changed, ["b"]);
    let twice = [save("a4", "b4"), save("a5", "b5")].concat();
    d.store.notes_save(&twice).await.unwrap();
    changed.clear();
    while let Ok(event) = events.try_recv() {
        if let StoreEvent::Changed { id, .. } = event {
            changed.push(id);
        }
    }
    assert_eq!(changed, ["a", "b"]);
}

#[tokio::test]
async fn versions_are_spaced_limited_and_forgotten() {
    let d = device().await;
    let save = async |body: &str, old: &str| {
        d.store
            .note_save_body("n", body, &note_revision(old))
            .await
            .unwrap();
    };
    d.store
        .notes_save(&[NoteRecord::Note(note("n", "v0"))])
        .await
        .unwrap();
    save("v1", "v0").await;
    save("v2", "v1").await;
    let list = d.store.note_versions("n").await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(d.store.note_version(&list[0].id).await.unwrap(), "v0");
    let mut last = "v2".to_owned();
    for i in 0..105 {
        d.wait(5 * 60 * 1000);
        let next = format!("w{i}");
        save(&next, &last).await;
        last = next;
    }
    let list = d.store.note_versions("n").await.unwrap();
    assert_eq!(list.len(), 100);
    assert_eq!(d.store.note_version(&list[0].id).await.unwrap(), "w103");
    // A whole replacement always keeps the previous text.
    d.store
        .notes_save(&[NoteRecord::Note(note("n", "other"))])
        .await
        .unwrap();
    let list = d.store.note_versions("n").await.unwrap();
    assert_eq!(d.store.note_version(&list[0].id).await.unwrap(), "w104");

    d.store
        .notes_delete(&[
            NoteRecord::Note(note("n", "")),
            NoteRecord::Note(note("missing", "")),
        ])
        .await
        .unwrap();
    assert!(d.store.note_versions("n").await.unwrap().is_empty());
    assert!(d.store.get::<Note>("n").await.is_err());
}

#[tokio::test]
async fn a_permanent_deletion_reaches_the_other_device_whole() {
    let (a, b) = (attached().await, attached().await);
    a.store
        .notes_save(&[NoteRecord::Note(note("n", "SECRET TEXT"))])
        .await
        .unwrap();
    b.receive(&a.take_outbox().await).await;
    b.wait(1);
    b.store
        .note_save_body("n", "SECOND TEXT", &note_revision("SECRET TEXT"))
        .await
        .unwrap();
    assert_eq!(b.store.note_versions("n").await.unwrap().len(), 1);
    a.receive(&b.take_outbox().await).await;
    a.store
        .notes_delete(&[NoteRecord::Note(note("n", ""))])
        .await
        .unwrap();
    let deletion = a.take_outbox().await;
    b.receive(&deletion).await;
    assert!(b.store.get::<Note>("n").await.is_err());
    assert!(b.store.note_versions("n").await.unwrap().is_empty());
    assert!(b.store.conflicts().await.unwrap().is_empty());
    for d in [&a, &b] {
        for record in d.store.sync_snapshot().await.unwrap() {
            assert!(!String::from_utf8_lossy(&record).contains("TEXT"));
        }
    }
}

#[tokio::test]
async fn contents_round_trip_at_the_chunk_borders() {
    let d = device().await;
    for (i, len) in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 5]
        .into_iter()
        .enumerate()
    {
        let data = bytes(len);
        let saved = d
            .store
            .note_file_add(file(&format!("f{i}")), &data)
            .await
            .unwrap();
        assert_eq!(saved.size, len as u64);
        let read = d.store.blob(&saved.content_id).await.unwrap().unwrap();
        assert!(*read == data, "{len}");

        // The same, received in uneven pieces.
        let mut content = described(&saved);
        content.id = format!("{i:032x}");
        let mut writer = d.store.blob_writer("test", &content.id).await.unwrap();
        for piece in data.chunks(700_001) {
            writer.write(piece).await.unwrap();
            assert!(!d.store.has_blob(&content.id).await.unwrap());
        }
        writer.finish(&content).await.unwrap();
        let read = d.store.blob(&content.id).await.unwrap().unwrap();
        assert!(*read == data, "{len}");
        for offset in [0, 1, CHUNK / 2, CHUNK, 2 * CHUNK + 4] {
            let part = d
                .store
                .blob_read(&content.id, offset as u64, CHUNK)
                .await
                .unwrap();
            let expected = &data[offset.min(len)..(offset + CHUNK).min(len)];
            assert!(*part == expected, "{len} at {offset}");
        }
    }
    assert!(
        d.store
            .blob("0".repeat(31).as_str())
            .await
            .unwrap()
            .is_none()
    );
    let too_large = vec![0; hostdeck_store::NOTE_FILE_LIMIT as usize + 1];
    let err = d.store.note_file_add(file("x"), &too_large).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::InvalidInput);
}

#[tokio::test]
async fn an_unfinished_or_wrong_content_leaves_nothing() {
    let d = device().await;
    let data = bytes(2 * CHUNK + 9);
    let saved = d.store.note_file_add(file("f"), &data).await.unwrap();
    let mut content = described(&saved);
    content.id = "ab".repeat(16);
    for wrong in [
        NoteContent {
            size: 1,
            ..content.clone()
        },
        NoteContent {
            sha256: "0".repeat(64),
            ..content.clone()
        },
    ] {
        let mut writer = d.store.blob_writer("test", &content.id).await.unwrap();
        writer.write(&data).await.unwrap();
        let err = writer.finish(&wrong).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::Corrupted);
    }
    let mut writer = d.store.blob_writer("test", &content.id).await.unwrap();
    writer.write(&data).await.unwrap();
    drop(writer);
    assert_eq!(d.store.blob_ids().await.unwrap().len(), 1);
    d.store.close().await;

    let store = open(d.dir.path(), &d.clock).await;
    store.close().await;
    let path = d.dir.path().join("deck.db");
    let raw = std::fs::read(&path).unwrap();
    assert!(!raw.windows(64).any(|w| w == &data[..64]));
    let pool = sqlx::SqlitePool::connect(&format!("sqlite:{}", path.display()))
        .await
        .unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM blobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 3);
    // A chunk lost or out of place is detected.
    sqlx::query("DELETE FROM blobs WHERE chunk = 2")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let store = open(d.dir.path(), &d.clock).await;
    store.unlock(Secret::new("master")).await.unwrap();
    let err = store.blob(&saved.content_id).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::Corrupted);
}

#[tokio::test]
async fn deleting_an_attachment_spares_a_content_in_use() {
    let d = device().await;
    let saved = d.store.note_file_add(file("f"), b"data").await.unwrap();
    let mut copy = saved.clone();
    copy.id = "copy".into();
    d.store
        .notes_save(&[NoteRecord::File(copy.clone())])
        .await
        .unwrap();
    assert_eq!(d.store.note_contents().await.unwrap()[0].files.len(), 2);
    // Whatever the caller says the content is, the saved record counts.
    let mut wrong = saved.clone();
    wrong.content_id = String::new();
    d.store
        .notes_delete(&[NoteRecord::File(wrong)])
        .await
        .unwrap();
    assert!(d.store.has_blob(&saved.content_id).await.unwrap());
    d.store
        .notes_delete(&[NoteRecord::File(copy)])
        .await
        .unwrap();
    assert!(!d.store.has_blob(&saved.content_id).await.unwrap());

    // Replacing the content of a record does not leave the old one behind.
    let first = d.store.note_file_add(file("r"), b"one").await.unwrap();
    let second = d.store.note_file_add(file("r"), b"two").await.unwrap();
    assert_ne!(first.content_id, second.content_id);
    let only = BTreeSet::from([second.content_id]);
    assert_eq!(d.store.blob_ids().await.unwrap(), only);
}

#[tokio::test]
async fn unused_contents_wait_for_the_grace_period() {
    let d = attached().await;
    let saved = d.store.note_file_add(file("f"), b"data").await.unwrap();
    let ids = [saved.content_id.clone()];
    let none = BTreeSet::new();
    assert_eq!(d.store.pending_blobs().await.unwrap(), 1);
    // Not in the storage yet: a concurrent edit may still need it.
    d.store
        .notes_delete(&[NoteRecord::File(saved.clone())])
        .await
        .unwrap();
    assert!(d.store.has_blob(&ids[0]).await.unwrap());
    let unused = async || d.store.blobs_unused(&none, 100).await.unwrap();
    assert!(unused().await.is_empty());
    assert_eq!(d.store.pending_blobs().await.unwrap(), 0);
    d.wait(99);
    assert!(unused().await.is_empty());
    d.wait(1);
    assert_eq!(unused().await, ids);
    // A clock that went back starts the period over.
    d.clock.fetch_sub(500, Ordering::SeqCst);
    assert!(unused().await.is_empty());
    d.wait(100);
    assert_eq!(unused().await, ids);

    // Back in use at the last moment: it is not deleted, and the count is reset.
    d.store.save(&saved).await.unwrap();
    d.store.blobs_forget(&ids).await.unwrap();
    assert!(d.store.has_blob(&ids[0]).await.unwrap());
    assert!(unused().await.is_empty());
    assert_eq!(d.store.pending_blobs().await.unwrap(), 1);

    // Already in the storage: the local copy goes at once.
    d.store.blobs_mark(&ids, BlobState::Sent).await.unwrap();
    assert_eq!(d.store.pending_blobs().await.unwrap(), 0);
    d.store
        .notes_delete(&[NoteRecord::File(saved)])
        .await
        .unwrap();
    assert!(!d.store.has_blob(&ids[0]).await.unwrap());
    d.store.sync_attach("sync", &2).await.unwrap();
    assert!(d.store.blobs_sent().await.unwrap().is_empty());
}

#[tokio::test]
async fn concurrent_replacements_of_a_content_are_not_mixed() {
    let (a, b) = (attached().await, attached().await);
    a.store.note_file_add(file("f"), b"0000").await.unwrap();
    b.receive(&a.take_outbox().await).await;
    // `a` keeps the size, so only its other fields change by value.
    a.store.note_file_add(file("f"), b"1111").await.unwrap();
    let loser = a.store.get::<NoteFile>("f").await.unwrap();
    b.wait(10);
    b.store.note_file_add(file("f"), b"longer").await.unwrap();
    let winner = b.store.get::<NoteFile>("f").await.unwrap();
    let (from_a, from_b) = (a.take_outbox().await, b.take_outbox().await);
    a.receive(&from_b).await;
    b.receive(&from_a).await;
    for d in [&a, &b] {
        assert_eq!(d.store.get::<NoteFile>("f").await.unwrap(), winner);
        let conflicts = d.store.conflicts().await.unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].field, "contentId");
    }
    let id = a.store.conflicts().await.unwrap()[0].id.clone();
    a.store.restore_conflict(&id).await.unwrap();
    b.receive(&a.take_outbox().await).await;
    for d in [&a, &b] {
        assert_eq!(d.store.get::<NoteFile>("f").await.unwrap(), loser);
    }
}

#[tokio::test]
async fn every_note_kind_goes_through_outbox_and_backup() {
    let d = device().await;
    let book = Notebook {
        id: "book".into(),
        name: "Book".into(),
        ..Notebook::default()
    };
    let folder = NoteFolder {
        id: "folder".into(),
        notebook_id: "book".into(),
        name: "Folder".into(),
        ..NoteFolder::default()
    };
    d.store
        .notes_save(&[
            NoteRecord::Notebook(book),
            NoteRecord::Folder(folder),
            NoteRecord::Note(note("n", "text")),
        ])
        .await
        .unwrap();
    d.store.note_file_add(file("f"), b"data").await.unwrap();
    let err = d.store.notes_save(&[NoteRecord::Note(note("", ""))]).await;
    assert_eq!(err.unwrap_err().code, ErrorCode::InvalidInput);

    let kinds = [
        EntityKind::Notebook,
        EntityKind::NoteFolder,
        EntityKind::Note,
        EntityKind::NoteFile,
    ]
    .map(EntityKind::as_str);
    let exported = d.store.export_records().await.unwrap();
    let names: Vec<_> = exported.iter().map(|r| &*r.kind).collect();
    assert_eq!(names, kinds);
    let mut reader = d.store.backup_reader().await.unwrap();
    // Written after the backup started: it is not part of it.
    d.store.note_file_add(file("late"), b"x").await.unwrap();
    assert_eq!(reader.contents().await.unwrap().len(), 1);
    let mut count = 0;
    while let Some(records) = reader.records(1).await.unwrap() {
        assert_eq!(records.len(), 1);
        count += 1;
    }
    assert_eq!(count, kinds.len());
    drop(reader);

    d.store.sync_attach("sync", &1).await.unwrap();
    let sent = d.take_outbox().await;
    let names: Vec<_> = sent.iter().map(|c| &*c.kind).take(4).collect();
    assert_eq!(names, kinds);
    let other = device().await;
    other.receive(&sent).await;
    assert_eq!(other.store.get::<Note>("n").await.unwrap().body, "text");
    assert_eq!(other.store.note_contents().await.unwrap().len(), 2);
}
