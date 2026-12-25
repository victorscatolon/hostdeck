use crate::server::{Answer, Server};
use crate::*;
use serde_json::json;
use std::path::Path;

fn text(dir: &Path) -> String {
    let mut out = String::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.push_str(&text(&path));
        } else {
            out.push_str(&String::from_utf8_lossy(&std::fs::read(&path).unwrap()));
        }
    }
    out
}

fn collection_file() -> String {
    json!({
        "info": {"name": "Shop", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "imported-token", "type": "string"}]},
        "variable": [{"key": "base", "value": "http://x"}],
        "item": [{"name": "Orders", "item": [{
            "name": "Upload",
            "request": {"method": "POST", "url": {"raw": "{{base}}/up"}, "body": {"mode": "formdata", "formdata": [
                {"key": "f", "type": "file", "src": "/home/other/.ssh/id_rsa"}]}},
            "response": [{"name": "OK", "code": 200, "status": "OK", "header": [], "body": "{}"}]
        }]}]
    })
    .to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn imports_exports_and_leaves_secrets_behind() {
    let d = deck().await;
    let file = d.dir.path().join("shop.json");
    std::fs::write(&file, collection_file()).unwrap();
    let source = ApiImportSource::Paths(vec![file.to_string_lossy().into_owned()]);
    let options = ApiImportOptions::default();
    let preview = d.api.import_preview(&source, &options).await.unwrap();
    let item = &preview.items[0];
    assert_eq!(
        (item.folders, item.requests, item.examples, item.secrets),
        (1, 1, 1, 1)
    );
    assert_eq!(item.sample, ["POST {{base}}/up"]);
    assert!(item.notes.iter().any(|n| n.code == ApiNoteCode::LocalFile));
    // The preview saves nothing.
    assert_eq!(d.api.collections().await.unwrap().len(), 1);
    let summary = d
        .api
        .import(&source, &options, std::slice::from_ref(&item.id))
        .await
        .unwrap();
    let id = summary.collection_ids[0].clone();
    let all = d.api.collections().await.unwrap();
    let imported = all.iter().find(|c| c.id == id).unwrap();
    assert_eq!(imported.name, "Shop 2");
    d.kept(&imported.auth.params["token"]).await;
    let tree = d.api.tree(&id).await.unwrap();
    let request = d
        .api
        .request(&id, &tree.requests[0].id)
        .await
        .unwrap()
        .request;
    // It must not make the app send a file of this computer.
    assert!(request.body.form[0].file && request.body.form[0].files.is_empty());
    assert_eq!(d.api.examples(&id, &request.id).await.unwrap().len(), 1);

    let out = d.dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let mut export = ApiExportOptions {
        format: ApiFormat::Postman21,
        examples: true,
        ..ApiExportOptions::default()
    };
    let written = d
        .api
        .export(&id, &out.join("a.json"), &export)
        .await
        .unwrap();
    assert_eq!(written.files.len(), 1);
    assert!(!text(&out).contains("imported-token") && text(&out).contains("Upload"));
    export.secrets = true;
    d.api
        .export(&id, &out.join("a.json"), &export)
        .await
        .unwrap();
    assert!(text(&out).contains("imported-token"));
    export.format = ApiFormat::Postman3;
    let full = d.api.export(&id, &out, &export).await.unwrap_err();
    assert_eq!(full.detail.as_deref(), Some("folderNotEmpty"));
    d.api.export(&id, &out.join("v3"), &export).await.unwrap();
    assert!(
        text(&out.join("v3")).contains("Upload") || out.join("v3").read_dir().unwrap().count() > 0
    );

    let env = d
        .environment("Dev", vec![secret_var("k", "env-secret"), var("open", "1")])
        .await;
    let to = out.join("env.json");
    d.api.environment_export(&env.id, &to, false).await.unwrap();
    assert!(!std::fs::read_to_string(&to).unwrap().contains("env-secret"));
    d.api.environment_export(&env.id, &to, true).await.unwrap();
    assert!(std::fs::read_to_string(&to).unwrap().contains("env-secret"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_into_a_collection_keeps_its_authentication() {
    let d = deck().await;
    let source = ApiImportSource::Text(collection_file());
    let options = ApiImportOptions {
        collection_id: Some(d.id.clone()),
        ..ApiImportOptions::default()
    };
    let preview = d.api.import_preview(&source, &options).await.unwrap();
    d.api
        .import(&source, &options, &[preview.items[0].id.clone()])
        .await
        .unwrap();
    assert_eq!(d.outline().await, ["Shop/", "  Orders/", "    Upload"]);
    let tree = d.api.tree(&d.id).await.unwrap();
    let wrapper = tree.folders.iter().find(|f| f.name == "Shop").unwrap();
    d.kept(&wrapper.auth.params["token"]).await;
}

fn spec(paths: serde_json::Value) -> String {
    json!({"openapi": "3.1.0", "info": {"title": "Pets", "version": "1"},
        "servers": [{"url": "http://pets.test"}], "paths": paths})
    .to_string()
}
fn operation(name: &str) -> serde_json::Value {
    json!({"operationId": name, "summary": name, "responses": {"200": {"description": "ok", "content": {
        "application/json": {"schema": {"type": "object", "required": ["id"], "properties": {"id": {"type": "integer"}}}}}}}})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_specification_is_compared_applied_and_checked() {
    let current = Arc::new(std::sync::Mutex::new(spec(json!({
        "/pets": {"get": operation("list")}, "/old": {"get": operation("old")}
    }))));
    let served = current.clone();
    let server = Server::start(move |got| match got.path.as_str() {
        "/openapi.json" => Answer::json(&served.lock().unwrap()),
        "/pets" => Answer::json(r#"{"id": "not a number"}"#),
        _ => Answer::json(r#"{"id": 1}"#),
    })
    .await;
    let d = deck().await;
    let source = ApiImportSource::Url(server.at("/openapi.json"));
    let options = ApiImportOptions::default();
    let preview = d.api.import_preview(&source, &options).await.unwrap();
    assert_eq!(preview.items[0].requests, 2, "{:?}", preview.items);
    let id = d
        .api
        .import(&source, &options, &[preview.items[0].id.clone()])
        .await
        .unwrap()
        .collection_ids[0]
        .clone();
    let find = |name: &str| {
        let (api, id, name) = (d.api.clone(), id.clone(), name.to_owned());
        async move {
            let tree = api.tree(&id).await.unwrap();
            let found = tree.requests.iter().find(|r| r.name == name)?.id.clone();
            Some(api.request(&id, &found).await.unwrap().request)
        }
    };
    let mut list = find("list").await.unwrap();
    list.url = server.at("/pets");
    let result = d.send(&list).await;
    let test = result
        .tests
        .iter()
        .find(|t| t.name.contains("specification"))
        .unwrap();
    assert_eq!(test.status, ApiTestStatus::Failed);
    assert!(test.message.as_ref().unwrap().contains("/id"), "{test:?}");
    list.url = server.at("/fine");
    assert_eq!(d.send(&list).await.tests[0].status, ApiTestStatus::Passed);

    assert!(d.api.spec_compare(&id, None).await.unwrap().is_empty());
    *current.lock().unwrap() =
        spec(json!({"/pets": {"get": operation("list")}, "/new": {"post": operation("create")}}));
    let changes = d.api.spec_compare(&id, None).await.unwrap();
    let mut kinds: Vec<_> = changes
        .iter()
        .map(|c| (c.operation.as_str(), c.kind))
        .collect();
    kinds.sort();
    assert_eq!(
        kinds,
        [
            ("GET /old", ApiSpecChangeKind::Removed),
            ("POST /new", ApiSpecChangeKind::Added)
        ]
    );
    let choices = changes
        .iter()
        .map(|c| ApiSpecChoice {
            operation: c.operation.clone(),
            force: false,
        })
        .collect();
    d.api.spec_apply(&id, None, choices).await.unwrap();
    assert!(find("create").await.is_some() && find("old").await.is_none());
    assert!(d.api.spec_compare(&id, None).await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_of_a_specification_left_out_are_offered_again() {
    let d = deck().await;
    let text = |value| ApiImportSource::Text(spec(value));
    let first = text(json!({
        "/pets": {"get": operation("list")}, "/old": {"get": operation("old")},
        "/moved": {"get": operation("moved")}
    }));
    let options = ApiImportOptions::default();
    let preview = d.api.import_preview(&first, &options).await.unwrap();
    let ids = [preview.items[0].id.clone()];
    let id = d
        .api
        .import(&first, &options, &ids)
        .await
        .unwrap()
        .collection_ids[0]
        .clone();
    let mut changed = operation("list");
    changed["summary"] = json!("another name");
    let next = text(json!({
        "/pets": {"get": changed}, "/new": {"post": operation("create")},
        "/newer": {"post": operation("newer")}, "/renamed": {"get": operation("moved")}
    }));
    let compare = || async {
        let changes = d.api.spec_compare(&id, Some(&next)).await.unwrap();
        let mut out: Vec<_> = changes.into_iter().map(|c| (c.operation, c.kind)).collect();
        out.sort();
        out
    };
    let all = compare().await;
    assert_eq!(all.len(), 5, "{all:?}");
    for (done, (operation, _)) in all.iter().enumerate() {
        assert_eq!(compare().await, all[done..], "after {done}");
        let choice = ApiSpecChoice {
            operation: operation.clone(),
            force: false,
        };
        d.api
            .spec_apply(&id, Some(&next), vec![choice])
            .await
            .unwrap();
    }
    assert!(compare().await.is_empty());
    let tree = d.api.tree(&id).await.unwrap();
    assert_eq!(tree.requests.len(), 4);
    assert!(tree.requests.iter().all(|r| r.name != "old"));
}
