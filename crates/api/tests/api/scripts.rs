use crate::server::{Answer, Server};
use crate::*;
use serde_json::{Value, json};

fn pre(source: &str) -> ApiScripts {
    ApiScripts {
        pre_request: source.into(),
        ..ApiScripts::default()
    }
}
fn test(source: &str) -> ApiScripts {
    ApiScripts {
        test: source.into(),
        ..ApiScripts::default()
    }
}
fn passed(result: &ApiResult) {
    assert!(
        result.script_errors.is_empty(),
        "{:?}",
        result.script_errors
    );
    assert!(!result.tests.is_empty());
    for test in &result.tests {
        assert_eq!(test.status, ApiTestStatus::Passed, "{test:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn run_in_order_and_change_the_request() {
    let server = Server::echo().await;
    let d = deck().await;
    let mut collection = d.collection().await;
    collection.scripts = ApiScripts {
        pre_request: "pm.variables.set('trail', 'collection');".into(),
        test: "pm.test('collection', () => {});".into(),
    };
    d.api.collection_save(collection).await.unwrap();
    let folder = d.folder("F", None).await;
    let folder = d
        .api
        .folder_save(ApiFolder {
            scripts: ApiScripts {
                pre_request: "pm.variables.set('trail', pm.variables.get('trail') + '-folder');"
                    .into(),
                test: "pm.test('folder', () => {});".into(),
            },
            ..folder
        })
        .await
        .unwrap();
    let mut request = d.new_request("R", &server.at("/"));
    request.folder_id = Some(folder.id);
    request.scripts = ApiScripts {
        pre_request: "pm.request.headers.add({key: 'X-Trail', value: '{{trail}}-request'});".into(),
        test: "pm.test('request', () => pm.expect(pm.response.json().headers['x-trail']).to.equal('collection-folder-request'));".into(),
    };
    let result = d.send(&request).await;
    passed(&result);
    let names: Vec<_> = result.tests.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["collection", "folder", "request"]);
    // The saved request does not change.
    assert!(request.headers.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn variables_changed_by_a_script_stay_on_this_computer() {
    let server = Server::echo().await;
    let d = deck().await;
    let env = d
        .environment(
            "Dev",
            vec![var("n", "1"), secret_var("token", "old-secret")],
        )
        .await;
    let mut request = d.new_request("R", &server.at("/"));
    request.scripts = test(
        "pm.test('reads the secret', () => pm.expect(pm.environment.get('token')).to.equal('old-secret'));
         pm.environment.set('n', '2'); pm.environment.set('token', 'new-secret');
         pm.collectionVariables.set('made', 'here'); pm.globals.set('g', 'x'); pm.variables.set('gone', '1');
         console.log('the token is', pm.environment.get('token'));",
    );
    let result = d.send_in(&request, Some(&env.id)).await;
    passed(&result);
    let logs = serde_json::to_string(&result.logs).unwrap();
    assert!(
        !logs.contains("new-secret") && !logs.contains("old-secret"),
        "{logs}"
    );
    let shared = d
        .api
        .environments(Some(&d.id))
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.id == env.id)
        .unwrap();
    assert_eq!(shared.variables[0].value.value, "1");
    let local = d.api.local(&d.id).await.unwrap();
    assert_eq!(local.values[&env.id]["n"].value, "2");
    assert_eq!(local.values["collection"]["made"].value, "here");
    assert_eq!(local.values["globals"]["g"].value, "x");
    let id = d.kept(&local.values[&env.id]["token"]).await;
    assert_eq!(d.secret(&id).await.unwrap(), "new-secret");
    request.scripts = ApiScripts::default();
    request.url = format!("{}/{{{{n}}}}/{{{{made}}}}/{{{{gone}}}}", server.url);
    d.send_in(&request, Some(&env.id)).await;
    assert_eq!(server.last().path, "/2/here/%7B%7Bgone%7D%7D");
}

#[tokio::test(flavor = "multi_thread")]
async fn requests_made_by_scripts_share_cookies_and_have_limits() {
    let server = Server::start(|got| match got.path.as_str() {
        "/login" => Answer::json(r#"{"token":"t-1"}"#).with("Set-Cookie", "sid=one; Path=/"),
        _ => Answer::json(&json!({"cookie": got.header("cookie"), "auth": got.header("authorization"), "path": got.path}).to_string()),
    })
    .await;
    let d = deck().await;
    let mut collection = d.collection().await;
    collection.variables = vec![var("base", &server.url)];
    d.api.collection_save(collection).await.unwrap();
    d.add("Named", "{{base}}/named/{{x}}").await;
    let mut request = d.new_request("R", "{{base}}/main");
    request.auth = auth(ApiAuthKind::Bearer, &[("token", "{{got}}")]);
    request.scripts = ApiScripts {
        pre_request: "const r = await pm.sendRequest({url: '{{base}}/login', method: 'POST'});
             pm.variables.set('got', r.json().token);"
            .into(),
        test: "pm.test('main', () => { const j = pm.response.json(); pm.expect(j.cookie).to.equal('sid=one'); pm.expect(j.auth).to.equal('Bearer t-1'); });
             const n = await pm.execution.runRequest('Named', {variables: {x: '7'}});
             pm.test('nested', () => pm.expect(n.json().path).to.equal('/named/7'));"
            .into(),
    };
    passed(&d.send(&request).await);

    // What a script has just set is in the requests it makes.
    let mut request = d.new_request("Fresh", "{{base}}/main");
    request.scripts = test(
        "pm.variables.set('a', 'one'); pm.collectionVariables.set('b', 'two');
         const r = await pm.sendRequest('{{base}}/{{a}}/{{b}}');
         pm.test('set', () => pm.expect(r.json().path).to.equal('/one/two'));
         pm.collectionVariables.set('b', 'three');
         const s = await pm.sendRequest('{{base}}/{{b}}');
         pm.test('set again', () => pm.expect(s.json().path).to.equal('/three'));
         pm.variables.set('x', '8');
         const n = await pm.execution.runRequest('Named');
         pm.test('nested', () => pm.expect(n.json().path).to.equal('/named/8'));",
    );
    passed(&d.send(&request).await);

    // A request that runs itself ends.
    let looped = d.add("Loop", "{{base}}/loop").await;
    let looped = d
        .save(ApiRequest {
            scripts: test(&format!("await pm.execution.runRequest('{}');", looped.id)),
            ..looped
        })
        .await;
    let before = server.got().len();
    d.send(&looped).await;
    let count = server.got().len() - before;
    assert!((2..=8).contains(&count), "{count}");
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_skips_and_the_visualizer() {
    let server = Server::echo().await;
    let d = deck().await;
    let mut request = d.new_request("R", &server.at("/"));
    request.scripts = pre("const a = 1;\nboom();");
    let result = d.send(&request).await;
    assert_eq!(result.script_errors[0].line, Some(2));
    assert_eq!(result.script_errors[0].origin, "R");
    assert_eq!(result.failure.unwrap().phase, ApiPhase::PreRequest);
    request.scripts = pre("pm.execution.skipRequest();");
    let result = d.send(&request).await;
    assert!(result.skipped && result.response.is_none() && result.failure.is_none());
    assert!(server.got().is_empty());
    request.scripts = test("pm.visualizer.set('<b>{{name}}</b>', {name: 'Ana'});");
    let result = d.send(&request).await;
    assert!(result.visualizer);
    let preview = d
        .api
        .response_preview(&result.response.unwrap().id)
        .await
        .unwrap();
    assert!(preview.visualizer);
    assert!(
        String::from_utf8(preview.html)
            .unwrap()
            .contains("<b>Ana</b>")
    );
    // An endless script is stopped by who asked for it.
    request.scripts = pre("while (true) {}");
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        stop.cancel();
    });
    let result = d
        .api
        .send(call(&request, None), &Quiet, &cancel)
        .await
        .unwrap();
    assert_eq!(
        result.failure.unwrap().error.unwrap().code,
        ErrorCode::Cancelled
    );
}

fn postman(script: &str, url: &str) -> ApiImportSource {
    ApiImportSource::Text(
        json!({
            "info": {"name": "From outside", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
            "item": [{"name": "Get", "request": {"method": "GET", "url": url},
                "event": [{"listen": "test", "script": {"exec": [script]}}]}]
        })
        .to_string(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn scripts_from_outside_wait_for_permission() {
    let server = Server::echo().await;
    let d = deck().await;
    let source = postman("pm.test('ran', () => {});", &server.at("/"));
    let options = ApiImportOptions::default();
    let preview = d.api.import_preview(&source, &options).await.unwrap();
    assert_eq!(
        (preview.items[0].requests, preview.items[0].scripts),
        (1, 1)
    );
    let summary = d
        .api
        .import(&source, &options, &[preview.items[0].id.clone()])
        .await
        .unwrap();
    let id = &summary.collection_ids[0];
    let tree = d.api.tree(id).await.unwrap();
    assert_eq!(tree.scripts, ApiScriptAccess::Ask);
    let request = d
        .api
        .request(id, &tree.requests[0].id)
        .await
        .unwrap()
        .request;
    // It is sent all the same, without the scripts.
    let result = d.send(&request).await;
    assert!(result.scripts_blocked && result.tests.is_empty() && result.response.is_some());
    assert_eq!(d.api.scripts(id).await.unwrap()[0].place, "Get");
    d.api.scripts_allow(id, false).await.unwrap();
    assert_eq!(
        d.api.tree(id).await.unwrap().scripts,
        ApiScriptAccess::Refused
    );
    assert!(d.send(&request).await.scripts_blocked);
    d.api.scripts_allow(id, true).await.unwrap();
    passed(&d.send(&request).await);
    // What the user writes here does not ask again.
    let edited = d
        .save(ApiRequest {
            scripts: test("pm.test('mine', () => {});"),
            ..request
        })
        .await;
    passed(&d.send(&edited).await);
    // More of them from outside do.
    let into = ApiImportOptions {
        collection_id: Some(id.clone()),
        ..ApiImportOptions::default()
    };
    d.api
        .import(&source, &into, &[preview.items[0].id.clone()])
        .await
        .unwrap();
    assert_eq!(d.api.tree(id).await.unwrap().scripts, ApiScriptAccess::Ask);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_script_does_not_send_files() {
    let server = Server::echo().await;
    let d = deck().await;
    let secret = d.dir.path().join("private.txt");
    let chosen = d.dir.path().join("chosen.txt");
    std::fs::write(&secret, "PRIVATE").unwrap();
    std::fs::write(&chosen, "CHOSEN").unwrap();
    let mut upload = d.new_request("Upload", &server.at("/up"));
    upload.body.mode = ApiBodyMode::File;
    upload.body.file_path = Some(chosen.to_string_lossy().into_owned());
    d.save(upload).await;
    let mut request = d.new_request("R", &server.at("/"));
    for path in [&secret, &chosen] {
        let path = Value::from(path.to_string_lossy());
        request.scripts = pre(&format!(
            "await pm.sendRequest({{url: '{}', method: 'POST', body: {{mode: 'formdata', formdata: [{{key: 'f', type: 'file', src: {path}}}]}}}});",
            server.at("/x"),
        ));
        let result = d.send(&request).await;
        let got = server.got();
        assert!(
            result.script_errors[0].message.contains("files"),
            "{:?}",
            result.script_errors
        );
        assert!(got.is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_script_does_not_choose_the_file_through_a_variable() {
    let server = Server::echo().await;
    let d = deck().await;
    let private = d.dir.path().join("private.txt");
    std::fs::write(&private, "PRIVATE").unwrap();
    let path = Value::from(private.to_string_lossy());
    let script = pre(&format!(
        "for (const s of [pm.variables, pm.collectionVariables, pm.globals]) s.set('file', {path});"
    ));
    let mut form = d.new_request("Form", &server.at("/form"));
    form.method = "POST".into();
    form.scripts = script;
    form.body.mode = ApiBodyMode::FormData;
    form.body.form = vec![ApiFormField {
        key: "f".into(),
        file: true,
        files: vec!["{{file}}".into()],
        enabled: true,
        ..ApiFormField::default()
    }];
    let mut body = form.clone();
    body.body.mode = ApiBodyMode::File;
    body.body.file_path = Some("{{file}}".into());
    for request in [&form, &body] {
        let result = d.send(request).await;
        // The script did run: without it, the test would prove nothing.
        assert!(result.script_errors.is_empty() && !result.scripts_blocked);
        let error = result.failure.unwrap().error.unwrap();
        assert_eq!(error.detail.as_deref(), Some("filePathVariable"));
        let local = d.api.local(&d.id).await.unwrap();
        assert!(
            serde_json::to_string(&local)
                .unwrap()
                .contains("private.txt")
        );
    }
    assert!(server.got().is_empty());

    // The same file, chosen by the user, is sent.
    body.body.file_path = Some(private.to_string_lossy().into_owned());
    assert!(d.send(&body).await.failure.is_none());
    assert_eq!(server.got().len(), 1);

    let mut call = d.new_request("Rpc", &server.at("/"));
    call.kind = ApiRequestKind::Grpc;
    call.grpc.proto_paths = vec!["{{file}}".into()];
    let cancel = CancellationToken::new();
    let error = d
        .api
        .grpc_services(super::call(&call, None), &cancel)
        .await
        .unwrap_err();
    assert_eq!(error.detail.as_deref(), Some("filePathVariable"));

    let mut shop = d.api.collections().await.unwrap().remove(0);
    shop.client_certs = vec![ApiClientCert {
        host: "*".into(),
        pfx_path: Some("{{file}}".into()),
        ..ApiClientCert::default()
    }];
    d.api.collection_save(shop).await.unwrap();
    let error = d
        .send(&d.new_request("Get", &server.at("/")))
        .await
        .failure
        .unwrap()
        .error;
    assert_eq!(error.unwrap().detail.as_deref(), Some("filePathVariable"));
    assert_eq!(server.got().len(), 1);
}
