use crate::server::{Answer, Server};
use crate::*;
use std::path::{Path, PathBuf};

/// Every file, with its path relative to the folder.
fn files(root: &Path) -> Vec<(String, String)> {
    fn add(root: &Path, at: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                add(root, &path, out);
            } else {
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((
                    name,
                    String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned(),
                ));
            }
        }
    }
    let mut out = Vec::new();
    add(root, root, &mut out);
    out.sort();
    out
}
fn names(root: &Path) -> Vec<String> {
    files(root).into_iter().map(|f| f.0).collect()
}
fn edit(path: &Path, from: &str, to: &str) {
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.contains(from), "{text}");
    std::fs::write(path, text.replace(from, to)).unwrap();
}

const SECRETS: [&str; 5] = [
    "coll-token-1",
    "var-secret-1",
    "folder-secret-1",
    "req-password-1",
    "cert-phrase-1",
];

/// "Shop" with secrets everywhere, moved to a folder.
async fn linked(url: &str) -> (Deck, PathBuf) {
    let d = deck().await;
    let mut collection = d.collection().await;
    collection.auth = bearer(SECRETS[0]);
    collection.variables = vec![var("base", url), secret_var("key", SECRETS[1])];
    collection.color = Some("#ff0000".into());
    collection.settings.max_redirects = Some(3);
    collection.client_certs = vec![ApiClientCert {
        host: "a.test".into(),
        passphrase: ApiValue::plain(SECRETS[4]),
        ..ApiClientCert::default()
    }];
    d.api.collection_save(collection).await.unwrap();
    let folder = d.folder("Orders", None).await;
    let folder = d
        .api
        .folder_save(ApiFolder {
            variables: vec![secret_var("fk", SECRETS[2])],
            settings: ApiSettings {
                keep_method: Some(true),
                ..ApiSettings::default()
            },
            ..folder
        })
        .await
        .unwrap();
    let mut list = d.new_request("List", "{{base}}/list?k=1");
    list.folder_id = Some(folder.id.clone());
    list.auth = auth(
        ApiAuthKind::Basic,
        &[("username", "ana"), ("password", SECRETS[3])],
    );
    let list = d.save(list).await;
    d.add("Ping", "{{base}}/ping").await;
    let example = ApiExample {
        collection_id: d.id.clone(),
        request_id: list.id,
        name: "OK".into(),
        status: 200,
        body: "{}".into(),
        ..ApiExample::default()
    };
    d.api.example_save(example).await.unwrap();
    let root = d.dir.path().join("repo").join("shop");
    let c = d.api.link_create(&d.id, &root).await.unwrap();
    assert_eq!(c.id, d.id);
    assert_eq!(c.link.as_ref().unwrap().path, root.to_string_lossy());
    (d, root)
}

impl Deck {
    async fn find(&self, name: &str) -> ApiRequestDoc {
        let tree = self.api.tree(&self.id).await.unwrap();
        let id = &tree
            .requests
            .iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("{name}: {tree:?}"))
            .id;
        self.api.request(&self.id, id).await.unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn no_secret_is_ever_in_the_folder() {
    let server = Server::echo().await;
    let (d, root) = linked(&server.url).await;
    let clean = || {
        for (name, text) in files(&root) {
            for secret in
                SECRETS
                    .iter()
                    .chain(&["second-password", "draft-password", "local-value-x"])
            {
                assert!(!text.contains(secret), "{name}: {text}");
            }
            assert!(!text.contains("local-"), "{name}: {text}");
        }
    };
    clean();
    let c = d.collection().await;
    for value in [
        &c.auth.params["token"],
        &c.variables[1].value,
        &c.client_certs[0].passphrase,
    ] {
        assert!(d.kept(value).await.starts_with("local-"));
    }
    assert_eq!(
        (c.color.as_deref(), c.settings.max_redirects),
        (Some("#ff0000"), Some(3))
    );
    let tree = d.api.tree(&d.id).await.unwrap();
    assert_eq!(tree.folders[0].settings.keep_method, Some(true));
    d.kept(&tree.folders[0].variables[0].value).await;

    // They still work, and other values do not go to the files either.
    let mut list = d.find("List").await.request;
    list.headers = vec![param("K", "{{key}}"), param("F", "{{fk}}")];
    let sent: serde_json::Value = serde_json::from_str(&body(&d.send(&list).await)).unwrap();
    assert_eq!(sent["headers"]["k"], SECRETS[1]);
    assert_eq!(sent["headers"]["f"], SECRETS[2]);
    // "ana:req-password-1"
    assert_eq!(
        sent["headers"]["authorization"],
        "Basic YW5hOnJlcS1wYXNzd29yZC0x"
    );
    let old = d.kept(&list.auth.params["password"]).await;
    list.auth
        .params
        .insert("password".into(), ApiValue::plain("second-password"));
    let list = d.save(list).await;
    let id = d.kept(&list.auth.params["password"]).await;
    assert_eq!(id, old);
    assert_eq!(d.secret(&id).await.unwrap(), "second-password");
    let mut draft = list.clone();
    draft
        .auth
        .params
        .insert("password".into(), ApiValue::plain("draft-password"));
    d.api.draft_set(&d.id, &list.id, Some(draft)).await.unwrap();
    d.api
        .local_value_set(
            &d.id,
            "collection",
            "base",
            Some(ApiValue::plain("local-value-x")),
            false,
        )
        .await
        .unwrap();
    clean();

    // What the core keeps about the folder does not go to the interface.
    let local = d.api.local(&d.id).await.unwrap();
    assert!(local.link.is_none());
    let raw: ApiLocal = d.store.get(&d.id).await.unwrap();
    let link = raw.link.unwrap();
    assert!(!link.secrets.is_empty());
    assert!(
        link.secrets
            .values()
            .all(|v| v.value.is_empty() && v.secret_id.is_some())
    );
    let text = serde_json::to_string(&(local, link)).unwrap();
    assert!(SECRETS.iter().all(|s| !text.contains(s)));

    // Nothing of it is left in the records that sync.
    assert!(d.store.list::<ApiRequest>().await.unwrap().is_empty());
    assert!(d.store.list::<ApiCollection>().await.unwrap().is_empty());

    // The values are deleted with the collection, and the files stay.
    let before = names(&root);
    d.api.collection_delete(&d.id).await.unwrap();
    assert_eq!(d.secret(&id).await, None);
    assert_eq!(names(&root), before);
    assert!(d.api.collections().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_changed_is_written() {
    let (d, root) = linked("http://x").await;
    assert_eq!(
        names(&root),
        [
            ".resources/definition.yaml",
            "Orders/.resources/List.resources/examples/OK.example.yaml",
            "Orders/.resources/definition.yaml",
            "Orders/List.request.yaml",
            "Ping.request.yaml",
        ]
    );
    std::fs::write(root.join("Orders/README.md"), "mine").unwrap();
    edit(
        &root.join("Ping.request.yaml"),
        "method:",
        "# a comment\nmethod:",
    );
    let before = files(&root);
    let list = d.find("List").await;
    let mut changed = list.request.clone();
    changed.url = "{{base}}/other".into();
    let saved = d
        .api
        .request_save(changed, Some(&list.revision))
        .await
        .unwrap();
    let after = files(&root);
    let differ: Vec<_> = before
        .iter()
        .zip(&after)
        .filter(|(a, b)| a != b)
        .map(|(a, _)| a.0.as_str())
        .collect();
    assert_eq!(differ, ["Orders/List.request.yaml"]);

    // A new name, or another place, moves the file with its examples and keeps the id.
    let mut renamed = saved.request.clone();
    renamed.name = "All orders".into();
    let renamed = d.save(renamed).await;
    assert_eq!(renamed.id, list.request.id);
    let folder = d
        .api
        .folder_save(ApiFolder {
            collection_id: d.id.clone(),
            name: "Sales".into(),
            ..ApiFolder::default()
        })
        .await
        .unwrap();
    let orders = d
        .api
        .tree(&d.id)
        .await
        .unwrap()
        .folders
        .iter()
        .find(|f| f.name == "Orders")
        .unwrap()
        .clone();
    d.api
        .items_move(
            &d.id,
            &[ApiItemRef::Folder(orders.id.clone())],
            Some(&folder.id),
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        names(&root),
        [
            ".resources/definition.yaml",
            "Ping.request.yaml",
            "Sales/.resources/definition.yaml",
            "Sales/Orders/.resources/All orders.resources/examples/OK.example.yaml",
            "Sales/Orders/.resources/definition.yaml",
            "Sales/Orders/All orders.request.yaml",
            "Sales/Orders/README.md",
        ]
    );
    let tree = d.api.tree(&d.id).await.unwrap();
    assert!(tree.folders.iter().any(|f| f.id == orders.id));
    assert_eq!(d.api.examples(&d.id, &renamed.id).await.unwrap().len(), 1);
    d.kept(&d.find("All orders").await.request.auth.params["password"])
        .await;

    let ApiItemRef::Folder(copy) = d
        .api
        .item_duplicate(&d.id, &ApiItemRef::Folder(orders.id.clone()))
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        d.outline().await,
        [
            "Ping",
            "Sales/",
            "  Orders/",
            "    All orders",
            "  Orders 2/",
            "    All orders"
        ]
    );
    d.api
        .items_delete(&d.id, &[ApiItemRef::Folder(copy)])
        .await
        .unwrap();
    // What is not ours stays.
    d.api
        .items_delete(&d.id, &[ApiItemRef::Folder(folder.id)])
        .await
        .unwrap();
    assert_eq!(
        names(&root),
        [
            ".resources/definition.yaml",
            "Ping.request.yaml",
            "Sales/Orders/README.md"
        ]
    );
    assert_eq!(d.outline().await, ["Ping"]);
    assert!(
        std::fs::read_to_string(root.join("Ping.request.yaml"))
            .unwrap()
            .contains("# a comment")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_from_outside_are_followed_and_not_overwritten() {
    let (d, root) = linked("http://x").await;
    let doc = d.find("Ping").await;
    let mut draft = doc.request.clone();
    draft.url = "http://draft".into();
    d.api
        .draft_set(&d.id, &doc.request.id, Some(draft.clone()))
        .await
        .unwrap();
    let mut events = d.api.subscribe();
    edit(&root.join("Ping.request.yaml"), "/ping", "/changed");

    // Before the change is seen by itself, a save already refuses to go over it.
    let refused = d.api.request_save(draft.clone(), Some(&doc.revision)).await;
    assert_eq!(code(refused), ErrorCode::Conflict);
    let event = tokio::time::timeout(Duration::from_secs(10), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(event.collections.contains(&d.id));
    let now = d.find("Ping").await;
    assert_eq!(now.request.url, "{{base}}/changed");
    assert_ne!(now.revision, doc.revision);
    assert_eq!(now.draft.unwrap().url, "http://draft");

    // Seen by the watcher alone, also when git moves it.
    edit(&root.join("Ping.request.yaml"), "/changed", "/again");
    until("the edit", || async {
        d.find("Ping").await.request.url.ends_with("/again")
    })
    .await;
    std::fs::create_dir(root.join("New")).unwrap();
    std::fs::rename(
        root.join("Ping.request.yaml"),
        root.join("New/Ping.request.yaml"),
    )
    .unwrap();
    until("the move", || async {
        d.outline().await.contains(&"New/".to_owned())
    })
    .await;
    let moved = d.find("Ping").await;
    assert_eq!(moved.request.id, doc.request.id);
    assert!(moved.draft.is_some());

    // A file with a problem does not hide the others.
    std::fs::write(
        root.join("Bad.request.yaml"),
        "<<<<<<< HEAD\nurl: a\n=======\n",
    )
    .unwrap();
    until("the problem", || async {
        !d.api.tree(&d.id).await.unwrap().problems.is_empty()
    })
    .await;
    let tree = d.api.tree(&d.id).await.unwrap();
    assert_eq!(tree.problems[0].path, "Bad.request.yaml");
    assert_eq!(tree.requests.len(), 2);

    // Overwriting on purpose.
    let mut forced = draft;
    forced.url = "http://forced".into();
    edit(&root.join("New/Ping.request.yaml"), "/again", "/theirs");
    d.api.request_save(forced, None).await.unwrap();
    assert_eq!(d.find("Ping").await.request.url, "http://forced");
}

#[tokio::test(flavor = "multi_thread")]
async fn scripts_changed_outside_ask_again() {
    let server = Server::echo().await;
    let (d, root) = linked(&server.url).await;
    let mut ping = d.find("Ping").await.request;
    ping.scripts.test = "pm.test('mine', () => {});".into();
    let ping = d.save(ping).await;
    // Written here: allowed.
    assert_eq!(
        d.api.tree(&d.id).await.unwrap().scripts,
        ApiScriptAccess::Allowed
    );
    assert_eq!(d.send(&ping).await.tests.len(), 1);
    edit(&root.join("Ping.request.yaml"), "'mine'", "'theirs'");
    until("asking", || async {
        d.api.tree(&d.id).await.unwrap().scripts == ApiScriptAccess::Ask
    })
    .await;
    let ping = d.find("Ping").await.request;
    let result = d.send(&ping).await;
    assert!(result.scripts_blocked && result.tests.is_empty());
    // Another edit here does not allow the one that came.
    let mut list = d.find("List").await.request;
    list.scripts.test = "pm.test('also mine', () => {});".into();
    d.save(list).await;
    assert_eq!(
        d.api.tree(&d.id).await.unwrap().scripts,
        ApiScriptAccess::Ask
    );
    d.api.scripts_allow(&d.id, true).await.unwrap();
    assert_eq!(d.send(&ping).await.tests[0].name, "theirs");
}

#[tokio::test(flavor = "multi_thread")]
async fn opens_a_clone_locates_and_detaches() {
    let (_first, root) = linked("http://x").await;
    // Another computer: only the files.
    let other = deck().await;
    let clone = other.dir.path().join("clone");
    copy(&root, &clone);
    let c = other.api.link_open(&clone).await.unwrap();
    assert_eq!(c.name, "Shop");
    // The values are to be filled in: they are known to be secret and are empty.
    let key = c.variables.iter().find(|v| v.key == "key").unwrap();
    assert!(key.secret && key.value == ApiValue::default());
    assert_eq!(c.auth.params["token"], ApiValue::default());
    let again = other.api.link_open(&clone).await.unwrap();
    assert_eq!(again.id, c.id);
    assert!(other.api.link_open(&clone.join("Orders")).await.is_err());
    let nothing = other.api.link_open(other.dir.path()).await;
    assert!(nothing.is_err());

    // Filling one in does not change the file for the others.
    let before = files(&clone);
    let mut filled = c.clone();
    filled
        .variables
        .iter_mut()
        .find(|v| v.key == "key")
        .unwrap()
        .value = ApiValue::plain("filled-value");
    filled
        .auth
        .params
        .insert("token".into(), ApiValue::plain("filled-token"));
    other.api.collection_save(filled).await.unwrap();
    assert_eq!(files(&clone), before);

    // The folder goes away and comes back somewhere else.
    let moved = other.dir.path().join("moved");
    std::fs::rename(&clone, &moved).unwrap();
    let find = || async {
        other
            .api
            .collections()
            .await
            .unwrap()
            .into_iter()
            .find(|x| x.id == c.id)
            .unwrap()
    };
    until("the missing folder", || async {
        find().await.link.unwrap().error.is_some()
    })
    .await;
    let c2 = other.api.link_locate(&c.id, &moved).await.unwrap();
    assert!(c2.link.unwrap().error.is_none());
    let id = other
        .kept(&c2.variables.iter().find(|v| v.key == "key").unwrap().value)
        .await;
    assert_eq!(other.secret(&id).await.unwrap(), "filled-value");

    // After closing the app.
    other.lock_and_unlock().await;
    assert_eq!(other.api.tree(&c.id).await.unwrap().requests.len(), 2);

    let back = other.api.link_detach(&c.id).await.unwrap();
    assert!(back.link.is_none());
    let shared = other.kept(&back.auth.params["token"]).await;
    assert!(!shared.starts_with("local-"));
    assert_eq!(other.secret(&shared).await.unwrap(), "filled-token");
    assert_eq!(other.secret(&id).await, None);
    let tree = other.api.tree(&c.id).await.unwrap();
    assert_eq!(tree.requests.len(), 2);
    let list = tree.requests.iter().find(|r| r.name == "List").unwrap();
    assert_eq!(
        other.api.examples(&c.id, &list.id).await.unwrap()[0].body,
        "{}"
    );
    assert_eq!(files(&moved), before);
    std::fs::remove_dir_all(&moved).unwrap();
    tokio::time::sleep(POLL * 4).await;
    assert_eq!(other.api.tree(&c.id).await.unwrap().requests.len(), 2);
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for (name, text) in files(from) {
        let path = to.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_literal_secret_in_a_file_does_not_reach_the_interface() {
    let (d, root) = linked("http://x").await;
    let file = root.join("Orders/List.request.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    let at = text.find("{{vault:portopus-").unwrap();
    let end = at + text[at..].find("}}").unwrap() + 2;
    std::fs::write(&file, text.replace(&text[at..end], "typed-by-hand")).unwrap();
    until("the typed secret", || async {
        let request = d.find("List").await.request;
        let value = &request.auth.params["password"];
        assert_ne!(value.value, "typed-by-hand");
        d.secret(value.secret_id.as_deref().unwrap()).await.unwrap() == "typed-by-hand"
    })
    .await;
    // The next time the request is saved, it goes away from the file.
    let mut request = d.find("List").await.request;
    request.url = "http://y".into();
    d.save(request).await;
    assert!(
        !std::fs::read_to_string(&file)
            .unwrap()
            .contains("typed-by-hand")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_named_by_someone_else_is_not_sent() {
    let server = Server::start(|_| Answer::json("{}")).await;
    let (d, root) = linked(&server.url).await;
    let mine = d.dir.path().join("mine.txt");
    let private = d.dir.path().join("private.txt");
    std::fs::write(&mine, "MINE").unwrap();
    std::fs::write(&private, "PRIVATE").unwrap();
    let mut ping = d.find("Ping").await.request;
    ping.method = "POST".into();
    ping.body.mode = ApiBodyMode::File;
    ping.body.file_path = Some(mine.to_string_lossy().into_owned());
    let refused = |result: ApiResult| {
        let error = result.failure.unwrap().error.unwrap();
        assert_eq!(error.detail.as_deref(), Some("fileNotChosen"));
    };
    // Neither sending, nor a draft, nor saving gives permission.
    refused(d.send(&ping).await);
    d.api
        .draft_set(&d.id, &ping.id, Some(ping.clone()))
        .await
        .unwrap();
    let ping = d.save(ping).await;
    refused(d.send(&ping).await);
    d.api
        .files_allow(&d.id, vec![mine.to_string_lossy().into_owned()])
        .await
        .unwrap();
    assert!(d.send(&ping).await.response.is_some());
    assert_eq!(server.last().body, "MINE");

    edit(&root.join("Ping.request.yaml"), "mine.txt", "private.txt");
    until("the other path", || async {
        d.find("Ping")
            .await
            .request
            .body
            .file_path
            .unwrap()
            .contains("private")
    })
    .await;
    let theirs = d.find("Ping").await.request;
    refused(d.send(&theirs).await);
    let through_script = ApiRequest {
        body: ApiBody::default(),
        scripts: ApiScripts {
            pre_request: "await pm.execution.runRequest('Ping');".into(),
            ..ApiScripts::default()
        },
        ..theirs.clone()
    };
    d.send(&through_script).await;
    let run = ApiRunOptions {
        collection_id: d.id.clone(),
        iterations: 1,
        ..ApiRunOptions::default()
    };
    d.api
        .run(run, &|_| {}, &CancellationToken::new())
        .await
        .unwrap();
    let mut grpc = theirs.clone();
    grpc.kind = ApiRequestKind::Grpc;
    grpc.body = ApiBody::default();
    grpc.grpc = ApiGrpc {
        proto_paths: vec![private.to_string_lossy().into_owned()],
        service: "a.B".into(),
        method: "C".into(),
        ..ApiGrpc::default()
    };
    let services = d
        .api
        .grpc_services(call(&grpc, None), &CancellationToken::new())
        .await;
    assert_eq!(
        services.unwrap_err().detail.as_deref(),
        Some("fileNotChosen")
    );
    assert!(server.got().iter().all(|g| !g.body.contains("PRIVATE")));
}

#[tokio::test(flavor = "multi_thread")]
async fn links_that_lead_out_are_refused() {
    let (d, root) = linked("http://x").await;
    let outside = d.dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(
        outside.join("Stolen.request.yaml"),
        "$kind: http-request\nurl: http://z\nmethod: GET\n",
    )
    .unwrap();
    let link = root.join("Sneaky");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success());
    }
    d.api
        .request_save(
            ApiRequest {
                name: "Another".into(),
                ..d.new_request("Another", "http://x")
            },
            None,
        )
        .await
        .unwrap();
    assert!(
        !d.outline().await.iter().any(|n| n.contains("Stolen")),
        "{:?}",
        d.outline().await
    );
    // A folder with that name goes next to the link, not through it.
    let folder = d
        .api
        .folder_save(ApiFolder {
            collection_id: d.id.clone(),
            name: "Sneaky".into(),
            ..ApiFolder::default()
        })
        .await
        .unwrap();
    let mut inside = d.new_request("In", "http://x");
    inside.folder_id = Some(folder.id);
    d.save(inside).await;
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_named_by_someone_else_does_not_reach_the_vault() {
    let (d, _root) = linked("http://x").await;
    let mine = d.dir.path().join("mine.txt");
    let private = d.dir.path().join("private.txt");
    std::fs::write(&mine, "MINE").unwrap();
    std::fs::write(&private, "PRIVATE").unwrap();
    let (mine, private) = (
        mine.to_string_lossy().into_owned(),
        private.to_string_lossy().into_owned(),
    );
    d.api.files_allow(&d.id, vec![mine.clone()]).await.unwrap();
    let mut ping = d.find("Ping").await.request;
    ping.body.mode = ApiBodyMode::FormData;
    ping.body.form = vec![ApiFormField {
        key: "file".into(),
        file: true,
        files: vec![mine.clone(), private.clone()],
        ..ApiFormField::default()
    }];
    ping.body.file_path = Some(private.clone());
    ping.grpc.proto_paths = vec![private.clone()];
    ping.grpc.include_paths = vec![private.clone()];
    let ping = d.save(ping).await;
    d.api
        .draft_set(&d.id, &ping.id, Some(ping.clone()))
        .await
        .unwrap();
    let check = |request: &ApiRequest| {
        assert_eq!(request.body.form[0].files, std::slice::from_ref(&mine));
        assert_eq!(request.body.file_path, None);
        assert!(request.grpc.proto_paths.is_empty());
        assert!(request.grpc.include_paths.is_empty());
    };
    let find = |id: String| {
        let api = d.api.clone();
        async move {
            let tree = api.tree(&id).await.unwrap();
            let ping = tree.requests.iter().find(|r| r.name == "Ping").unwrap();
            api.request(&id, &ping.id).await.unwrap()
        }
    };

    let copy = d.api.collection_duplicate(&d.id).await.unwrap();
    assert!(copy.link.is_none());
    check(&find(copy.id).await.request);

    d.api.link_detach(&d.id).await.unwrap();
    let doc = find(d.id.clone()).await;
    check(&doc.request);
    check(&doc.draft.unwrap());
}

/// Only looking at it would already send credentials to the server.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_network_path_is_refused_without_being_looked_at() {
    let (d, _root) = linked("http://x").await;
    let mut ping = d.find("Ping").await.request;
    ping.body.mode = ApiBodyMode::File;
    ping.body.file_path = Some(r"\\192.0.2.1\share\file.txt".into());
    let started = std::time::Instant::now();
    let error = d.send(&ping).await.failure.unwrap().error.unwrap();
    assert_eq!(error.detail.as_deref(), Some("fileNotChosen"));
    // The address does not answer: looking for it takes many seconds.
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}
