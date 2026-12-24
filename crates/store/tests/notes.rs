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

/// The note as it is now, as `notes_delete` requires.
async fn current(d: &Device, id: &str) -> NoteRecord {
    NoteRecord::Note(d.store.get::<Note>(id).await.unwrap())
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
        .notes_delete(&[current(&d, "b").await])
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
            current(&d, "n").await,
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
        .notes_delete(&[current(&a, "n").await])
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
    d.store
        .notes_delete(&[NoteRecord::File(saved.clone())])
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

#[tokio::test]
async fn a_deletion_decided_from_old_data_is_refused() {
    let d = attached().await;
    let folder = NoteFolder {
        id: "folder".into(),
        name: "Folder".into(),
        ..NoteFolder::default()
    };
    let book = Notebook {
        id: "book".into(),
        name: "Book".into(),
        ..Notebook::default()
    };
    let good = [
        NoteRecord::Note(note("n", "text")),
        NoteRecord::Folder(folder.clone()),
        NoteRecord::Notebook(book.clone()),
    ];
    d.store.notes_save(&good).await.unwrap();
    let saved = d.store.note_file_add(file("f"), b"data").await.unwrap();
    d.take_outbox().await;
    let old = [
        NoteRecord::Note(note("n", "older")),
        NoteRecord::Note(Note {
            trashed_at: Some(1),
            ..note("n", "text")
        }),
        NoteRecord::File(NoteFile {
            folder_id: Some("folder".into()),
            ..saved.clone()
        }),
        NoteRecord::File(NoteFile {
            content_id: "0".repeat(32),
            ..saved.clone()
        }),
        NoteRecord::Folder(NoteFolder {
            name: "Old".into(),
            ..folder
        }),
        NoteRecord::Notebook(Notebook {
            name: "Old".into(),
            ..book
        }),
    ];
    for record in old {
        // The outdated one is the last to be looked at.
        let batch = [good.to_vec(), vec![record]].concat();
        let err = d.store.notes_delete(&batch).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::RemoteChanged);
    }
    assert_eq!(d.store.export_records().await.unwrap().len(), 4);
    assert!(d.store.has_blob(&saved.content_id).await.unwrap());
    assert_eq!(d.store.pending_ops().await.unwrap(), 0);
    let all = [
        good.to_vec(),
        // Twice, and one that does not exist.
        good.to_vec(),
        vec![
            NoteRecord::File(saved),
            NoteRecord::Note(note("missing", "x")),
        ],
    ]
    .concat();
    d.store.notes_delete(&all).await.unwrap();
    assert!(d.store.export_records().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_deleted_notebook_can_be_brought_back() {
    let (a, b) = (attached().await, attached().await);
    let book = Notebook {
        id: "book".into(),
        name: "Work".into(),
        color: Some("red".into()),
        sort: 2.5,
        daily_folder: "Daily".into(),
        ..Notebook::default()
    };
    let ids = ["book".to_owned(), "missing".to_owned()];
    a.store
        .notes_save(&[
            NoteRecord::Notebook(book.clone()),
            NoteRecord::Note(note("n", "base")),
        ])
        .await
        .unwrap();
    b.receive(&a.take_outbox().await).await;
    assert!(b.store.deleted_notebooks(&ids).await.unwrap().is_empty());
    a.store
        .notes_delete(&[current(&a, "n").await, NoteRecord::Notebook(book.clone())])
        .await
        .unwrap();
    b.wait(10);
    b.store
        .note_save_body("n", "more", &note_revision("base"))
        .await
        .unwrap();
    a.receive(&b.take_outbox().await).await;
    b.receive(&a.take_outbox().await).await;
    for d in [&a, &b] {
        assert_eq!(d.store.get::<Note>("n").await.unwrap().body, "more");
        let found = d.store.deleted_notebooks(&ids).await.unwrap();
        assert_eq!(found, std::slice::from_ref(&book));
    }
    // Both bring it back at once, through either path.
    a.store
        .notes_save(&[NoteRecord::Notebook(book.clone())])
        .await
        .unwrap();
    b.store.save(&book).await.unwrap();
    let (from_a, from_b) = (a.take_outbox().await, b.take_outbox().await);
    a.receive(&from_b).await;
    b.receive(&from_a).await;
    for d in [&a, &b] {
        assert_eq!(d.store.get::<Notebook>("book").await.unwrap(), book);
        assert!(d.store.deleted_notebooks(&ids).await.unwrap().is_empty());
        assert!(d.store.conflicts().await.unwrap().is_empty());
    }
    assert_eq!(
        a.store.sync_snapshot().await.unwrap(),
        b.store.sync_snapshot().await.unwrap()
    );
}

async fn versions(d: &Device, id: &str) -> Vec<String> {
    let mut out = Vec::new();
    for v in d.store.note_versions(id).await.unwrap() {
        out.push(d.store.note_version(&v.id).await.unwrap());
    }
    out
}

#[tokio::test]
async fn a_replaced_text_is_always_in_the_history() {
    let d = device().await;
    let save = async |body: &str, old: &str| {
        d.store
            .note_save_body("n", body, &note_revision(old))
            .await
            .unwrap();
    };
    d.store
        .notes_save(&[NoteRecord::Note(note("n", "old"))])
        .await
        .unwrap();
    save("start", "old").await;
    save("work", "start").await;
    assert_eq!(versions(&d, "n").await, ["old"]);
    // Before restoring a version.
    for _ in 0..2 {
        d.store.note_keep_version("n").await.unwrap();
    }
    assert_eq!(versions(&d, "n").await, ["work", "old"]);
    save("old", "work").await;
    let backup = d.store.export_records().await.unwrap();
    save("newer", "old").await;
    d.store.import_records(backup).await.unwrap();
    assert_eq!(versions(&d, "n").await[0], "newer");
    d.store.save(&note("n", "saved")).await.unwrap();
    assert_eq!(versions(&d, "n").await[0], "old");
    let err = d.store.note_keep_version("missing").await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn restoring_a_conflict_keeps_the_winning_text() {
    let (a, b) = (attached().await, attached().await);
    a.store
        .notes_save(&[NoteRecord::Note(note("n", "base"))])
        .await
        .unwrap();
    b.receive(&a.take_outbox().await).await;
    a.store
        .notes_save(&[NoteRecord::Note(note("n", "from a"))])
        .await
        .unwrap();
    b.wait(10);
    b.store
        .notes_save(&[NoteRecord::Note(note("n", "from b"))])
        .await
        .unwrap();
    a.receive(&b.take_outbox().await).await;
    // The replaced text is in the conflict, so not in the history too.
    assert_eq!(versions(&a, "n").await, ["base"]);
    let id = a.store.conflicts().await.unwrap()[0].id.clone();
    a.store.restore_conflict(&id).await.unwrap();
    assert_eq!(a.store.get::<Note>("n").await.unwrap().body, "from a");
    assert_eq!(versions(&a, "n").await, ["from b", "base"]);
}

#[tokio::test]
async fn a_permanent_deletion_is_one_change() {
    let (a, later, earlier) = (attached().await, attached().await, attached().await);
    a.store
        .notes_save(&[NoteRecord::Note(note("n", "precious"))])
        .await
        .unwrap();
    let created = a.take_outbox().await;
    let rename = async |d: &Device| {
        let mut n = d.store.get::<Note>("n").await.unwrap();
        n.name = "renamed".into();
        d.store.save(&n).await.unwrap();
    };
    earlier.receive(&created).await;
    rename(&earlier).await;
    a.wait(10);
    a.store
        .notes_delete(&[current(&a, "n").await])
        .await
        .unwrap();
    assert_eq!(a.store.pending_ops().await.unwrap(), 1);
    let deletion = a.take_outbox().await.remove(0);
    assert!(deletion.deleted.is_some());
    assert_eq!(deletion.fields["body"].value, "");
    later.wait(20);
    later.receive(&created).await;
    rename(&later).await;

    // Received in two parts, as another version could send it.
    let (mut blank, mut tombstone) = (deletion.clone(), deletion);
    blank.deleted = None;
    tombstone.fields.clear();
    for d in [&later, &earlier] {
        d.receive(std::slice::from_ref(&blank)).await;
        d.receive(std::slice::from_ref(&tombstone)).await;
    }
    let kept = later.store.get::<Note>("n").await.unwrap();
    assert_eq!((&*kept.body, &*kept.name), ("precious", "renamed"));
    // Here the deletion is newer: the text is in the conflict.
    assert!(earlier.store.get::<Note>("n").await.is_err());
    let conflicts = earlier.store.conflicts().await.unwrap();
    let body = conflicts.iter().find(|c| c.field == "body").unwrap();
    assert_eq!(body.losing_value, "precious");
    earlier.store.restore_conflict(&body.id).await.unwrap();
    let back = earlier.store.get::<Note>("n").await.unwrap();
    assert_eq!((&*back.body, &*back.name), ("precious", "renamed"));
}

#[tokio::test]
async fn an_open_conflict_keeps_the_content_it_needs() {
    let (a, b) = (attached().await, attached().await);
    a.store.note_file_add(file("f"), b"base").await.unwrap();
    b.receive(&a.take_outbox().await).await;
    let loser = a.store.note_file_add(file("f"), b"from a").await.unwrap();
    b.wait(10);
    let winner = b.store.note_file_add(file("f"), b"from b").await.unwrap();
    let (from_a, from_b) = (a.take_outbox().await, b.take_outbox().await);
    a.receive(&from_b).await;
    b.receive(&from_a).await;
    let used = a.store.note_contents().await.unwrap();
    let conflicting = used.iter().find(|c| c.id == loser.content_id).unwrap();
    assert!(conflicting.files.is_empty());
    assert_eq!(
        (conflicting.size, &conflicting.sha256),
        (loser.size, &loser.sha256)
    );
    a.wait(1000);
    let none = BTreeSet::new();
    let expired = a.store.blobs_unused(&none, 0).await.unwrap();
    assert!(!expired.contains(&loser.content_id));

    // `b` does not have it: what works now stays as it is.
    let id = b.store.conflicts().await.unwrap()[0].id.clone();
    let err = b.store.restore_conflict(&id).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert_eq!(err.detail.as_deref(), Some("contentPending"));
    assert_eq!(b.store.get::<NoteFile>("f").await.unwrap(), winner);
    assert_eq!(b.store.conflicts().await.unwrap().len(), 1);
    b.store
        .blobs_mark(std::slice::from_ref(&loser.content_id), BlobState::Stored)
        .await
        .unwrap();
    b.store.restore_conflict(&id).await.unwrap();
    assert_eq!(b.store.get::<NoteFile>("f").await.unwrap(), loser);

    // Dismissed without sync, the content goes with the conflict.
    a.store.sync_detach(&[]).await.unwrap();
    a.store.dismiss_conflict(&id).await.unwrap();
    assert!(!a.store.has_blob(&loser.content_id).await.unwrap());
}
