//! Synthetic vaults, from the folder to the notebook and back.
#![allow(clippy::unwrap_used, clippy::panic)]
use hostdeck_core::db::JobProgress;
use hostdeck_core::notes::*;
use hostdeck_core::{ErrorCode, Secret};
use hostdeck_import::obsidian;
use hostdeck_store::{NOTE_FILE_LIMIT, Store};
use hostdeck_vault::KdfParams;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const MTIME: u64 = 1_600_000_000_000;

async fn new_store() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
    store
        .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    (dir, store)
}

fn write(root: &Path, path: &str, data: impl AsRef<[u8]>) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, data).unwrap();
    let time = UNIX_EPOCH + Duration::from_millis(MTIME);
    let file = File::options().write(true).open(&path).unwrap();
    file.set_times(FileTimes::new().set_modified(time)).unwrap();
}

/// Every file with its bytes, and every folder.
fn snapshot(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            let name = name.replace('\\', "/");
            if path.is_dir() {
                out.insert(name, None);
                pending.push(path);
            } else {
                out.insert(name, Some(fs::read(&path).unwrap()));
            }
        }
    }
    out
}

/// Without what the import skips: everything under a name with a dot in front.
fn without_settings(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut all = snapshot(root);
    all.retain(|path, _| !path.split('/').any(|p| p.starts_with('.')));
    all
}

fn vault() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "Início.md",
        "# Olá 🚀\n\n[[Reunião]] e ![[foto.png]]\n",
    );
    write(
        root,
        "Projetos/Reunião.md",
        "---\ntags: [a]\n---\r\nlinha\r\n\r\n",
    );
    write(root, "Projetos/Sub pasta/BOM.md", b"\xEF\xBB\xBF# BOM\r\n");
    write(root, "Projetos/Sub pasta/vazia.md", "");
    write(root, "Diário/2024/2024-05-01.md", "- [ ] tarefa ^abc\n");
    write(root, "Modelos/Diária.md", "{{date}}\n");
    write(
        root,
        "Quadro.canvas",
        r#"{"nodes":[{"id":"1","type":"file","file":"Início.md","x":0,"y":0,"width":1,"height":1}],"edges":[]}"#,
    );
    write(root, "Lista.base", "views:\n  - type: table\n    name: T\n");
    write(root, "Anexos/foto.png", [0u8, 159, 146, 150, 255]);
    write(root, "Anexos/vazio.bin", "");
    write(root, "sem extensão", "x");
    fs::create_dir_all(root.join("Pasta vazia")).unwrap();
    write(
        root,
        ".obsidian/app.json",
        r#"{"attachmentFolderPath":"./Anexos"}"#,
    );
    write(
        root,
        ".obsidian/daily-notes.json",
        r#"{"folder":"Diário/","format":"YYYY/YYYY-MM-DD","template":"Modelos/Diária.md","autorun":true}"#,
    );
    write(root, ".obsidian/templates.json", r#"{"folder":"Modelos"}"#);
    write(
        root,
        ".obsidian/types.json",
        r#"{"types":{"aliases":"aliases","cssclasses":"multitext","tags":"tags","feito":"checkbox"}}"#,
    );
    let marks = json!({"items": [
        {"type": "file", "ctime": 1, "path": "Início.md", "title": "Casa"},
        {"type": "group", "ctime": 1, "title": "G", "items": [
            {"type": "file", "ctime": 1, "path": "Diário/2024/2024-05-01.md", "subpath": "#^abc"},
            {"type": "folder", "ctime": 1, "path": "Projetos"},
        ]},
        {"type": "search", "ctime": 1, "query": "tag:#a"},
    ]});
    write(root, ".obsidian/bookmarks.json", marks.to_string());
    write(root, ".obsidian/plugins/x/main.js", "ignored");
    write(root, ".trash/old.md", "ignored");
    write(root, ".git/HEAD", "ignored");
    write(root, "Projetos/.hidden/n.md", "ignored");
    dir
}

fn options(path: &Path) -> ObsidianImport {
    ObsidianImport {
        path: path.to_str().unwrap().into(),
        name: "Meu cofre".into(),
        attachments: true,
        settings: true,
        ..ObsidianImport::default()
    }
}

fn sink() -> mpsc::Sender<JobProgress> {
    mpsc::channel(8).0
}

async fn import(store: &Store, options: &ObsidianImport) -> ObsidianReport {
    obsidian::import(store, options, sink(), &CancellationToken::new())
        .await
        .unwrap()
}

async fn preview(store: &Store, path: &Path, notebook: Option<&str>) -> ObsidianPreview {
    obsidian::preview(store, path, notebook, &CancellationToken::new())
        .await
        .unwrap()
}

async fn export(store: &Store, notebook: &str, path: &Path) -> ObsidianReport {
    obsidian::export(store, notebook, path, sink(), &CancellationToken::new())
        .await
        .unwrap()
}

async fn notebook(store: &Store) -> Notebook {
    let notebook = Notebook {
        name: "N".into(),
        ..Notebook::default()
    };
    store.save(&notebook).await.unwrap()
}

fn kinds(issues: &[ObsidianIssue]) -> Vec<(ObsidianIssueKind, &str, &str)> {
    issues
        .iter()
        .map(|i| (i.kind, i.path.as_str(), i.detail.as_str()))
        .collect()
}

#[tokio::test]
async fn round_trip() {
    let (_dir, store) = new_store().await;
    let source = vault();
    let before = snapshot(source.path());

    let seen = preview(&store, source.path(), None).await;
    assert!(seen.is_vault);
    assert_eq!(
        (
            seen.notes,
            seen.canvases,
            seen.bases,
            seen.files,
            seen.folders
        ),
        (6, 1, 1, 3, 7)
    );
    assert_eq!((seen.added, seen.changed, seen.unchanged), (11, 0, 0));
    assert_eq!(kinds(&seen.issues), []);

    let (tx, mut rx) = mpsc::channel(1000);
    let report = obsidian::import(
        &store,
        &options(source.path()),
        tx,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!((report.notes, report.files, report.folders), (8, 3, 7));
    assert_eq!(report.skipped, 0);
    assert_eq!(kinds(&report.issues), []);
    let mut last = None;
    while let Ok(p) = rx.try_recv() {
        assert_eq!(p.unit, "bytes");
        last = Some(p);
    }
    let last = last.unwrap();
    assert_eq!((last.done, last.total), (seen.bytes, Some(seen.bytes)));

    let id = &report.notebook_id;
    let saved: Notebook = store.get(id).await.unwrap();
    assert_eq!(saved.name, "Meu cofre");
    assert_eq!(saved.attachments_folder, "./Anexos");
    assert_eq!(saved.daily_folder, "Diário");
    assert_eq!(saved.daily_format, "YYYY/YYYY-MM-DD");
    assert_eq!(saved.daily_template.as_deref(), Some("Modelos/Diária"));
    assert_eq!(saved.templates_folder, "Modelos");
    assert_eq!(saved.property_types["cssclasses"], "list");
    assert_eq!(saved.property_types["aliases"], "list");
    assert_eq!(saved.bookmarks.len(), 4);
    let notes: Vec<Note> = store.list().await.unwrap();
    assert!(
        notes
            .iter()
            .all(|n| n.updated_at == MTIME && n.created_at > 0)
    );
    assert!(
        matches!(&saved.bookmarks[1], NoteBookmark::Note { id, subpath: Some(s), .. }
        if s == "#^abc" && notes.iter().any(|n| n.id == *id && n.name == "2024-05-01"))
    );
    let files: Vec<NoteFile> = store.list().await.unwrap();
    let photo = files.iter().find(|f| f.name == "foto.png").unwrap();
    assert_eq!(
        (photo.mime.as_str(), photo.created_at),
        ("image/png", MTIME)
    );

    // In a folder that does not exist yet, and in an empty one.
    let out = tempfile::tempdir().unwrap();
    let target = out.path().join("a/exported");
    let made = export(&store, id, &target).await;
    assert_eq!((made.notes, made.files, made.folders), (8, 3, 7));
    assert_eq!(kinds(&made.issues), []);
    assert_eq!(without_settings(&target), without_settings(source.path()));
    let time = fs::metadata(target.join("Início.md")).unwrap().modified();
    assert_eq!(time.unwrap(), UNIX_EPOCH + Duration::from_millis(MTIME));

    // The settings come back the same, although not byte for byte.
    let again = import(&store, &options(&target)).await;
    assert_eq!(kinds(&again.issues), []);
    let copy: Notebook = store.get(&again.notebook_id).await.unwrap();
    assert_eq!(copy.attachments_folder, saved.attachments_folder);
    assert_eq!(copy.daily_folder, saved.daily_folder);
    assert_eq!(copy.daily_format, saved.daily_format);
    assert_eq!(copy.daily_template, saved.daily_template);
    assert_eq!(copy.templates_folder, saved.templates_folder);
    assert_eq!(copy.property_types, saved.property_types);
    assert_eq!(copy.bookmarks.len(), saved.bookmarks.len());

    assert_eq!(snapshot(source.path()), before);
}

#[tokio::test]
async fn issues() {
    let (_dir, store) = new_store().await;
    let source = tempfile::tempdir().unwrap();
    let root = source.path();
    write(root, "latin.md", b"caf\xE9");
    write(root, "plugin.md", "```dataview\nLIST\n```\n<% tp.x %>");
    write(
        root,
        "Desenho.excalidraw.md",
        "---\nexcalidraw-plugin: parsed\n---\n",
    );
    File::create(root.join("huge.iso"))
        .unwrap()
        .set_len(NOTE_FILE_LIMIT + 1)
        .unwrap();
    write(root, ".obsidian/app.json", "{ garbage");
    write(
        root,
        ".obsidian/daily-notes.json",
        r#"{"folder":"../out","format":3}"#,
    );
    write(root, ".obsidian/types.json", r#"{"types":{"a":"custom"}}"#);
    write(
        root,
        ".obsidian/bookmarks.json",
        r#"{"items":[{"type":"graph","title":"G"},{"type":"file","path":"gone.md"},7]}"#,
    );
    let report = import(&store, &options(root)).await;
    use ObsidianIssueKind as K;
    let found = kinds(&report.issues);
    for expected in [
        (K::TooLarge, "huge.iso", "104857601"),
        (K::Encoding, "latin.md", ""),
        (K::PluginSyntax, "plugin.md", "dataview"),
        (K::PluginSyntax, "plugin.md", "templater"),
        (K::PluginSyntax, "Desenho.excalidraw.md", "excalidraw"),
        (K::Setting, ".obsidian/app.json", ""),
        (K::Setting, ".obsidian/daily-notes.json", "folder"),
        (K::Setting, ".obsidian/daily-notes.json", "format"),
        (K::Setting, ".obsidian/types.json", "a"),
        (K::Setting, ".obsidian/bookmarks.json", "G"),
        (K::Setting, ".obsidian/bookmarks.json", ""),
        (K::Setting, ".obsidian/bookmarks.json", "gone.md"),
    ] {
        assert!(found.contains(&expected), "{expected:?} in {found:?}");
    }
    assert_eq!(found.len(), 12);
    assert_eq!((report.notes, report.files), (2, 0));
    let saved: Notebook = store.get(&report.notebook_id).await.unwrap();
    assert_eq!(saved.daily_folder, "");
    assert_eq!(saved.daily_format, "YYYY-MM-DD");
}

#[tokio::test]
async fn broken_links() {
    let (_dir, store) = new_store().await;
    let source = tempfile::tempdir().unwrap();
    let root = source.path();
    write(root, "Dir/Other note.md", "x");
    write(root, "pic.png", "x");
    write(
        root,
        "a.md",
        "[[other note#H|alias]] ![[pic.png]] [x](Dir/Other%20note.md) [[missing]] \
         ![[gone.png]] [y](nope.md) [z](https://example.com) `[[code]]` [[#h]]",
    );
    write(
        root,
        "c.canvas",
        r#"{"nodes":[{"type":"file","file":"lost.md"},{"type":"text","text":"[[absent]]"}]}"#,
    );
    let seen = preview(&store, root, None).await;
    use ObsidianIssueKind::BrokenLink as B;
    assert_eq!(
        kinds(&seen.issues),
        [
            (B, "a.md", "missing"),
            (B, "a.md", "gone.png"),
            (B, "a.md", "nope.md"),
            (B, "c.canvas", "lost.md"),
            (B, "c.canvas", "absent"),
        ]
    );
}

#[tokio::test]
async fn many_issues_are_counted() {
    let (_dir, store) = new_store().await;
    let source = tempfile::tempdir().unwrap();
    for i in 0..250 {
        write(source.path(), &format!("a{i}.md"), "```tasks\n```");
    }
    write(source.path(), "z.md", b"\xFF");
    let seen = preview(&store, source.path(), None).await;
    assert_eq!((seen.issues.len(), seen.more_issues), (200, 51));
    // What is not imported is never left out by remarks.
    assert_eq!(seen.issues[0].kind, ObsidianIssueKind::Encoding);
}

/// A directory link: a junction on Windows, which needs no privilege.
fn link_dir(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        let done = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([link, target])
            .output()
            .unwrap();
        assert!(done.status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[tokio::test]
async fn links_are_not_followed() {
    let (_dir, store) = new_store().await;
    let outside = tempfile::tempdir().unwrap();
    write(outside.path(), "secret.md", "x");
    let source = tempfile::tempdir().unwrap();
    write(source.path(), "a.md", "x");
    link_dir(outside.path(), &source.path().join("link"));
    link_dir(source.path(), &source.path().join("loop"));
    let report = import(&store, &options(source.path())).await;
    use ObsidianIssueKind::Symlink as S;
    assert_eq!(kinds(&report.issues), [(S, "link", ""), (S, "loop", "")]);
    assert_eq!((report.notes, report.folders), (1, 0));
}

#[tokio::test]
async fn updating() {
    let (_dir, store) = new_store().await;
    let source = vault();
    let root = source.path();
    let mut options = options(root);
    let first = import(&store, &options).await;
    let id = first.notebook_id;
    options.notebook_id = Some(id.clone());

    let again = import(&store, &options).await;
    assert_eq!((again.notes, again.files, again.folders), (0, 0, 0));
    assert_eq!(again.skipped, 11);
    let marks = |n: Notebook| n.bookmarks.len();
    assert_eq!(marks(store.get(&id).await.unwrap()), 4);

    write(root, "Início.md", "novo");
    write(root, "Anexos/foto.png", "nova");
    write(root, "Projetos/Nova.md", "n");
    let seen = preview(&store, root, Some(&id)).await;
    assert_eq!((seen.added, seen.changed, seen.unchanged), (1, 2, 9));

    let body = async |name: &str| {
        let all: Vec<Note> = store.list().await.unwrap();
        all.into_iter().find(|n| n.name == name).map(|n| n.body)
    };
    let files = async || {
        let all: Vec<NoteFile> = store.list().await.unwrap();
        let mut names: Vec<_> = all.into_iter().map(|f| (f.name, f.size)).collect();
        names.retain(|(n, _)| n.starts_with("foto"));
        names.sort();
        names
    };
    let skip = import(&store, &options).await;
    assert_eq!((skip.notes, skip.files, skip.skipped), (1, 0, 11));
    assert!(body("Início").await.unwrap().starts_with("# Olá"));

    options.conflict = ObsidianConflict::KeepBoth;
    let both = import(&store, &options).await;
    assert_eq!((both.notes, both.files), (1, 1));
    assert_eq!(body("Início 1").await.unwrap(), "novo");
    assert_eq!(
        files().await,
        [("foto 1.png".into(), 4), ("foto.png".into(), 5)]
    );
    // A second time finds the copies.
    let both = import(&store, &options).await;
    assert_eq!((both.notes, both.files), (0, 0));

    options.conflict = ObsidianConflict::Replace;
    let replaced = import(&store, &options).await;
    assert_eq!((replaced.notes, replaced.files), (1, 1));
    assert_eq!(body("Início").await.unwrap(), "novo");
    assert_eq!(
        files().await,
        [("foto 1.png".into(), 4), ("foto.png".into(), 4)]
    );
    let all: Vec<Note> = store.list().await.unwrap();
    let note = all.iter().find(|n| n.name == "Início").unwrap();
    let versions = store.note_versions(&note.id).await.unwrap();
    assert_eq!(versions.len(), 1);

    // What is in the trash does not count: it comes in again.
    let mut trashed = note.clone();
    trashed.trashed_at = Some(1);
    store.save(&trashed).await.unwrap();
    let restored = import(&store, &options).await;
    assert_eq!((restored.notes, restored.files), (1, 0));
    let again: Note = store.get(&trashed.id).await.unwrap();
    assert_eq!(again.trashed_at, Some(1));
}

#[tokio::test]
async fn case_and_options() {
    let (_dir, store) = new_store().await;
    let source = tempfile::tempdir().unwrap();
    write(source.path(), "Dir/Note.MD", "x");
    write(source.path(), "Dir/pic.png", "x");
    let n = notebook(&store).await;
    let folder = NoteFolder {
        notebook_id: n.id.clone(),
        name: "dir".into(),
        ..NoteFolder::default()
    };
    store.save(&folder).await.unwrap();
    let mut options = options(source.path());
    options.notebook_id = Some(n.id.clone());
    options.attachments = false;
    options.settings = false;
    let report = import(&store, &options).await;
    assert_eq!((report.notes, report.files, report.folders), (1, 0, 0));
    let saved: Notebook = store.get(&n.id).await.unwrap();
    assert_eq!(saved, n);

    options.notebook_id = Some("missing".into());
    let e = obsidian::import(&store, &options, sink(), &CancellationToken::new()).await;
    assert_eq!(e.unwrap_err().code, ErrorCode::NotFound);
    options.notebook_id = None;
    options.path = source.path().join("Dir/pic.png").display().to_string();
    let e = obsidian::import(&store, &options, sink(), &CancellationToken::new()).await;
    assert_eq!(e.unwrap_err().code, ErrorCode::InvalidInput);
    // Nothing was created by the failures.
    assert_eq!(store.list::<Notebook>().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_deleted_notebook_still_in_use() {
    let (_dir, store) = new_store().await;
    let source = tempfile::tempdir().unwrap();
    write(source.path(), "New.md", "new");
    let n = notebook(&store).await;
    let empty = notebook(&store).await;
    let note = Note {
        notebook_id: n.id.clone(),
        name: "Old".into(),
        body: "old".into(),
        ..Note::default()
    };
    store.save(&note).await.unwrap();
    for notebook in [&n, &empty] {
        let record = NoteRecord::Notebook(notebook.clone());
        store.notes_delete(&[record]).await.unwrap();
    }

    // Reading does not bring it back.
    let out = tempfile::tempdir().unwrap();
    let target = out.path().join("x");
    assert_eq!(export(&store, &n.id, &target).await.notes, 1);
    assert_eq!(std::fs::read(target.join("Old.md")).unwrap(), b"old");
    preview(&store, source.path(), Some(&n.id)).await;
    assert!(store.get::<Notebook>(&n.id).await.is_err());

    let mut options = options(source.path());
    options.notebook_id = Some(n.id.clone());
    options.settings = false;
    assert_eq!(import(&store, &options).await.notes, 1);
    assert_eq!(store.get::<Notebook>(&n.id).await.unwrap(), n);

    // With nothing in it, it was simply deleted.
    options.notebook_id = Some(empty.id.clone());
    let e = obsidian::import(&store, &options, sink(), &CancellationToken::new()).await;
    assert_eq!(e.unwrap_err().code, ErrorCode::NotFound);
}

#[tokio::test]
async fn cancelled_and_resumed() {
    let (_dir, store) = new_store().await;
    let source = tempfile::tempdir().unwrap();
    for i in 0..500 {
        write(
            source.path(),
            &format!("d{}/n{i}.md", i % 7),
            format!("{i}"),
        );
    }
    write(source.path(), "a.bin", "x");
    let mut options = options(source.path());
    let cancel = CancellationToken::new();
    let (tx, mut rx) = mpsc::channel(8);
    let token = cancel.clone();
    // The first progress comes after the first batch.
    let stop = tokio::spawn(async move {
        rx.recv().await;
        token.cancel();
    });
    let e = obsidian::import(&store, &options, tx, &cancel).await;
    stop.await.unwrap();
    assert_eq!(e.unwrap_err().code, ErrorCode::Cancelled);
    let some = store.list::<Note>().await.unwrap().len();
    assert!((1..500).contains(&some), "{some}");

    let made: Vec<Notebook> = store.list().await.unwrap();
    options.notebook_id = Some(made[0].id.clone());
    let report = import(&store, &options).await;
    assert_eq!(report.notes as usize, 500 - some);
    assert_eq!(report.skipped as usize, some);
    assert_eq!(store.list::<Note>().await.unwrap().len(), 500);
    assert_eq!(store.list::<NoteFolder>().await.unwrap().len(), 7);

    // A cancelled export leaves nothing readable behind.
    let out = tempfile::tempdir().unwrap();
    let target = out.path().join("x");
    let cancel = CancellationToken::new();
    cancel.cancel();
    let e = obsidian::export(&store, &made[0].id, &target, sink(), &cancel).await;
    assert_eq!(e.unwrap_err().code, ErrorCode::Cancelled);
    assert!(!target.exists());
}

#[tokio::test]
async fn export_of_hostile_names() {
    let (_dir, store) = new_store().await;
    let n = notebook(&store).await;
    let other = notebook(&store).await;
    let folder = async |id: &str, parent: Option<&str>, name: &str| {
        let folder = NoteFolder {
            id: id.into(),
            notebook_id: n.id.clone(),
            parent_id: parent.map(Into::into),
            name: name.into(),
        };
        store.save(&folder).await.unwrap();
    };
    folder("up", None, "..").await;
    folder("settings", None, ".obsidian").await;
    // A cycle, made by concurrent moves.
    folder("x", Some("y"), "x").await;
    folder("y", Some("x"), "y").await;
    let note = async |notebook: &Notebook, folder: Option<&str>, name: &str, trashed| {
        let note = Note {
            notebook_id: notebook.id.clone(),
            folder_id: folder.map(Into::into),
            name: name.into(),
            body: name.into(),
            trashed_at: trashed,
            ..Note::default()
        };
        store.save(&note).await.unwrap().id
    };
    note(&n, Some("up"), "../../escape", None).await;
    note(&n, Some("x"), "in cycle", None).await;
    note(&n, Some("gone"), "orphan", None).await;
    note(&n, None, "Same", None).await;
    note(&n, None, "same", None).await;
    note(&n, None, "SAME", None).await;
    note(&n, None, "CON", None).await;
    note(&n, None, "C:\\abs", None).await;
    let trashed = note(&n, None, "deleted", Some(1)).await;
    note(&other, None, "other", None).await;
    let pending = NoteFile {
        notebook_id: n.id.clone(),
        name: "pending.png".into(),
        content_id: "0".repeat(32),
        size: 9,
        ..NoteFile::default()
    };
    store.save(&pending).await.unwrap();
    let mut with_mark = n.clone();
    with_mark.bookmarks = vec![NoteBookmark::Note {
        id: trashed,
        subpath: None,
        title: Some("T".into()),
    }];
    store.save(&with_mark).await.unwrap();

    let out = tempfile::tempdir().unwrap();
    let target = out.path().join("t");
    let report = export(&store, &n.id, &target).await;
    let paths: Vec<_> = without_settings(&target).into_keys().collect();
    assert_eq!(
        paths,
        [
            "C__abs.md",
            "Same.md",
            "_",
            "_/_._.._escape.md",
            "_CON.md",
            "_obsidian",
            "orphan.md",
            "SAME 2.md",
            "same 1.md",
            "x",
            "x/in cycle.md",
            "y",
        ]
        .into_iter()
        .map(String::from)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
    );
    // Nothing beside the folder.
    assert_eq!(fs::read_dir(out.path()).unwrap().count(), 1);
    use ObsidianIssueKind as K;
    let found = kinds(&report.issues);
    assert!(found.contains(&(K::Renamed, "same.md", "same 1.md")));
    assert!(found.contains(&(K::Unreadable, "pending.png", "contentPending")));
    assert!(found.contains(&(K::Setting, ".obsidian/bookmarks.json", "T")));
    assert_eq!((report.notes, report.files), (8, 0));

    // Not empty any more.
    let e = obsidian::export(&store, &n.id, &target, sink(), &CancellationToken::new()).await;
    assert_eq!(e.unwrap_err().code, ErrorCode::InvalidInput);
    let app = fs::read(target.join(".obsidian/app.json")).unwrap();
    let app: Value = serde_json::from_slice(&app).unwrap();
    assert_eq!(app["attachmentFolderPath"], "Attachments");
}

#[tokio::test]
async fn registry() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("Notas");
    let newer = dir.path().join("Newer");
    fs::create_dir_all(&real).unwrap();
    fs::create_dir_all(&newer).unwrap();
    let text = json!({"vaults": {
        "a": {"path": real, "ts": 1},
        "b": {"path": newer, "ts": 2, "open": true},
        "c": {"path": dir.path().join("gone"), "ts": 3},
        "d": {"path": 5},
        "e": {"path": real, "ts": 9},
        "f": {"path": "relative"},
    }});
    let folder = dir.path().join("config");
    write(&folder, "obsidian.json", text.to_string());
    let broken = dir.path().join("broken");
    write(&broken, "obsidian.json", "{");
    let dirs: Vec<PathBuf> = vec![dir.path().join("none"), broken, folder];
    let found = obsidian::vaults_in(dirs).await.unwrap();
    let names: Vec<_> = found.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["Newer", "Notas"]);
}

#[tokio::test]
async fn two_thousand_notes() {
    let (_dir, store) = new_store().await;
    let source = tempfile::tempdir().unwrap();
    for i in 0..2000 {
        let text = format!("# Nota {i}\n\n[[n{}]] ação\n", (i + 1) % 2000).repeat(40);
        write(source.path(), &format!("d{}/n{i}.md", i % 20), text);
    }
    let options = options(source.path());
    let start = Instant::now();
    let seen = preview(&store, source.path(), None).await;
    let previewed = start.elapsed();
    let report = import(&store, &options).await;
    let imported = start.elapsed() - previewed;
    assert_eq!((seen.notes, report.notes), (2000, 2000));
    let out = tempfile::tempdir().unwrap();
    export(&store, &report.notebook_id, out.path()).await;
    let exported = start.elapsed() - previewed - imported;
    println!("preview {previewed:?}, import {imported:?}, export {exported:?}");
    assert_eq!(
        without_settings(out.path()),
        without_settings(source.path())
    );
}
