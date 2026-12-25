use crate::*;
use hostdeck_core::model::*;

#[tokio::test(flavor = "multi_thread")]
async fn secrets_go_to_the_vault_and_orphans_go_away() {
    let d = deck().await;
    let mut collection = d.collection().await;
    collection.auth = bearer("collection-token");
    collection.variables = vec![
        secret_var("key", "s3cret"),
        var("open", "1"),
        secret_var("ref", "{{key}}"),
    ];
    collection.client_certs = vec![ApiClientCert {
        host: "a.test".into(),
        passphrase: ApiValue::plain("phrase"),
        ..ApiClientCert::default()
    }];
    let saved = d.api.collection_save(collection).await.unwrap();
    let token = d.kept(&saved.auth.params["token"]).await;
    let key = d.kept(&saved.variables[0].value).await;
    let phrase = d.kept(&saved.client_certs[0].passphrase).await;
    assert_eq!(saved.variables[1].value.value, "1");
    assert_eq!(saved.variables[2].value.value, "{{key}}");
    assert_eq!(d.secret(&token).await.unwrap(), "collection-token");
    assert_eq!(d.secret(&phrase).await.unwrap(), "phrase");

    // Another value for the same field keeps the id; what is taken away is deleted.
    let mut next = saved.clone();
    next.auth
        .params
        .insert("token".into(), ApiValue::plain("new-token"));
    next.variables.remove(0);
    next.client_certs.clear();
    let next = d.api.collection_save(next).await.unwrap();
    assert_eq!(d.kept(&next.auth.params["token"]).await, token);
    assert_eq!(d.secret(&token).await.unwrap(), "new-token");
    assert_eq!(d.secret(&key).await, None);
    assert_eq!(d.secret(&phrase).await, None);

    let folder = ApiFolder {
        collection_id: d.id.clone(),
        name: "F".into(),
        variables: vec![secret_var("f", "folder-value")],
        ..ApiFolder::default()
    };
    let folder = d.api.folder_save(folder).await.unwrap();
    let in_folder = d.kept(&folder.variables[0].value).await;
    let mut request = d.new_request("R", "http://x");
    request.folder_id = Some(folder.id.clone());
    request.auth = auth(
        ApiAuthKind::Basic,
        &[("username", "u"), ("password", "p4ssword")],
    );
    let request = d.save(request).await;
    assert_eq!(request.auth.params["username"].value, "u");
    let password = d.kept(&request.auth.params["password"]).await;
    // A copy has a secret of its own.
    let ApiItemRef::Request(copy) = d
        .api
        .item_duplicate(&d.id, &ApiItemRef::Request(request.id.clone()))
        .await
        .unwrap()
    else {
        panic!();
    };
    let copy = d.api.request(&d.id, &copy).await.unwrap().request;
    let copied = d.kept(&copy.auth.params["password"]).await;
    assert_ne!(copied, password);
    d.api
        .items_delete(&d.id, &[ApiItemRef::Folder(folder.id)])
        .await
        .unwrap();
    for id in [in_folder, password, copied] {
        assert_eq!(d.secret(&id).await, None);
    }
    d.api.collection_delete(&d.id).await.unwrap();
    assert_eq!(d.secret(&token).await, None);
    assert!(d.api.collections().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn drafts_survive_and_never_show_a_secret() {
    let d = deck().await;
    let mut request = d.new_request("R", "http://x/1");
    request.auth = bearer("saved-token");
    let saved = d.save(request).await;
    let mut draft = saved.clone();
    draft.url = "http://x/2".into();
    draft
        .auth
        .params
        .insert("token".into(), ApiValue::plain("draft-token"));
    d.api
        .draft_set(&d.id, &saved.id, Some(draft))
        .await
        .unwrap();
    let doc = d.api.request(&d.id, &saved.id).await.unwrap();
    assert_eq!(doc.request.url, "http://x/1");
    let draft = doc.draft.unwrap();
    assert_eq!(draft.url, "http://x/2");
    let draft_secret = d.kept(&draft.auth.params["token"]).await;
    assert!(d.api.tree(&d.id).await.unwrap().requests[0].draft);
    // The saved one still has its own.
    let id = d.kept(&doc.request.auth.params["token"]).await;
    assert_eq!(d.secret(&id).await.unwrap(), "saved-token");

    // It is there after closing and opening the vault.
    d.store.lock();
    assert_eq!(code(d.api.tree(&d.id).await), ErrorCode::VaultLocked);
    d.unlock().await;
    let doc = d.api.request(&d.id, &saved.id).await.unwrap();
    assert_eq!(doc.draft.as_ref().unwrap(), &draft);

    // Saving the draft moves its value to the record and leaves nothing behind.
    let done = d
        .api
        .request_save(draft, Some(&doc.revision))
        .await
        .unwrap();
    assert!(done.draft.is_none());
    let id = d.kept(&done.request.auth.params["token"]).await;
    assert_eq!(d.secret(&id).await.unwrap(), "draft-token");
    assert_ne!(id, draft_secret);
    assert_eq!(d.secret(&draft_secret).await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_over_a_change_not_seen_is_refused() {
    let d = deck().await;
    let saved = d.add("R", "http://x").await;
    let doc = d.api.request(&d.id, &saved.id).await.unwrap();
    let mut mine = doc.request.clone();
    mine.name = "Mine".into();
    let mut other = doc.request.clone();
    other.name = "Other".into();
    d.save(other).await;
    let refused = d.api.request_save(mine.clone(), Some(&doc.revision)).await;
    assert_eq!(code(refused), ErrorCode::Conflict);
    assert_eq!(d.outline().await, ["Other"]);
    d.api.request_save(mine, None).await.unwrap();
    assert_eq!(d.outline().await, ["Mine"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn moves_order_and_duplicates() {
    let d = deck().await;
    let a = d.folder("A", None).await;
    let b = d.folder("B", Some(&a.id)).await;
    let mut ids = Vec::new();
    for name in ["one", "two", "three"] {
        ids.push(ApiItemRef::Request(d.add(name, "http://x").await.id));
    }
    assert_eq!(d.outline().await, ["A/", "  B/", "one", "two", "three"]);
    d.api
        .items_move(&d.id, &ids[2..], None, Some(&ids[0]))
        .await
        .unwrap();
    d.api
        .items_move(&d.id, &ids[..1], Some(&b.id), None)
        .await
        .unwrap();
    assert_eq!(d.outline().await, ["A/", "  B/", "    one", "three", "two"]);
    // Many moves to the same place still leave the order right.
    for _ in 0..60 {
        d.api
            .items_move(&d.id, &ids[2..], None, Some(&ids[1]))
            .await
            .unwrap();
        d.api
            .items_move(&d.id, &ids[1..2], None, Some(&ids[2]))
            .await
            .unwrap();
    }
    assert_eq!(d.outline().await, ["A/", "  B/", "    one", "two", "three"]);
    let outer = [ApiItemRef::Folder(a.id.clone())];
    let into_itself = d.api.items_move(&d.id, &outer, Some(&b.id), None);
    assert_eq!(code(into_itself.await), ErrorCode::InvalidInput);

    let example = ApiExample {
        collection_id: d.id.clone(),
        request_id: match &ids[0] {
            ApiItemRef::Request(id) => id.clone(),
            _ => panic!(),
        },
        name: "OK".into(),
        status: 200,
        headers: vec![param("Set-Cookie", "session=1"), param("X", "y")],
        ..ApiExample::default()
    };
    let example = d.api.example_save(example).await.unwrap();
    assert_eq!(example.headers[0].value, "***");
    d.api
        .item_duplicate(&d.id, &ApiItemRef::Folder(a.id.clone()))
        .await
        .unwrap();
    assert_eq!(
        d.outline().await,
        [
            "A/", "  B/", "    one", "A 2/", "  B/", "    one", "two", "three"
        ]
    );
    let tree = d.api.tree(&d.id).await.unwrap();
    assert_eq!(
        tree.requests
            .iter()
            .filter(|r| r.name == "one" && r.examples == 1)
            .count(),
        2
    );

    let copy = d.api.collection_duplicate(&d.id).await.unwrap();
    assert_eq!(copy.name, "Shop 2");
    assert_eq!(d.api.tree(&copy.id).await.unwrap().requests.len(), 4);
    // Deleting the original does not touch the copy.
    d.api.collection_delete(&d.id).await.unwrap();
    let tree = d.api.tree(&copy.id).await.unwrap();
    assert_eq!(tree.folders.len(), 4);
    let one = tree.requests.iter().find(|r| r.name == "one").unwrap();
    assert_eq!(
        d.api.examples(&copy.id, &one.id).await.unwrap()[0].name,
        "OK"
    );
    let hits = d.api.search("get ONE", 10).await.unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].folder, "A / B");
}

#[tokio::test(flavor = "multi_thread")]
async fn values_of_this_computer_hide_the_shared_ones() {
    let d = deck().await;
    let env = d
        .environment(
            "Dev",
            vec![var("host", "shared"), secret_var("pass", "shared-pass")],
        )
        .await;
    let visible =
        |vars: Vec<ApiVisibleVariable>, key: &str| vars.into_iter().find(|v| v.key == key).unwrap();
    let all = || async { d.api.variables(&d.id, None, Some(&env.id)).await.unwrap() };
    let pass = visible(all().await, "pass");
    assert!(pass.secret && pass.value.is_empty());
    d.api
        .local_value_set(&d.id, &env.id, "host", Some(ApiValue::plain("mine")), false)
        .await
        .unwrap();
    d.api
        .local_value_set(
            &d.id,
            &env.id,
            "pass",
            Some(ApiValue::plain("my-pass")),
            true,
        )
        .await
        .unwrap();
    let host = visible(all().await, "host");
    assert_eq!((host.value.as_str(), host.local), ("mine", true));
    let local = d.api.local(&d.id).await.unwrap();
    let id = d.kept(&local.values[&env.id]["pass"]).await;
    assert!(id.starts_with("local-"), "it must not sync");
    d.api
        .local_value_set(&d.id, &env.id, "host", None, false)
        .await
        .unwrap();
    assert_eq!(visible(all().await, "host").value, "shared");
    // The value goes with its variable.
    let mut changed = env.clone();
    changed.variables.pop();
    d.api.environment_save(changed).await.unwrap();
    assert_eq!(d.secret(&id).await, None);
    d.api
        .environment_select(&d.id, Some(&env.id))
        .await
        .unwrap();
    d.api.environment_delete(&env.id).await.unwrap();
    assert_eq!(d.api.local(&d.id).await.unwrap().environment_id, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_are_told_and_the_index_follows_the_store() {
    let d = deck().await;
    d.api.tree(&d.id).await.unwrap();
    let mut events = d.api.subscribe();
    let request = d.add("R", "http://x").await;
    // The notice of the index being built may still be on its way. It names no collection.
    let event = loop {
        let event = events.recv().await.unwrap();
        if !event.collections.is_empty() {
            break event;
        }
    };
    assert_eq!(event.collections, std::slice::from_ref(&d.id));
    assert!(!event.environments);
    // As when it arrives through the sync.
    let other = ApiRequest {
        id: "from-sync".into(),
        name: "Synced".into(),
        ..request
    };
    let write = hostdeck_store::ApiWrite {
        save: vec![hostdeck_store::ApiRecord::Request(other)],
        ..Default::default()
    };
    d.store.api_write(&write).await.unwrap();
    until("the new request in the tree", || async {
        d.outline().await.len() == 2
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cookies_and_history_stay_in_the_vault() {
    let server = server::Server::start(|got| {
        let cookie = got.header("cookie").unwrap_or("none").to_owned();
        server::Answer::of("text/plain", &cookie).with("Set-Cookie", "session=abc123xyz; Path=/")
    })
    .await;
    let d = deck().await;
    let mut request = d.new_request("Login", &server.at("/login"));
    request.auth = bearer("very-secret-token");
    let request = d.save(request).await;
    assert_eq!(body(&d.send(&request).await), "none");
    assert_eq!(body(&d.send(&request).await), "session=abc123xyz");
    let cookies = d.api.cookies(&d.id).await.unwrap();
    assert_eq!(
        (cookies[0].name.as_str(), cookies[0].value.as_str()),
        ("session", "abc123xyz")
    );
    d.lock_and_unlock().await;
    assert_eq!(d.api.cookies(&d.id).await.unwrap().len(), 1);
    d.api.cookie_delete(&d.id, None).await.unwrap();
    assert_eq!(body(&d.send(&request).await), "none");

    let history = d.api.history(Some(&d.id), "login", 10).await.unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history[0].status, Some(200));
    assert!(
        d.api
            .history(None, "nothing like it", 10)
            .await
            .unwrap()
            .is_empty()
    );
    let entry = d.api.history_get(&history[1].id).await.unwrap();
    let text = serde_json::to_string(&entry).unwrap();
    assert!(
        !text.contains("very-secret-token") && text.contains("***"),
        "{text}"
    );
    assert!(!text.contains("session=abc123xyz; Path"), "{text}");
    let request_auth = &entry.request.auth.params["token"];
    assert_eq!(request_auth.value, "");

    d.api.history_clear(Some(&d.id)).await.unwrap();
    let preferences = Preferences {
        api_history: false,
        ..d.store.preferences().await.unwrap()
    };
    d.store.set_preferences(&preferences).await.unwrap();
    d.send(&request).await;
    assert!(d.api.history(None, "", 10).await.unwrap().is_empty());
}
