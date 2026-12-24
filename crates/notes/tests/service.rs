#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hostdeck_core::notes::*;
use hostdeck_core::{ErrorCode, Secret};
use hostdeck_notes::Notes;
use hostdeck_store::Store;
use hostdeck_vault::KdfParams;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::sync::broadcast::Receiver;

struct Deck {
    _dir: TempDir,
    store: Store,
    notes: Notes,
    book: String,
}

async fn deck() -> Deck {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("deck.db")).await.unwrap();
    let notes = Notes::start(store.clone());
    store
        .create_vault_with(Secret::new("master"), KdfParams::INSECURE_FAST)
        .await
        .unwrap();
    let book = notes
        .notebook_save(Notebook {
            name: "Work".into(),
            ..Notebook::default()
        })
        .await
        .unwrap()
        .id;
    Deck {
        _dir: dir,
        store,
        notes,
        book,
    }
}

fn note(id: &str) -> NoteItemRef {
    NoteItemRef::Note { id: id.into() }
}
fn folder(id: &str) -> NoteItemRef {
    NoteItemRef::Folder { id: id.into() }
}
fn file(id: &str) -> NoteItemRef {
    NoteItemRef::File { id: id.into() }
}

impl Deck {
    /// Creates `path` (without extension) and its folders. Returns the id.
    async fn add(&self, path: &str, body: &str) -> String {
        self.add_as(path, NoteFormat::Markdown, body).await
    }
    async fn add_as(&self, path: &str, format: NoteFormat, body: &str) -> String {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let dir = self.dir(dir).await;
        self.notes
            .create(&self.book, dir.as_deref(), name, format, body)
            .await
            .unwrap()
            .meta
            .id
    }
    async fn dir(&self, path: &str) -> Option<String> {
        self.notes
            .folder_ensure(&self.book, path)
            .await
            .unwrap()
            .map(|f| f.id)
    }
    async fn attach(&self, path: &str, data: &[u8]) -> String {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let dir = self.dir(dir).await;
        self.notes
            .file_add(&self.book, dir.as_deref(), name, data)
            .await
            .unwrap()
            .id
    }
    async fn body(&self, id: &str) -> String {
        self.notes.get(id).await.unwrap().body
    }
    async fn path(&self, id: &str) -> String {
        self.notes.get(id).await.unwrap().meta.path
    }
    async fn write(&self, id: &str, body: &str) {
        let revision = self.notes.get(id).await.unwrap().revision;
        self.notes.save(id, body, &revision).await.unwrap();
    }
    async fn target(&self, from: &str, target: &str) -> Option<String> {
        let found = self
            .notes
            .resolve(&self.book, Some(from), &[target.to_owned()])
            .await
            .unwrap();
        found[0].as_ref().map(|t| t.path.clone())
    }
    /// Paths of the notes found, sorted.
    async fn find(&self, query: &str) -> Vec<String> {
        let mut out = Vec::new();
        for found in self
            .notes
            .search(Some(&self.book), query, 100)
            .await
            .unwrap()
        {
            out.push(self.path(&found.note_id).await);
        }
        out.sort();
        out
    }
}

/// Everything announced until nothing arrives for a while.
async fn announced(events: &mut Receiver<NotesChanged>) -> Vec<NotesChanged> {
    let mut out = Vec::new();
    while let Ok(event) = tokio::time::timeout(Duration::from_millis(400), events.recv()).await {
        out.push(event.unwrap());
    }
    out
}

#[tokio::test]
async fn follows_the_vault() {
    let d = deck().await;
    let id = d.add("Note", "text").await;
    d.store.lock();
    assert_eq!(
        d.notes.get(&id).await.err().unwrap().code,
        ErrorCode::VaultLocked
    );
    assert_eq!(
        d.notes.save(&id, "x", "y").await.err().unwrap().code,
        ErrorCode::VaultLocked
    );
    d.store.unlock(Secret::new("master")).await.unwrap();
    // Right after unlocking: waits for the index.
    assert_eq!(d.body(&id).await, "text");
    for _ in 0..5 {
        d.store.lock();
        d.store.unlock(Secret::new("master")).await.unwrap();
        assert_eq!(d.notes.tree(&d.book).await.unwrap().notes.len(), 1);
    }
    // Another instance over a store that is already open.
    let other = Notes::start(d.store.clone());
    assert_eq!(other.get(&id).await.unwrap().body, "text");
}

#[tokio::test]
async fn creates_saves_and_detects_other_edits() {
    let d = deck().await;
    let a = d.add("Dir/Note", "one").await;
    let b = d.add("Dir/note", "two").await;
    assert_eq!(d.path(&b).await, "Dir/note 1");
    let canvas = d.add_as("Dir/Note", NoteFormat::Canvas, "{}").await;
    assert_eq!(d.path(&canvas).await, "Dir/Note");
    assert_eq!(d.notes.tree(&d.book).await.unwrap().folders.len(), 1);

    let old = d.notes.get(&a).await.unwrap().revision;
    let saved = d.notes.save(&a, "changed", &old).await.unwrap();
    assert_eq!(d.notes.get(&a).await.unwrap().revision, saved.revision);
    let e = d.notes.save(&a, "late", &old).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::RemoteChanged);
    assert_eq!(d.notes.versions(&a).await.unwrap().len(), 1);

    for name in [
        "", " ", "a/b", "a:b", ".hidden", "end.", "CON", "a#b", "x\n",
    ] {
        let e = d
            .notes
            .create(&d.book, None, name, NoteFormat::Markdown, "")
            .await
            .err()
            .unwrap();
        assert_eq!(e.code, ErrorCode::InvalidInput, "{name:?}");
    }
    let missing = d
        .notes
        .create(&d.book, Some("x"), "a", NoteFormat::Markdown, "")
        .await;
    assert_eq!(missing.err().unwrap().code, ErrorCode::NotFound);
}

#[tokio::test]
async fn announces_only_what_changed() {
    let d = deck().await;
    let id = d.add("Note", "text #tag").await;
    let mut events = d.notes.subscribe();
    announced(&mut events).await;

    d.write(&id, "longer text #tag").await;
    let changed = announced(&mut events).await;
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].notes, [id.as_str()]);
    assert!(changed[0].trees.is_empty() && !changed[0].notebooks);

    d.write(&id, "text #other").await;
    let changed = announced(&mut events).await;
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].trees, [d.book.as_str()]);

    // Written by the importer or the sync: one notice for all of them.
    let records: Vec<_> = (0..50)
        .map(|i| {
            NoteRecord::Note(Note {
                id: format!("n{i}"),
                notebook_id: d.book.clone(),
                name: format!("Imported {i}"),
                body: "[[Note]]".into(),
                ..Note::default()
            })
        })
        .collect();
    d.store.notes_save(&records).await.unwrap();
    let changed = announced(&mut events).await;
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].trees, [d.book.as_str()]);
    assert_eq!(d.notes.links(&id).await.unwrap().backlinks.len(), 50);

    d.notes.trash(&[note(&id)]).await.unwrap();
    let changed = announced(&mut events).await;
    assert_eq!(changed.len(), 1);
    assert!(changed[0].notes.is_empty());
}

#[tokio::test]
async fn recovers_from_missed_events() {
    let d = deck().await;
    let records: Vec<_> = (0..1200)
        .map(|i| {
            NoteRecord::Note(Note {
                id: format!("n{i}"),
                notebook_id: d.book.clone(),
                name: format!("Imported {i}"),
                ..Note::default()
            })
        })
        .collect();
    d.store.notes_save(&records).await.unwrap();
    let start = Instant::now();
    while d.notes.tree(&d.book).await.unwrap().notes.len() < 1200 {
        assert!(start.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_writes_are_not_lost() {
    let d = deck().await;
    let ids = [
        d.add("A", "").await,
        d.add("B", "").await,
        d.add("C", "").await,
    ];
    let mut tasks = Vec::new();
    for id in ids.clone() {
        let notes = d.notes.clone();
        tasks.push(tokio::spawn(async move {
            for i in 0..30 {
                let revision = notes.get(&id).await.unwrap().revision;
                let text = format!("text {i}");
                notes.save(&id, &text, &revision).await.unwrap();
                assert_eq!(notes.get(&id).await.unwrap().body, text);
            }
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    for id in ids {
        assert_eq!(d.body(&id).await, "text 29");
        assert_eq!(d.store.get::<Note>(&id).await.unwrap().body, "text 29");
    }
}

#[tokio::test]
async fn resolves_links_like_obsidian() {
    let d = deck().await;
    let root = d
        .add("Note", "# One\n## Two, three\n# Other\n\ntext ^b1")
        .await;
    let deep = d.add("a/b/c/Deep", "").await;
    let near = d.add("a/Note", "").await;
    let sibling = d.add("a/Sibling", "").await;
    d.add_as("a/Board", NoteFormat::Canvas, "{}").await;
    d.attach("files/pic.png", b"x").await;
    let trashed = d.add("Gone", "---\naliases: [Alias]\n---").await;

    for (from, target, wanted) in [
        (&deep, "note", Some("Note.md")),
        (&deep, "Note.md", Some("Note.md")),
        (&deep, "a/note", Some("a/Note.md")),
        (&deep, "c/deep", Some("a/b/c/Deep.md")),
        (&root, "b/deep", None),
        (&root, "DEEP", Some("a/b/c/Deep.md")),
        // The exact path comes before the same folder.
        (&sibling, "Note", Some("Note.md")),
        (&sibling, "./Note", Some("a/Note.md")),
        (&sibling, "../Note#One", Some("Note.md")),
        (&sibling, "../../Note", None),
        (&deep, "../../Sibling", Some("a/Sibling.md")),
        (&near, "/Sibling", None),
        (&near, "/a/Sibling", Some("a/Sibling.md")),
        (&near, "Board", None),
        (&near, "board.canvas", Some("a/Board.canvas")),
        (&near, "pic.png", Some("files/pic.png")),
        (&near, "pic", None),
        (&near, "#One", Some("a/Note")),
        (&near, "Alias", None),
        (&near, "files/pic%2Epng", Some("files/pic.png")),
        (&near, "", Some("a/Note")),
    ] {
        let found = d.target(from, target).await;
        let found = found.map(|p| p.replace("a/Note.md", "a/Note"));
        let wanted = wanted.map(|p| p.replace("a/Note.md", "a/Note"));
        assert_eq!(found, wanted, "{target:?}");
    }

    let found = |target: &str| {
        let (notes, book) = (d.notes.clone(), d.book.clone());
        let targets = [format!("/Note{target}")];
        async move {
            let found = notes.resolve(&book, None, &targets).await.unwrap();
            found[0].as_ref().unwrap().subpath_found
        }
    };
    for (subpath, wanted) in [
        ("#one", true),
        ("#Two three", true),
        ("#One#Two: three", true),
        ("#Other#Two, three", false),
        ("#^b1", true),
        ("#^b2", false),
        ("#Nope", false),
    ] {
        assert_eq!(found(subpath).await, wanted, "{subpath}");
    }

    d.notes.trash(&[note(&trashed)]).await.unwrap();
    assert_eq!(d.target(&root, "Gone").await, None);

    for (from, item, wanted) in [
        (Some(&deep), note(&near), "a/Note"),
        (Some(&near), note(&root), "Note"),
        (None, note(&deep), "Deep"),
    ] {
        let text = d.notes.link_text(from.map(String::as_str), &item).await;
        assert_eq!(text.unwrap(), wanted);
    }
}

#[tokio::test]
async fn the_same_folder_comes_before_the_shortest_path() {
    let d = deck().await;
    let from = d.add("long folder name/From", "").await;
    d.add("long folder name/X", "").await;
    d.add("b/X", "").await;
    let other = d.add("Other", "").await;
    assert_eq!(d.target(&from, "x").await.unwrap(), "long folder name/X.md");
    assert_eq!(d.target(&other, "x").await.unwrap(), "b/X.md");
}

#[tokio::test]
async fn renaming_rewrites_only_the_target() {
    let d = deck().await;
    let old = d.add("dir/Old name", "self [[Old name#H]]").await;
    let body = "---\r\nup: \"[[Old name|x]]\"\r\nother: '[[dir/Old name]]'\r\n---\r\n\
        [[old NAME]] ![[Old name#Head|alias]] [[ Old name ]] [[dir/Old name.md]]\r\n\
        [t](dir/Old%20name.md#h \"title\") [t](<Old name.md>) [[Old name else]]\r\n\
        `[[Old name]]` %%[[Old name]]%% [[/dir/Old name^]] | [[Old name\\|cell]]";
    let from = d.add("From", body).await;
    let canvas = r##"{"nodes":[{"id":"1","type":"file","file":"dir\/Old name.md","subpath":"#H"},
        {"id":"2","type":"text","text":"é \"q\"\n[[Old name|é]] end","x":1.50}],"edges":[]}"##;
    let board = d.add_as("Board", NoteFormat::Canvas, canvas).await;

    let count = d.notes.rename(&note(&old), "It's new", true).await.unwrap();
    assert_eq!(count, 3);
    assert_eq!(d.body(&old).await, "self [[It's new#H]]");
    let wanted = "---\r\nup: \"[[It's new|x]]\"\r\nother: '[[dir/It''s new]]'\r\n---\r\n\
        [[It's new]] ![[It's new#Head|alias]] [[ It's new ]] [[dir/It's new.md]]\r\n\
        [t](dir/It's%20new.md#h \"title\") [t](<It's new.md>) [[Old name else]]\r\n\
        `[[Old name]]` %%[[Old name]]%% [[/dir/Old name^]] | [[It's new\\|cell]]";
    assert_eq!(d.body(&from).await, wanted);
    assert_eq!(
        d.body(&board).await,
        canvas
            .replace("dir\\/Old name.md", "dir/It's new.md")
            .replace("[[Old name|", "[[It's new|")
    );
    // All of it still resolves.
    for link in d.notes.links(&from).await.unwrap().outgoing {
        if link.target.contains("new") {
            assert_eq!(link.resolved.unwrap().item, note(&old), "{}", link.target);
        }
    }

    let other = d.add("dir/Taken", "").await;
    let e = d.notes.rename(&note(&other), "it's NEW", true).await;
    assert_eq!(e.err().unwrap().code, ErrorCode::AlreadyExists);
    // Only the case.
    d.notes.rename(&note(&other), "TAKEN", true).await.unwrap();
    assert_eq!(
        d.notes.rename(&note(&old), "Quiet", false).await.unwrap(),
        0
    );
    assert_eq!(d.body(&from).await, wanted);
}

#[tokio::test]
async fn renaming_to_an_ambiguous_name_uses_the_path() {
    let d = deck().await;
    let from = d.add("From", "[[Old]] [a](Old.md)").await;
    let old = d.add("dir/Old", "").await;
    d.add("New", "").await;
    d.notes.rename(&note(&old), "New", true).await.unwrap();
    assert_eq!(d.body(&from).await, "[[dir/New]] [a](dir/New.md)");
}

#[tokio::test]
async fn links_to_others_are_not_taken_over() {
    let d = deck().await;
    let from = d
        .add(
            "From",
            "[[Plan|p]] [m](Plan.md#x) ![[pic.png]] [[in/Deep]] [[Nobody]]",
        )
        .await;
    let plan = d.add("long/folder/Plan", "").await;
    let deep = d.add("long/folder/in/Deep", "").await;
    let pic = d.attach("long/folder/pic.png", b"1").await;
    let other = d.add("Other", "").await;

    // Without updating links, everything stays as written.
    let quiet = d.notes.rename(&note(&other), "Plan", false).await;
    assert_eq!(quiet.unwrap(), 0);
    assert!(d.body(&from).await.starts_with("[[Plan|p]]"));
    d.notes.rename(&note(&other), "Other", false).await.unwrap();

    let count = d.notes.rename(&note(&other), "plan", true).await.unwrap();
    assert_eq!(count, 1);
    let moved = "[[folder/Plan|p]] [m](folder/Plan.md#x) ![[pic.png]] [[in/Deep]] [[Nobody]]";
    assert_eq!(d.body(&from).await, moved);

    // Moving an attachment, and renaming a folder with a note inside.
    let near = d.attach("much/longer/folder/pic.png", b"2").await;
    let count = d.notes.move_items(&[file(&near)], None).await.unwrap();
    assert_eq!(count, 1);
    d.add("x/Deep", "").await;
    let x = d.dir("x").await.unwrap();
    assert_eq!(d.notes.rename(&folder(&x), "in", true).await.unwrap(), 1);
    assert_eq!(
        d.body(&from).await,
        "[[folder/Plan|p]] [m](folder/Plan.md#x) ![[folder/pic.png]] [[folder/in/Deep]] [[Nobody]]"
    );
    let links = d.notes.links(&from).await.unwrap().outgoing;
    let items: Vec<_> = links
        .into_iter()
        .filter_map(|l| l.resolved.map(|r| r.item))
        .collect();
    assert_eq!(items, [note(&plan), note(&plan), file(&pic), note(&deep)]);
}

/// Small generator, so that a failure repeats.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

struct Seen {
    id: String,
    body: String,
    /// Path as written and where it leads.
    links: Vec<(String, Option<NoteItemRef>)>,
}

impl Deck {
    async fn seen(&self) -> Vec<Seen> {
        let mut out = Vec::new();
        for meta in self.notes.tree(&self.book).await.unwrap().notes {
            let body = self.body(&meta.id).await;
            let parsed = hostdeck_notes::parse::parse(meta.format, &body);
            let paths: Vec<_> = parsed.links.into_iter().map(|l| l.path).collect();
            let items = self.items(&meta.id, &paths).await;
            out.push(Seen {
                id: meta.id,
                body,
                links: paths.into_iter().zip(items).collect(),
            });
        }
        out
    }
    async fn items(&self, from: &str, paths: &[String]) -> Vec<Option<NoteItemRef>> {
        let found = self.notes.resolve(&self.book, Some(from), paths).await;
        let found = found.unwrap().into_iter();
        found.map(|t| t.map(|t| t.item)).collect()
    }
}

/// Text that may lead to `path`: part of it, all of it or a relative path.
fn some_link(random: &mut Random, path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    let mut link = match random.below(6) {
        0 => format!("/{path}"),
        1 => format!("../{path}"),
        2 => format!("./{}", parts[parts.len() - 1]),
        3 => path.to_owned(),
        _ => parts[random.below(parts.len())..].join("/"),
    };
    if link.ends_with(".md") && random.below(2) == 0 {
        link.truncate(link.len() - 3);
    }
    link
}

#[tokio::test]
async fn every_link_leads_to_the_same_item_after_random_changes() {
    const NAMES: &[&str] = &["a", "b", "A b", "c", "a.canvas"];
    const FILES: &[&str] = &["a.png", "b.png", "a", "b"];
    const DIRS: &[&str] = &["", "a", "b", "a/b", "b/a", "a/b/c", "c c"];
    let (mut renames, mut moves, mut rewritten) = (0, 0, 0);
    for seed in 1..=25_u64 {
        let d = deck().await;
        let random = &mut Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let at = |dir: &str, name: &str| format!("{dir}/{name}").trim_start_matches('/').to_owned();
        for _ in 0..8 {
            let path = at(random.pick(DIRS), random.pick(NAMES));
            d.add(&path, "").await;
        }
        for _ in 0..2 {
            let path = at(random.pick(DIRS), random.pick(&["a", "b"]));
            d.add_as(&path, NoteFormat::Canvas, "").await;
        }
        for _ in 0..4 {
            d.attach(&at(random.pick(DIRS), random.pick(FILES)), b"1")
                .await;
        }
        let tree = d.notes.tree(&d.book).await.unwrap();
        let mut paths = Vec::new();
        for meta in &tree.notes {
            paths.push(format!("{}.{}", meta.path, meta.format.extension()));
        }
        for file in &tree.files {
            let dir = tree
                .folders
                .iter()
                .find(|f| Some(&f.id) == file.folder_id.as_ref());
            paths.push(at(dir.map_or("", |f| &f.name), &file.name));
        }
        for meta in &tree.notes {
            let links: Vec<_> = (0..8)
                .map(|_| {
                    let path = random.pick(&paths).clone();
                    some_link(random, &path)
                })
                .collect();
            let body = if meta.format == NoteFormat::Canvas {
                serde_json::json!({ "nodes": [
                    { "type": "file", "file": random.pick(&paths) },
                    { "type": "text", "text": format!("\"é\"\n[[{}]] [[{}]]", links[0], links[1]) },
                ]})
                .to_string()
            } else {
                format!(
                    "---\nup: \"[[{}]]\"\n---\n[[{}]] [[{}|x]] ![[{}#h]] [[{}]] [t](<{}>) [t]({}) [[{}]]",
                    links[0],
                    links[1],
                    links[2],
                    links[3],
                    links[4],
                    links[5],
                    links[6].replace(' ', "%20"),
                    links[7]
                )
            };
            d.write(&meta.id, &body).await;
        }

        for step in 0..12 {
            let before = d.seen().await;
            let tree = d.notes.tree(&d.book).await.unwrap();
            let mut items: Vec<_> = tree.folders.iter().map(|f| folder(&f.id)).collect();
            // Folders are fewer, but change more.
            items.extend(items.clone());
            items.extend(tree.notes.iter().map(|n| note(&n.id)));
            items.extend(tree.files.iter().map(|f| file(&f.id)));
            let item = random.pick(&items).clone();
            let renamed = random.below(2) == 0;
            let result = if renamed {
                let names = if matches!(item, NoteItemRef::File { .. }) {
                    FILES
                } else {
                    NAMES
                };
                d.notes.rename(&item, random.pick(names), true).await
            } else {
                let mut chosen = vec![item.clone()];
                chosen.extend((0..random.below(3)).map(|_| random.pick(&items).clone()));
                let to = random.below(tree.folders.len() + 1);
                let to = tree.folders.get(to).map(|f| f.id.as_str());
                d.notes.move_items(&chosen, to).await
            };
            let count = match result {
                Ok(count) => count,
                Err(e) => {
                    let known = [ErrorCode::AlreadyExists, ErrorCode::InvalidInput];
                    assert!(known.contains(&e.code), "{e:?}");
                    0
                }
            };
            if renamed {
                renames += 1
            } else {
                moves += 1
            }
            rewritten += count;

            let mut changed = 0;
            for old in before {
                let cx = format!("seed {seed}, step {step}, {item:?}");
                let body = d.body(&old.id).await;
                changed += u32::from(body != old.body);
                let format = d.notes.get(&old.id).await.unwrap().meta.format;
                let parsed = hostdeck_notes::parse::parse(format, &body);
                let paths: Vec<_> = parsed.links.into_iter().map(|l| l.path).collect();
                let now = d.items(&old.id, &paths).await;
                let written: Vec<_> = old.links.iter().map(|(p, _)| p.clone()).collect();
                let unchanged = d.items(&old.id, &written).await;
                assert_eq!(paths.len(), old.links.len(), "{cx}");
                for (i, (path, target)) in old.links.iter().enumerate() {
                    if target.is_some() {
                        assert_eq!(&now[i], target, "{cx}: {path} -> {}", paths[i]);
                    }
                    // Nothing is rewritten without need.
                    if *path != paths[i] {
                        let own_name = renamed && target.as_ref() == Some(&item);
                        assert!(target.is_some(), "{cx}: {path}");
                        assert!(own_name || unchanged[i] != *target, "{cx}: {path}");
                    }
                }
            }
            assert_eq!(count, changed, "seed {seed}, step {step}");
        }
    }
    assert!(renames > 50 && moves > 50 && rewritten > 100);
}

#[tokio::test]
async fn moving_keeps_the_links_working() {
    let d = deck().await;
    let from = d
        .add("From", "[[a/x]] [[x]] [[a/sub/y]] [[y]] ![[a/p.png]]")
        .await;
    let x = d
        .add(
            "a/x",
            "[r](./sub/y.md) [[sub/y]] [[../From]] [u](../nope.md)",
        )
        .await;
    let y = d.add("a/sub/y", "[[../x]]").await;
    let pic = d.attach("a/p.png", b"1").await;
    let to = d.dir("b/c").await.unwrap();

    assert_eq!(d.notes.move_items(&[note(&x)], Some(&to)).await.unwrap(), 3);
    assert_eq!(
        d.body(&from).await,
        "[[b/c/x]] [[x]] [[a/sub/y]] [[y]] ![[a/p.png]]"
    );
    assert_eq!(
        d.body(&x).await,
        "[r](../../a/sub/y.md) [[sub/y]] [[../../From]] [u](../nope.md)"
    );
    assert_eq!(d.body(&y).await, "[[../../b/c/x]]");

    // A folder, with things inside it also selected.
    let a = d.dir("a").await.unwrap();
    let items = [folder(&a), note(&y), file(&pic)];
    d.notes.move_items(&items, Some(&to)).await.unwrap();
    assert_eq!(d.path(&y).await, "b/c/a/sub/y");
    // The end of the path is still the same, so these links stay as they were.
    assert_eq!(
        d.body(&from).await,
        "[[b/c/x]] [[x]] [[a/sub/y]] [[y]] ![[a/p.png]]"
    );
    assert_eq!(d.body(&y).await, "[[../../x]]");

    let b = d.dir("b").await.unwrap();
    let e = d.notes.move_items(&[folder(&b)], Some(&a)).await;
    assert_eq!(e.err().unwrap().code, ErrorCode::InvalidInput);

    d.notes.rename(&folder(&b), "B2", true).await.unwrap();
    assert_eq!(
        d.body(&from).await,
        "[[B2/c/x]] [[x]] [[a/sub/y]] [[y]] ![[a/p.png]]"
    );
    d.add("x", "").await;
    let e = d.notes.move_items(&[note(&x)], None).await;
    assert_eq!(e.err().unwrap().code, ErrorCode::AlreadyExists);
}

#[tokio::test]
async fn folder_cycles_become_the_root() {
    let d = deck().await;
    let folders = [
        ("f1", Some("f2")),
        ("f2", Some("f1")),
        ("f3", Some("f1")),
        ("f4", Some("no")),
    ];
    let records: Vec<_> = folders
        .into_iter()
        .map(|(id, parent)| {
            NoteRecord::Folder(NoteFolder {
                id: id.into(),
                notebook_id: d.book.clone(),
                parent_id: parent.map(str::to_owned),
                name: id.into(),
            })
        })
        .collect();
    d.store.notes_save(&records).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let id = d
        .notes
        .create(&d.book, Some("f3"), "n", NoteFormat::Markdown, "")
        .await
        .unwrap()
        .meta
        .id;
    assert_eq!(d.path(&id).await, "f1/f3/n");
    let tree = d.notes.tree(&d.book).await.unwrap();
    let parents: Vec<_> = tree
        .folders
        .iter()
        .map(|f| f.parent_id.as_deref())
        .collect();
    assert_eq!(parents, [None, None, Some("f1"), None]);
    // Moving one into the other really undoes the cycle.
    d.notes
        .move_items(&[folder("f1")], Some("f2"))
        .await
        .unwrap();
    assert_eq!(d.path(&id).await, "f2/f1/f3/n");
}

#[tokio::test]
async fn trash_restore_and_purge() {
    let d = deck().await;
    let a = d.add("dir/sub/A", "[[B]]").await;
    let b = d.add("B", "").await;
    let pic = d.attach("dir/p.png", b"abc").await;
    let dir = d.dir("dir").await.unwrap();
    d.notes.trash(&[folder(&dir)]).await.unwrap();
    let tree = d.notes.tree(&d.book).await.unwrap();
    assert!(tree.folders.is_empty());
    assert_eq!(
        tree.notes.iter().filter(|n| n.trashed_at.is_some()).count(),
        1
    );
    assert!(d.notes.links(&b).await.unwrap().backlinks.is_empty());

    d.add("a", "").await;
    d.add("p", "").await;
    d.notes
        .restore(&[note(&a), file(&pic)], None)
        .await
        .unwrap();
    assert_eq!(d.path(&a).await, "A 1");
    assert_eq!(d.notes.links(&b).await.unwrap().backlinks.len(), 1);

    let e = d.notes.purge(&[note(&a)]).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::InvalidInput);
    d.notes.trash(&[note(&a), file(&pic)]).await.unwrap();
    d.notes.purge(&[note(&a), file(&pic)]).await.unwrap();
    assert_eq!(
        d.notes.get(&a).await.err().unwrap().code,
        ErrorCode::NotFound
    );
    assert_eq!(
        d.notes.file_read(&pic).await.err().unwrap().code,
        ErrorCode::NotFound
    );
    // To the original folder while it exists.
    let c = d.add("keep/C", "").await;
    d.notes.trash(&[note(&c)]).await.unwrap();
    d.notes.restore(&[note(&c)], None).await.unwrap();
    assert_eq!(d.path(&c).await, "keep/C");

    d.notes.notebook_delete(&d.book).await.unwrap();
    assert!(d.notes.notebooks().await.unwrap().is_empty());
    assert!(d.store.list::<Note>().await.unwrap().is_empty());
}

#[tokio::test]
async fn attachments() {
    let d = deck().await;
    let a = d
        .notes
        .file_add(&d.book, None, "pic.PNG", b"1")
        .await
        .unwrap();
    let b = d
        .notes
        .file_add(&d.book, None, "Pic.png", b"2")
        .await
        .unwrap();
    assert_eq!(
        (a.mime.as_str(), b.name.as_str()),
        ("image/png", "Pic 1.png")
    );
    assert_eq!(d.notes.file_read(&b.id).await.unwrap(), b"2");
    d.store
        .notes_save(&[NoteRecord::File(NoteFile {
            id: "pending".into(),
            notebook_id: d.book.clone(),
            name: "x.pdf".into(),
            content_id: "0".repeat(32),
            ..NoteFile::default()
        })])
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let e = d.notes.file_read("pending").await.err().unwrap();
    assert_eq!(e.detail.as_deref(), Some("contentPending"));
}

#[tokio::test]
async fn backlinks_and_mentions() {
    let d = deck().await;
    let id = d
        .add("Server", "---\naliases: [Box one]\n---\n[[Server]]")
        .await;
    let from = d
        .add(
            "From",
            "é 🎉 [[server]] and [s](Server.md)\n\nThe server, servers, box ONE.\n`server` #server",
        )
        .await;
    let links = d.notes.links(&id).await.unwrap();
    assert_eq!(links.backlinks.len(), 1);
    let found = &links.backlinks[0];
    assert_eq!((found.note_id.as_str(), found.total), (from.as_str(), 1));
    assert_eq!(found.matches[0].ranges, [(5, 15), (20, 34)]);

    let mentions = d.notes.unlinked(&id).await.unwrap();
    assert_eq!(mentions.len(), 1);
    assert_eq!(
        mentions[0].matches,
        [NoteMatch {
            line: 3,
            text: "The server, servers, box ONE.".into(),
            ranges: vec![(4, 10), (21, 28)],
        }]
    );
}

#[tokio::test]
async fn searches() {
    let d = deck().await;
    d.add(
        "work/Alpha",
        "---\nstatus: Draft\nn: 3\ndate: 2026-05-10\nempty:\ndone: true\nlist: [x, y]\n---\n\
         # Head one\nred green\nblue\n\n## Next\nyellow #work/web\n\n- [ ] buy milk\n- [x] sell milk\n",
    )
    .await;
    d.add("home/Beta", "Red blue\n\ngreen yellow (a+b) #home\nCafé\n")
        .await;
    d.add("Gamma red", "nothing http://x.y\n").await;
    let (a, b, c) = ("work/Alpha", "home/Beta", "Gamma red");
    for (query, wanted) in [
        ("red", vec![c, b, a]),
        ("red green", vec![b, a]),
        ("\"red green\"", vec![a]),
        ("\"red green\" OR nothing", vec![c, a]),
        ("red -green", vec![c]),
        ("red (blue OR nothing) -milk", vec![c, b]),
        ("-red", vec![]),
        ("/r.d g/", vec![a]),
        ("/^blue$/", vec![a]),
        ("(a+b)", vec![b]),
        ("\"(a+b)\"", vec![b]),
        ("http://x.y", vec![c]),
        ("CAFÉ", vec![b]),
        ("file:red", vec![c]),
        ("file:.md", vec![c, b, a]),
        ("path:work", vec![a]),
        ("path:(work OR home)", vec![b, a]),
        ("content:red", vec![b, a]),
        ("match-case:Red", vec![b]),
        ("match-case:(red ignore-case:GREEN)", vec![a]),
        ("tag:#work", vec![a]),
        ("tag:work/web", vec![a]),
        ("tag:wor", vec![]),
        ("line:(red blue)", vec![b]),
        ("line:(red green)", vec![a]),
        ("block:(red blue)", vec![b, a]),
        ("block:(blue yellow)", vec![]),
        ("section:(red blue)", vec![b, a]),
        ("section:(blue yellow)", vec![b]),
        ("task:milk", vec![a]),
        ("task-todo:buy", vec![a]),
        ("task-todo:sell", vec![]),
        ("task-done:sell", vec![a]),
        ("[status]", vec![a]),
        ("[Status:draft]", vec![a]),
        ("[\"status\":\"Draft\"]", vec![a]),
        ("[status:Published OR Draft]", vec![a]),
        ("-[status]", vec![c, b]),
        ("[empty:null]", vec![a]),
        ("[status:null]", vec![]),
        ("[n:<5]", vec![a]),
        ("[n:>3]", vec![]),
        ("[n:>=3]", vec![a]),
        ("[n:3]", vec![a]),
        ("[date:>2026-05-01]", vec![a]),
        ("[done:true]", vec![a]),
        ("[list:y]", vec![a]),
    ] {
        let mut wanted: Vec<_> = wanted.into_iter().map(str::to_owned).collect();
        wanted.sort();
        assert_eq!(d.find(query).await, wanted, "{query}");
    }
    let deep = "(".repeat(500);
    for query in [
        "\"open", "(a", "a)", "/(/", "[x", "file:", "a OR", &deep, "[]",
    ] {
        let e = d.notes.search(None, query, 10).await.err().unwrap();
        assert_eq!(e.code, ErrorCode::InvalidInput, "{query}");
    }
    assert!(d.notes.search(None, " ", 10).await.unwrap().is_empty());

    let found = d.notes.search(None, "line:(red green)", 10).await.unwrap();
    assert_eq!(found[0].matches[0].line, 10);
    assert_eq!(found[0].matches[0].ranges, [(0, 3), (4, 9)]);
    assert_eq!(d.notes.search(None, "red", 1).await.unwrap().len(), 1);

    d.add("Many", &"needle\n".repeat(500)).await;
    let found = d.notes.search(None, "needle", 10).await.unwrap();
    assert_eq!(found[0].total, 500);
    assert!(found[0].matches.len() < 100);
}

#[tokio::test]
async fn tags_properties_and_entities() {
    let d = deck().await;
    let a = d
        .add("A", "---\ntags: [Work/Web]\nstart: 2026-01-02\nn: 1\nmixed: 1\n---\n#work #x [h](hostdeck://host/0192-ab)")
        .await;
    let b = d
        .add(
            "B",
            "---\nstart: 2026-01-02T10:00\nn: 2\nmixed: a\n---\n#work/api",
        )
        .await;
    let tags = d.notes.tags(&d.book).await.unwrap();
    let tags: Vec<_> = tags.iter().map(|t| (t.name.as_str(), t.count)).collect();
    assert_eq!(
        tags,
        [("Work", 2), ("work/api", 1), ("Work/Web", 1), ("x", 1)]
    );
    let properties = d.notes.properties(&d.book).await.unwrap();
    let kinds: Vec<_> = properties
        .iter()
        .map(|p| (p.name.as_str(), p.kind.as_str(), p.count))
        .collect();
    assert_eq!(
        kinds,
        [
            ("mixed", "text", 2),
            ("n", "number", 2),
            ("start", "datetime", 2),
            ("tags", "tags", 1)
        ]
    );
    assert_eq!(
        d.notes.property_values(&d.book, "N").await.unwrap(),
        ["1", "2"]
    );

    let found = d.notes.for_entity("host", "0192-ab").await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, a);
    assert!(d.notes.for_entity("host", "0192").await.unwrap().is_empty());
    assert_ne!(a, b);
}

#[tokio::test]
async fn graph() {
    let d = deck().await;
    let a = d.add("A", "[[B]] [[B]] [[Missing]] ![[p.png]] #t").await;
    d.add("B", "[[A]] [[C]]").await;
    d.add("C", "[[D]]").await;
    d.add("D", "").await;
    d.add("Alone", "").await;
    d.attach("p.png", b"1").await;
    let graph = async |options: NoteGraphOptions| {
        let graph = d.notes.graph(&d.book, &options).await.unwrap();
        let mut labels: Vec<_> = graph.nodes.into_iter().map(|n| n.label).collect();
        labels.sort();
        (labels.join(" "), graph.edges.len())
    };
    let options = NoteGraphOptions::default();
    assert_eq!(graph(options.clone()).await, ("A B C D".into(), 3));
    let all = NoteGraphOptions {
        tags: true,
        files: true,
        unresolved: true,
        orphans: true,
        ..options.clone()
    };
    assert_eq!(
        graph(all.clone()).await,
        ("#t A Alone B C D Missing p.png".into(), 6)
    );
    let near = |depth| NoteGraphOptions {
        center: Some(a.clone()),
        depth,
        ..options.clone()
    };
    assert_eq!(graph(near(1)).await, ("A B".into(), 1));
    assert_eq!(graph(near(2)).await, ("A B C".into(), 2));
    let query = NoteGraphOptions {
        query: "file:(A OR B)".into(),
        ..options
    };
    assert_eq!(graph(query).await, ("A B".into(), 1));
}

#[tokio::test]
async fn hostile_texts_do_not_stop_the_index() {
    let d = deck().await;
    let texts = [
        "[".repeat(50_000),
        "![[".repeat(20_000),
        "> ".repeat(20_000),
        "%%".repeat(20_001),
        "#".repeat(50_000),
        "- ".repeat(5_000),
        "---\n".repeat(5_000),
        "`$[[a](<b".repeat(5_000),
        "|a|b|\n|-|-|\n|[[\\||\u{0}]]|\u{feff}|\n".into(),
        "[a](\\".into(),
        "^".into(),
        "\u{feff}".into(),
    ];
    for (i, text) in texts.iter().enumerate() {
        let id = d.add(&format!("N{i}"), text).await;
        assert_eq!(d.body(&id).await, *text);
    }
    for (i, text) in [
        "{",
        "[]",
        "{\"nodes\":[1,{\"file\":3},{\"text\":\"\\ud800\"}]}",
        "",
    ]
    .iter()
    .enumerate()
    {
        d.add_as(&format!("C{i}"), NoteFormat::Canvas, text).await;
    }
    d.notes
        .graph(&d.book, &NoteGraphOptions::default())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_deleted_notebook_with_something_in_it_comes_back() {
    let d = deck().await;
    let id = d.add("dir/Note", "hours of work").await;
    let names = async || {
        let all = d.notes.notebooks().await.unwrap();
        let mut names: Vec<_> = all.into_iter().map(|n| n.name).collect();
        names.sort();
        names
    };
    let alive = async || d.store.get::<Notebook>(&d.book).await.is_ok();
    let mut events = d.notes.subscribe();
    announced(&mut events).await;

    // What another device leaves when it deletes the notebook and this one had edited the note.
    let lose = async || {
        let record = d.store.get::<Notebook>(&d.book).await.unwrap();
        let record = NoteRecord::Notebook(record);
        d.store.notes_delete(&[record]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    lose().await;
    let changed = announced(&mut events).await;
    assert!(changed.iter().any(|c| c.notebooks));
    assert_eq!(names().await, ["Work"]);
    assert_eq!(d.notes.tree(&d.book).await.unwrap().notes.len(), 1);
    assert_eq!(d.find("hours").await, ["dir/Note"]);
    // Reading does not bring it back, and it is still there after unlocking.
    d.store.lock();
    d.store.unlock(Secret::new("master")).await.unwrap();
    assert_eq!(names().await, ["Work"]);
    assert!(!alive().await);

    // Each kind of write does.
    d.write(&id, "more work").await;
    assert!(alive().await);
    lose().await;
    d.notes.rename(&note(&id), "Other", true).await.unwrap();
    assert!(alive().await);
    lose().await;
    d.attach("a.png", b"1").await;
    assert!(alive().await);
    lose().await;
    let mut book = d.notes.notebooks().await.unwrap().remove(0);
    book.name = "Renamed".into();
    d.notes.notebook_save(book).await.unwrap();
    assert!(alive().await);
    assert_eq!(names().await, ["Renamed"]);

    // Deleting it, before and after it is back.
    lose().await;
    d.notes.notebook_delete(&d.book).await.unwrap();
    assert!(names().await.is_empty());
    assert!(d.store.list::<Note>().await.unwrap().is_empty());

    // A notebook this device never heard of. Emptying it takes it away.
    let stray = Note {
        id: "stray".into(),
        notebook_id: "unknown".into(),
        name: "Stray".into(),
        trashed_at: Some(1),
        ..Note::default()
    };
    let record = NoteRecord::Note(stray);
    d.store.notes_save(&[record]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(names().await, ["Recovered"]);
    d.notes.purge(&[note("stray")]).await.unwrap();
    assert!(names().await.is_empty());
}

#[tokio::test]
async fn deleting_decides_again_when_the_records_changed() {
    let d = deck().await;
    let a = d.add("A", "text").await;
    let b = d.add("B", "text").await;
    d.notes.trash(&[note(&a), note(&b)]).await.unwrap();
    // Restored and rewritten by the sync, before the index knows it.
    let restored = Note {
        trashed_at: None,
        body: "rewritten".into(),
        ..d.store.get::<Note>(&a).await.unwrap()
    };
    let record = NoteRecord::Note(restored);
    d.store.notes_save(&[record]).await.unwrap();
    let e = d.notes.purge(&[note(&a)]).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidInput);
    assert_eq!(d.body(&a).await, "rewritten");

    // Still in the trash, with another name.
    let renamed = Note {
        name: "C".into(),
        ..d.store.get::<Note>(&b).await.unwrap()
    };
    let record = NoteRecord::Note(renamed);
    d.store.notes_save(&[record]).await.unwrap();
    d.notes.purge(&[note(&b)]).await.unwrap();
    assert!(d.store.get::<Note>(&b).await.is_err());

    let current = d.store.get::<Note>(&a).await.unwrap();
    let record = NoteRecord::Note(Note {
        body: "again".into(),
        ..current
    });
    d.store.notes_save(&[record]).await.unwrap();
    d.notes.notebook_delete(&d.book).await.unwrap();
    assert!(d.store.list::<Note>().await.unwrap().is_empty());
    assert!(d.notes.notebooks().await.unwrap().is_empty());
}

#[tokio::test]
async fn restores_into_a_folder() {
    let d = deck().await;
    let a = d.add("from/A", "").await;
    let pic = d.attach("from/p.png", b"1").await;
    let to = d.dir("to").await.unwrap();
    let items = [note(&a), file(&pic)];
    d.notes.trash(&items).await.unwrap();
    // The name is in use only in the original folder.
    d.add("from/A", "").await;
    d.attach("to/p.png", b"2").await;
    let missing = d.notes.restore(&items, Some("no")).await;
    assert_eq!(missing.unwrap_err().code, ErrorCode::NotFound);
    d.notes.restore(&items, Some(&to)).await.unwrap();
    assert_eq!(d.path(&a).await, "to/A");
    let restored = d.store.get::<NoteFile>(&pic).await.unwrap();
    assert_eq!(restored.name, "p 1.png");
    assert_eq!(restored.folder_id, Some(to));
}

#[tokio::test]
async fn attachment_names_are_cleaned_and_numbered() {
    let d = deck().await;
    for (name, wanted) in [
        ("shot [1]#2.png", "shot -1--2.png"),
        ("shot -1--2.png", "shot -1--2 1.png"),
        ("con.txt", "_con.txt"),
        ("...", "file"),
        ("", "file 1"),
    ] {
        let file = d.notes.file_add(&d.book, None, name, b"1").await.unwrap();
        assert_eq!(file.name, wanted);
    }
}

#[tokio::test]
async fn announces_the_content_of_an_attachment() {
    let d = deck().await;
    let id = d.attach("p.png", b"content").await;
    let expected = d.store.note_contents().await.unwrap().remove(0);
    let mut events = d.notes.subscribe();
    announced(&mut events).await;
    let mut writer = d.store.blob_writer("test", &expected.id).await.unwrap();
    writer.write(b"content").await.unwrap();
    writer.finish(&expected).await.unwrap();
    let changed = announced(&mut events).await;
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].trees, [d.book.as_str()]);
    assert!(changed[0].notes.is_empty() && !changed[0].notebooks);
    assert_eq!(d.notes.file_read(&id).await.unwrap(), b"content");
}

#[tokio::test]
async fn keeps_a_version_on_request() {
    let d = deck().await;
    let id = d.add("A", "one").await;
    d.write(&id, "two").await;
    // Too soon after the last one to be kept without asking.
    d.write(&id, "three").await;
    d.notes.keep_version(&id).await.unwrap();
    d.write(&id, "one").await;
    let mut texts = Vec::new();
    for version in d.notes.versions(&id).await.unwrap() {
        texts.push(d.notes.version(&version.id).await.unwrap());
    }
    assert!(texts.contains(&"three".to_owned()), "{texts:?}");
}

#[tokio::test]
async fn many_links_on_a_property_line_are_fast() {
    let d = deck().await;
    let links = "\"[[b]]\", ".repeat(100_000);
    let start = Instant::now();
    let id = d.add("A", &format!("---\na: [{links}]\n---\n")).await;
    // Quadratic would take minutes.
    assert!(start.elapsed() < Duration::from_secs(30));
    let outgoing = d.notes.links(&id).await.unwrap().outgoing;
    assert_eq!(outgoing[0].count, 100_000);
}

/// `cargo test -p hostdeck-notes --release --test service -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "benchmark"]
async fn benchmark_10k_notes() {
    const COUNT: usize = 10_000;
    let d = deck().await;
    let paragraph = "Restart the service after changing the configuration of the server and check \
        the logs. The deploy needs access to the network and a **recent** backup.\n\n";
    let mut bytes = 0;
    let records: Vec<_> = (0..COUNT)
        .map(|i| {
            let mut body = format!(
                "---\ntags: [area/{}, note]\nstatus: {}\nn: {i}\n---\n# Note {i}\n\n",
                i % 50,
                ["draft", "done"][i % 2],
            );
            for part in 0..(5 + i % 45) {
                body.push_str(&format!("## Part {part}\n\n{paragraph}"));
                if part % 5 == 0 {
                    let to = (i * 7 + part * 131) % COUNT;
                    body.push_str(&format!(
                        "- [ ] see [[Note {to}]] and [x](Note%20{}.md) #topic{} ^b{part}\n\n",
                        to / 2,
                        part % 9
                    ));
                }
            }
            bytes += body.len();
            NoteRecord::Note(Note {
                id: hostdeck_core::new_id(),
                notebook_id: d.book.clone(),
                name: format!("Note {i}"),
                body,
                ..Note::default()
            })
        })
        .collect();
    d.store.notes_save(&records).await.unwrap();
    println!("{COUNT} notes, {} MB", bytes / 1_000_000);
    d.store.lock();
    tokio::time::sleep(Duration::from_millis(500)).await;

    d.store.unlock(Secret::new("master")).await.unwrap();
    let time = Instant::now();
    let tree = d.notes.tree(&d.book).await.unwrap();
    println!("build with SQLite and first tree: {:?}", time.elapsed());
    assert_eq!(tree.notes.len(), COUNT);
    let time = Instant::now();
    d.notes.tree(&d.book).await.unwrap();
    println!("tree: {:?}", time.elapsed());

    for query in [
        "zzz",
        "service",
        "configuration backup",
        "/deploy\\s+needs/",
        "line:(topic3 see)",
        "tag:area/7 [status:draft]",
    ] {
        let time = Instant::now();
        let found = d.notes.search(Some(&d.book), query, 100).await.unwrap();
        println!(
            "search {query}: {:?} ({} notes)",
            time.elapsed(),
            found.len()
        );
    }
    let id = tree.notes[1234].id.clone();
    for i in 0..3 {
        let doc = d.notes.get(&id).await.unwrap();
        let time = Instant::now();
        let text = format!("{}more {i}\n", doc.body);
        d.notes.save(&id, &text, &doc.revision).await.unwrap();
        println!("save: {:?}", time.elapsed());
    }
    let time = Instant::now();
    d.notes.links(&id).await.unwrap();
    println!("links: {:?}", time.elapsed());
    let time = Instant::now();
    d.notes.unlinked(&id).await.unwrap();
    println!("unlinked: {:?}", time.elapsed());
    let time = Instant::now();
    let graph = d.notes.graph(&d.book, &NoteGraphOptions::default()).await;
    println!(
        "graph: {:?} ({} edges)",
        time.elapsed(),
        graph.unwrap().edges.len()
    );
    let time = Instant::now();
    let count = d.notes.rename(&note(&id), "Another", true).await.unwrap();
    println!("rename: {:?} ({count} notes)", time.elapsed());
    let time = Instant::now();
    let base = "views:\n  - type: table\n    name: T\n";
    let result = d.notes.base_query(&d.book, base, None, None, 0).await;
    println!("base: {:?} (ok: {})", time.elapsed(), result.is_ok());
}
