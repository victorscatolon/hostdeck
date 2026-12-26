use crate::server::{Answer, Server};
use crate::*;
use serde_json::{Value, json};

fn seen(result: &ApiResult) -> Value {
    serde_json::from_str(&body(result)).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn variables_are_replaced_everywhere_by_precedence() {
    let server = Server::echo().await;
    let d = deck().await;
    d.api
        .environment_save(ApiEnvironment {
            global: true,
            variables: vec![var("who", "global"), var("g", "only-global")],
            ..ApiEnvironment::default()
        })
        .await
        .unwrap();
    let mut collection = d.collection().await;
    collection.variables = vec![
        var("who", "collection"),
        var("base", &server.url),
        var("n", "1"),
        var("name1", "nested"),
    ];
    d.api.collection_save(collection).await.unwrap();
    let outer = d.folder("Outer", None).await;
    let outer = d
        .api
        .folder_save(ApiFolder {
            variables: vec![var("who", "outer"), var("deep", "outer")],
            ..outer
        })
        .await
        .unwrap();
    let inner = d.folder("Inner", Some(&outer.id)).await;
    let mut off = var("who", "disabled");
    off.enabled = false;
    let inner = d
        .api
        .folder_save(ApiFolder {
            variables: vec![var("deep", "inner"), off],
            ..inner
        })
        .await
        .unwrap();
    let env = d
        .environment("Dev", vec![secret_var("pw", "p@ss word")])
        .await;

    let mut request = d.new_request("R", "{{base}}/items/:id/x");
    request.folder_id = Some(inner.id.clone());
    request.method = "POST".into();
    request.path_vars = vec![param("id", "{{g}}")];
    request.query = vec![
        param("q", "a b&{{who}}"),
        param("deep", "{{deep}}"),
        ApiParam {
            enabled: false,
            ..param("no", "1")
        },
    ];
    request.headers = vec![
        param("X-{{who}}", "{{name{{n}}}}"),
        param("X-Id", "{{$guid}}"),
    ];
    request.auth = auth(
        ApiAuthKind::Basic,
        &[("username", "me"), ("password", "{{pw}}")],
    );
    request.body = ApiBody {
        mode: ApiBodyMode::Raw,
        language: ApiLanguage::Json,
        raw: r#"{"a": "{{who}}", "b": "{{missing}}"}"#.into(),
        ..ApiBody::default()
    };
    let result = d.send_in(&request, Some(&env.id)).await;
    let got = seen(&result);
    assert_eq!(got["method"], "POST");
    assert_eq!(
        got["path"],
        "/items/only-global/x?q=a%20b%26outer&deep=inner"
    );
    assert_eq!(got["headers"]["x-outer"], "nested");
    assert_eq!(got["headers"]["x-id"].as_str().unwrap().len(), 36);
    assert_eq!(got["headers"]["content-type"], "application/json");
    // "me:p@ss word"
    assert_eq!(got["headers"]["authorization"], "Basic bWU6cEBzcyB3b3Jk");
    assert_eq!(got["body"], r#"{"a": "outer", "b": "{{missing}}"}"#);
    assert_eq!(result.unresolved, ["missing"]);
    // What is shown of it has no secret.
    let sent = serde_json::to_string(&result.sent).unwrap();
    assert!(
        !sent.contains("bWU6cEBzcyB3b3Jk") && !sent.contains("p@ss"),
        "{sent}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_keys_are_read_by_name() {
    use portopus_core::model::{Credential, CredentialField, CredentialKind};
    let server = Server::echo().await;
    let d = deck().await;
    let main = d
        .store
        .secret_set(None, &Secret::new("main-value"))
        .await
        .unwrap();
    let other = d
        .store
        .secret_set(None, &Secret::new("other-value"))
        .await
        .unwrap();
    d.store
        .save(&Credential {
            id: "c1".into(),
            name: "Stripe".into(),
            kind: CredentialKind::Token,
            secret_id: Some(main),
            fields: vec![CredentialField {
                label: "webhook".into(),
                secret_id: Some(other),
                ..CredentialField::default()
            }],
            ..Credential::default()
        })
        .await
        .unwrap();
    let mut request = d.new_request("R", &server.at("/"));
    request.headers = vec![
        param("A", "{{vault:Stripe}}"),
        param("B", "{{vault:Stripe/webhook}}"),
        param("C", "{{vault:Nope}}"),
    ];
    let result = d.send(&request).await;
    let got = seen(&result);
    assert_eq!(got["headers"]["a"], "main-value");
    assert_eq!(got["headers"]["b"], "other-value");
    assert_eq!(result.unresolved, ["vault:Nope"]);
    let sent = serde_json::to_string(&result.sent).unwrap();
    assert!(!sent.contains("main-value") && !sent.contains("other-value"));
}

#[tokio::test(flavor = "multi_thread")]
async fn authentication_and_settings_are_inherited() {
    let server = Server::start(|got| match got.path.as_str() {
        "/redirect" => Answer::json("{}").status(302).with("Location", "/end"),
        _ => Answer::json(&json!({"auth": got.header("authorization")}).to_string()),
    })
    .await;
    let d = deck().await;
    let mut collection = d.collection().await;
    collection.auth = bearer("from-collection");
    collection.settings.follow_redirects = Some(false);
    d.api.collection_save(collection).await.unwrap();
    let folder = d.folder("F", None).await;
    let mut request = d.new_request("R", &server.at("/x"));
    request.folder_id = Some(folder.id.clone());
    assert_eq!(
        seen(&d.send(&request).await)["auth"],
        "Bearer from-collection"
    );
    let folder = d
        .api
        .folder_save(ApiFolder {
            auth: bearer("from-folder"),
            ..folder
        })
        .await
        .unwrap();
    assert_eq!(seen(&d.send(&request).await)["auth"], "Bearer from-folder");
    request.auth.kind = ApiAuthKind::None;
    assert_eq!(seen(&d.send(&request).await)["auth"], Value::Null);
    request.url = server.at("/redirect");
    assert_eq!(d.send(&request).await.response.unwrap().status, 302);
    d.api
        .folder_save(ApiFolder {
            settings: ApiSettings {
                follow_redirects: Some(true),
                ..ApiSettings::default()
            },
            ..folder
        })
        .await
        .unwrap();
    assert_eq!(d.send(&request).await.response.unwrap().redirects.len(), 1);

    // One that is not supported is not replaced by "none": the request does not go out.
    let before = server.got().len();
    request.auth = ApiAuth {
        kind: ApiAuthKind::Unsupported,
        ..ApiAuth::default()
    };
    let failure = d.send(&request).await.failure.unwrap();
    assert_eq!(failure.error.unwrap().code, ErrorCode::Unsupported);
    assert_eq!(server.got().len(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn bodies_and_files() {
    let server = Server::echo().await;
    let d = deck().await;
    let file = d.dir.path().join("up.txt");
    std::fs::write(&file, "file content").unwrap();
    let path = file.to_string_lossy().into_owned();
    let mut request = d.new_request("R", &server.at("/"));
    request.method = "POST".into();
    request.body.mode = ApiBodyMode::UrlEncoded;
    request.body.url_encoded = vec![param("a", "1 2"), param("b", "x&y=z")];
    assert_eq!(seen(&d.send(&request).await)["body"], "a=1+2&b=x%26y%3Dz");
    request.body.mode = ApiBodyMode::File;
    request.body.file_path = Some(path.clone());
    assert_eq!(seen(&d.send(&request).await)["body"], "file content");
    request.body.mode = ApiBodyMode::FormData;
    request.body.form = vec![
        ApiFormField {
            key: "t".into(),
            value: "text".into(),
            enabled: true,
            ..ApiFormField::default()
        },
        ApiFormField {
            key: "f".into(),
            file: true,
            files: vec![path],
            enabled: true,
            ..ApiFormField::default()
        },
    ];
    let got = seen(&d.send(&request).await);
    let sent = got["body"].as_str().unwrap();
    assert!(
        sent.contains("file content") && sent.contains("up.txt") && sent.contains("name=\"t\""),
        "{sent}"
    );
    request.body.mode = ApiBodyMode::Graphql;
    request.body.graphql_query = "query A { a }".into();
    request.body.graphql_variables = r#"{"n": 1}"#.into();
    let got: Value =
        serde_json::from_str(seen(&d.send(&request).await)["body"].as_str().unwrap()).unwrap();
    assert_eq!(
        got,
        json!({"query": "query A { a }", "variables": {"n": 1}})
    );
    // Without an address there is nothing to send, and that is an error of the command.
    request.url = String::new();
    let nothing = d
        .api
        .send(call(&request, None), &Quiet, &CancellationToken::new())
        .await;
    assert_eq!(nothing.unwrap_err().detail.as_deref(), Some("noAddress"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_response_is_kept_to_be_read() {
    let server = Server::start(|got| match got.path.as_str() {
        "/page" => Answer::of("text/html", "<h1>Hi</h1><script>1</script>"),
        _ => Answer::json(r#"{"items":[{"n":1},{"n":2}]}"#),
    })
    .await;
    let d = deck().await;
    let result = d.send(&d.new_request("R", &server.at("/data"))).await;
    let id = result.response.unwrap().id;
    let text = d.api.response_text(&id, true, "", 1000).await.unwrap();
    assert!(text.text.contains("\n  \"items\""), "{}", text.text);
    let filtered = d
        .api
        .response_text(&id, false, "$.items[*].n", 1000)
        .await
        .unwrap();
    assert!(
        filtered.text.contains('2') && !filtered.text.contains("items"),
        "{}",
        filtered.text
    );
    assert!(
        d.api
            .response_text(&id, false, "", 5)
            .await
            .unwrap()
            .truncated
    );
    let path = d.dir.path().join("out.json");
    d.api.response_save(&id, &path).await.unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        d.api.response_bytes(&id).await.unwrap()
    );
    assert_eq!(
        code(d.api.response_preview(&id).await.map(|_| ())),
        ErrorCode::Unsupported
    );
    d.api.response_close(&id);
    let gone = d.api.response_bytes(&id).await.unwrap_err();
    assert_eq!(gone.detail.as_deref(), Some("responseGone"));

    let page = d
        .send(&d.new_request("R", &server.at("/page")))
        .await
        .response
        .unwrap();
    let preview = d.api.response_preview(&page.id).await.unwrap();
    assert!(!preview.visualizer && preview.html.starts_with(b"<h1>"));
    // Nothing stays in memory after locking.
    d.lock_and_unlock().await;
    until("the response forgotten", || async {
        d.api.response_bytes(&page.id).await.is_err()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancels_and_tells_why_it_failed() {
    let d = deck().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let cancel = CancellationToken::new();
    let request = d.new_request("R", &url);
    let stop = cancel.clone();
    tokio::spawn(async move {
        let _held = listener.accept().await;
        stop.cancel();
        tokio::time::sleep(Duration::from_secs(20)).await;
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

    // Through a host that cannot be opened: the reason is that of the host.
    let through = ApiCall {
        host_id: Some("h1".into()),
        ..call(&request, None)
    };
    let result = d
        .api
        .send(through, &Quiet, &CancellationToken::new())
        .await
        .unwrap();
    let failure = result.failure.unwrap();
    assert_eq!(failure.phase, ApiPhase::Tunnel);
    assert_eq!(failure.error.unwrap().message, "there are no hosts here");
}
