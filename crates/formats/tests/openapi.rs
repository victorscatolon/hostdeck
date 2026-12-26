#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::api::*;
use portopus_formats::{Document, Input, ReadOptions, read};
use serde_json::{Value, json};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/openapi")
        .join(name)
}
fn open_with(name: &str, options: &ReadOptions) -> Document {
    let mut all = read(&Input::Path(fixture(name)), options).unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}
fn open(name: &str) -> Document {
    open_with(name, &ReadOptions::default())
}
fn from_text(text: &str) -> Document {
    let input = Input::Text {
        name: String::new(),
        text: text.into(),
    };
    read(&input, &ReadOptions::default()).unwrap().remove(0)
}
fn request<'a>(doc: &'a Document, key: &str) -> &'a ApiRequest {
    let id = &doc.spec.as_ref().unwrap().operations[key];
    doc.requests.iter().find(|r| r.id == *id).unwrap()
}
fn folder(doc: &Document, r: &ApiRequest) -> String {
    let mut names = Vec::new();
    let mut at = r.folder_id.clone();
    while let Some(id) = at {
        let f = doc.folders.iter().find(|f| f.id == id).unwrap();
        names.insert(0, f.name.clone());
        at = f.parent_id.clone();
    }
    names.join("/")
}
/// "name=value", with "~" before the disabled ones.
fn rows(rows: &[ApiParam]) -> Vec<String> {
    rows.iter()
        .map(|p| format!("{}{}={}", if p.enabled { "" } else { "~" }, p.key, p.value))
        .collect()
}
fn variables(vars: &[ApiVariable]) -> Vec<String> {
    vars.iter()
        .map(|v| {
            format!(
                "{}{}={}",
                if v.secret { "*" } else { "" },
                v.key,
                v.value.value
            )
        })
        .collect()
}
fn params(a: &ApiAuth) -> Vec<String> {
    a.params
        .iter()
        .map(|(k, v)| format!("{k}={}", v.value))
        .collect()
}
fn raw(r: &ApiRequest) -> Value {
    serde_json::from_str(&r.body.raw).unwrap()
}
fn examples<'a>(doc: &'a Document, r: &ApiRequest) -> Vec<&'a ApiExample> {
    doc.examples
        .iter()
        .filter(|e| e.request_id == r.id)
        .collect()
}
fn has_note(doc: &Document, code: ApiNoteCode, detail: &str) -> bool {
    doc.notes
        .iter()
        .any(|n| n.code == code && n.detail.contains(detail))
}

#[test]
fn collection_servers_and_folders() {
    let d = open("shop.yaml");
    let c = d.collection.as_ref().unwrap();
    assert_eq!(d.format, ApiFormat::Openapi30);
    assert_eq!(c.name, "Shop API");
    assert_eq!(c.description, "Orders and customers of a shop.");
    assert_eq!(
        variables(&c.variables),
        [
            "baseUrl=https://{{region}}.shop.example/v2",
            "region=eu",
            "*bearerAuth=",
            "*apiKey=",
            "*tenantCookie=",
            "line=7",
            "basicUsername=",
            "*basicPassword=",
            "oauthClientId=",
            "*oauthClientSecret=",
        ]
    );
    assert_eq!(c.variables[1].description, "Data centre (eu, us)");
    let envs: Vec<_> = d
        .environments
        .iter()
        .map(|e| (e.name.as_str(), variables(&e.variables)))
        .collect();
    assert_eq!(
        envs,
        [
            (
                "Production",
                vec![
                    "baseUrl=https://{{region}}.shop.example/v2".to_owned(),
                    "region=eu".into()
                ]
            ),
            ("Local", vec!["baseUrl=http://localhost:8080/v2".to_owned()]),
        ]
    );
    assert_eq!(c.auth.kind, ApiAuthKind::Bearer);
    assert_eq!(params(&c.auth), ["token={{bearerAuth}}"]);
    let names: Vec<_> = d.folders.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["orders", "files"]);
    assert_eq!(d.folders[0].description, "Everything about orders");
    assert!(request(&d, "POST /tokens").folder_id.is_none());
    let spec = d.spec.as_ref().unwrap();
    assert_eq!(spec.operations.len(), 6);
    assert_eq!(
        spec.text,
        std::fs::read_to_string(fixture("shop.yaml")).unwrap()
    );
    assert_eq!(spec.id, c.id);
    // Order of the file.
    let sorts: Vec<_> = d.requests.iter().map(|r| r.sort).collect();
    assert!(sorts.is_sorted());
}

#[test]
fn parameters_and_examples() {
    let d = open("shop.yaml");
    let r = request(&d, "GET /orders");
    assert_eq!(r.name, "List orders");
    assert_eq!(r.url, "{{baseUrl}}/orders");
    assert_eq!(
        rows(&r.query),
        [
            "~status=paid",
            "limit=20",
            "~ids=3",
            "~ids=4",
            "~ids=5",
            "~tags=a,b",
            "~sort=name|age",
            "~filter[from]=2026-01-15",
            "~filter[max]=5"
        ]
    );
    assert_eq!(r.query[0].description, "State of the order (paid, open)");
    assert_eq!(
        rows(&r.headers),
        [
            "X-Tenant=acme",
            "Cookie=session=s1",
            "Accept=application/json"
        ]
    );
    assert_eq!(r.auth.kind, ApiAuthKind::Inherit);
    assert_eq!(folder(&d, r), "orders");

    let e = examples(&d, r);
    let seen: Vec<_> = e.iter().map(|e| (e.name.as_str(), e.status)).collect();
    assert_eq!(
        seen,
        [
            ("The orders", 200),
            ("What went wrong", 400),
            ("What went wrong", 500)
        ]
    );
    assert_eq!(e[0].status_text, "OK");
    assert_eq!(
        rows(&e[0].headers),
        ["Content-Type=application/json", "X-Total=2"]
    );
    let body: Value = serde_json::from_str(&e[0].body).unwrap();
    assert_eq!(
        body,
        json!([{
            "id": 1, "total": 0.1, "note": "string", "created": "2026-01-15T09:30:00Z",
            "customer": {"id": 0, "email": "user@example.com", "orders": [], "phones": ["string"]},
            "payment": {"kind": "card", "last4": "stri"}
        }])
    );
    assert_eq!(e[1].language, ApiLanguage::Json);
}

#[test]
fn bodies_and_security() {
    let d = open("shop.yaml");
    let r = request(&d, "POST /orders");
    assert_eq!(
        r.description,
        "**Deprecated.** Creates and charges it.\n\n[Guide](https://docs.example/orders)"
    );
    assert_eq!(r.body.mode, ApiBodyMode::Raw);
    assert_eq!(r.body.language, ApiLanguage::Json);
    // `id` is read-only, `secret` is only for writing.
    let body = raw(r);
    assert!(body.get("id").is_none());
    assert_eq!(body["secret"], "string");
    assert_eq!(body["payment"]["kind"], "card");
    assert!(has_note(
        &d,
        ApiNoteCode::UnsupportedBody,
        "application/xml"
    ));
    assert_eq!(r.auth.kind, ApiAuthKind::ApiKey);
    assert_eq!(
        params(&r.auth),
        ["in=header", "key=X-Key", "value={{apiKey}}"]
    );
    assert_eq!(
        rows(&r.headers),
        [
            "X-Tenant=shared",
            "Cookie=tenant={{tenantCookie}}",
            "Accept=application/json"
        ]
        .map(|s| if s.starts_with("X-") {
            format!("~{s}")
        } else {
            s.to_owned()
        })
    );
    let e = examples(&d, r);
    let seen: Vec<_> = e
        .iter()
        .map(|e| (e.name.as_str(), e.status, e.body.is_empty()))
        .collect();
    assert_eq!(
        seen,
        [
            ("A small one", 201, false),
            ("big", 201, false),
            ("Nothing", 204, true)
        ]
    );

    let r = request(&d, "GET /orders/{orderId}/lines/{line}.json");
    assert_eq!(r.name, "getLine");
    assert_eq!(r.url, "{{baseUrl}}/orders/:orderId/lines/{{line}}.json");
    assert_eq!(rows(&r.path_vars), ["orderId=42"]);
    assert_eq!(r.auth.kind, ApiAuthKind::None);

    let r = request(&d, "POST /files");
    assert_eq!(r.url, "https://upload.shop.example/files");
    assert_eq!(
        params(&r.auth),
        ["password={{basicPassword}}", "username={{basicUsername}}"]
    );
    let form: Vec<_> = r
        .body
        .form
        .iter()
        .map(|f| {
            (
                f.key.as_str(),
                f.value.as_str(),
                f.file,
                f.enabled,
                f.content_type.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        form,
        [
            ("file", "", true, true, Some("image/png")),
            (
                "meta",
                "{\"name\":\"x\"}",
                false,
                true,
                Some("application/json")
            ),
            ("label", "string", false, false, None),
        ]
    );

    let r = request(&d, "PUT /files");
    assert_eq!(r.body.mode, ApiBodyMode::File);
    assert_eq!(rows(&r.headers), ["Content-Type=application/octet-stream"]);
    assert_eq!(r.auth.kind, ApiAuthKind::Oauth2);
    assert_eq!(
        params(&r.auth),
        [
            "accessTokenUrl=https://id.example/token",
            "addTokenTo=header",
            "authUrl=https://id.example/authorize",
            "clientId={{oauthClientId}}",
            "clientSecret={{oauthClientSecret}}",
            "grant_type=authorization_code",
            "scope=write",
        ]
    );

    let r = request(&d, "POST /tokens");
    assert_eq!(r.body.mode, ApiBodyMode::UrlEncoded);
    assert_eq!(
        rows(&r.body.url_encoded),
        [
            "grant_type=password",
            "~scope=a",
            "~scope=b",
            "~extra={\"deep\":true}"
        ]
    );
}

#[test]
fn by_path() {
    let d = open_with(
        "shop.yaml",
        &ReadOptions {
            group_by_path: true,
            ..Default::default()
        },
    );
    let at = |k: &str| folder(&d, request(&d, k));
    assert_eq!(at("GET /orders"), "orders");
    assert_eq!(
        at("GET /orders/{orderId}/lines/{line}.json"),
        "orders/lines"
    );
    assert_eq!(at("POST /tokens"), "tokens");
}

#[test]
fn version_3_2() {
    let d = open("modern.yaml");
    assert_eq!(d.format, ApiFormat::Openapi32);
    let r = request(&d, "QUERY /items");
    assert_eq!(
        (r.method.as_str(), folder(&d, r).as_str()),
        ("QUERY", "Catalogue/Searching")
    );
    assert_eq!(
        raw(r),
        json!({"name": "box", "kind": "exact", "range": [0, 11], "any": {}, "owner": {"name": "Ana"}})
    );
    let e = examples(&d, r);
    assert_eq!(
        (e[0].name.as_str(), e[0].body.as_str()),
        ("Found", "{\"id\":0}")
    );
    assert_eq!(request(&d, "COPY /items").method, "COPY");
    assert_eq!(rows(&request(&d, "GET /items").query), ["a=1", "b=z"]);
    assert!(has_note(
        &d,
        ApiNoteCode::UnsupportedRequest,
        "webhook itemSold"
    ));
}

#[test]
fn swagger_2() {
    let d = open("swagger-petstore-expanded.yaml");
    assert_eq!(d.format, ApiFormat::Swagger20);
    let c = d.collection.as_ref().unwrap();
    assert_eq!(
        variables(&c.variables),
        ["baseUrl=http://petstore.swagger.io/api"]
    );
    let r = request(&d, "GET /pets");
    // `collectionFormat: csv`
    assert_eq!(rows(&r.query), ["~tags=string", "~limit=0"]);
    let r = request(&d, "POST /pets");
    assert_eq!(raw(r), json!({"name": "string", "tag": "string"}));
    assert_eq!(rows(&request(&d, "DELETE /pets/{id}").path_vars), ["id=0"]);

    let text = r##"{"swagger":"2.0","info":{"title":"F","version":"1"},"basePath":"v1/","host":"h.example",
      "schemes":["http","https"],"consumes":["application/xml"],
      "securityDefinitions":{"o":{"type":"oauth2","flow":"application","tokenUrl":"https://h.example/t","scopes":{"a":"A"}}},
      "security":[{"o":[]}],
      "parameters":{"P":{"name":"p","in":"query","type":"array","items":{"type":"string"},"collectionFormat":"multi","required":true,"default":["x","y"]}},
      "definitions":{"D":{"type":"object","properties":{"n":{"type":"integer"}}}},
      "responses":{"Bad":{"description":"bad","schema":{"$ref":"#/definitions/D"},"examples":{"application/json":{"n":9}}}},
      "paths":{"/f":{"parameters":[{"$ref":"#/parameters/P"}],
        "post":{"parameters":[{"name":"up","in":"formData","type":"file","required":true},{"name":"t","in":"formData","type":"string","default":"q"}],"responses":{"400":{"$ref":"#/responses/Bad"}}},
        "put":{"parameters":[{"name":"b","in":"body","schema":{"$ref":"#/definitions/D"}}],"responses":{}}}}}"##;
    let d = from_text(text);
    let c = d.collection.as_ref().unwrap();
    assert_eq!(c.variables[0].value.value, "https://h.example/v1");
    assert_eq!(params(&c.auth)[4], "grant_type=client_credentials");
    let r = request(&d, "POST /f");
    assert_eq!(rows(&r.query), ["p=x", "p=y"]);
    assert_eq!(r.body.mode, ApiBodyMode::FormData);
    assert!(r.body.form[0].file && r.body.form[0].enabled);
    assert_eq!(
        (r.body.form[1].value.as_str(), r.body.form[1].enabled),
        ("q", false)
    );
    let e = examples(&d, r);
    assert_eq!((e[0].status, e[0].body.as_str()), (400, "{\n  \"n\": 9\n}"));
    let r = request(&d, "PUT /f");
    assert_eq!(r.body.language, ApiLanguage::Xml);
    assert_eq!(
        r.body.raw,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<D>\n  <n>0</n>\n</D>"
    );
}

#[test]
fn files_next_to_it() {
    let path = "petstore-separate/spec/swagger.json";
    let d = open(path);
    assert!(has_note(&d, ApiNoteCode::ExternalRef, "Pet.json"));
    // `../common/Error.json` is outside the folder of the document.
    let d = open_with(
        path,
        &ReadOptions {
            external_refs: true,
            ..Default::default()
        },
    );
    let external: Vec<_> = d
        .notes
        .iter()
        .filter(|n| n.code == ApiNoteCode::ExternalRef)
        .map(|n| n.detail.as_str())
        .collect();
    assert_eq!(external, ["../common/Error.json"]);
    assert_eq!(
        rows(&request(&d, "GET /pets").query),
        ["~tags=string", "~limit=0"]
    );
    assert_eq!(
        raw(request(&d, "POST /pets")),
        json!({"id": 0, "name": "string", "tag": "string", "description": 0})
    );
    // The saved text has everything: reading it again gives the same.
    let again = from_text(&d.spec.as_ref().unwrap().text);
    assert_eq!(
        raw(request(&again, "POST /pets")),
        raw(request(&d, "POST /pets"))
    );
}

#[test]
fn external_refs_stay_in_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let inside = dir.path().join("in");
    std::fs::create_dir_all(inside.join("sub")).unwrap();
    std::fs::write(
        dir.path().join("secret.json"),
        r#"{"type":"string","default":"LEAK"}"#,
    )
    .unwrap();
    std::fs::write(
        inside.join("sub/a.yaml"),
        "Loop: {type: object, properties: {b: {$ref: 'b.yaml#named'}, up: {$ref: '../main.yaml#/components/schemas/M'}}}\n",
    )
    .unwrap();
    std::fs::write(
        inside.join("sub/b.yaml"),
        "X: {$anchor: named, type: object, properties: {v: {default: 5}, back: {$ref: 'a.yaml#/Loop'}}}\n",
    )
    .unwrap();
    let absolute = dir
        .path()
        .join("secret.json")
        .to_string_lossy()
        .replace('\\', "/");
    let main = format!(
        "openapi: 3.1.0\ninfo: {{title: T, version: '1'}}\npaths:\n  /x:\n    post:\n      requestBody: {{content: {{application/json: {{schema: {{type: object, properties: {{a: {{$ref: './sub/a.yaml#/Loop'}}, l1: {{$ref: '../secret.json'}}, l2: {{$ref: 'sub/../../secret.json'}}, l3: {{$ref: '{absolute}'}}, l4: {{$ref: '%2e%2e/secret.json'}}, l5: {{$ref: '\\\\\\\\host\\\\share\\\\x'}}}}}}}}}}}}\ncomponents: {{schemas: {{M: {{const: main}}}}}}\n"
    );
    std::fs::write(inside.join("main.yaml"), main).unwrap();
    let options = ReadOptions {
        external_refs: true,
        ..Default::default()
    };
    let d = read(&Input::Path(inside.join("main.yaml")), &options)
        .unwrap()
        .remove(0);
    let body = raw(&d.requests[0]);
    assert_eq!(body["a"], json!({"b": {"v": 5}, "up": "main"}));
    assert!(!d.requests[0].body.raw.contains("LEAK"), "{body}");
    assert!(!d.spec.as_ref().unwrap().text.contains("LEAK"));
    assert_eq!(
        d.notes
            .iter()
            .filter(|n| n.code == ApiNoteCode::ExternalRef)
            .count(),
        4,
        "{:?}",
        d.notes
    );
}

#[test]
fn public_documents() {
    for (name, operations, folders) in [
        ("petstore.yaml", 3, 1),
        ("petstore-expanded.yaml", 4, 0),
        ("uspto.yaml", 3, 2),
        ("link-example.yaml", 6, 0),
        ("api-with-examples.yaml", 2, 0),
        ("callback-example.yaml", 1, 0),
        ("webhook-example.yaml", 0, 0),
        ("uber.json", 5, 3),
    ] {
        let d = open(name);
        assert_eq!(
            (d.requests.len(), d.folders.len()),
            (operations, folders),
            "{name}"
        );
        assert!(
            d.requests
                .iter()
                .all(|r| r.url.starts_with("{{") || r.url.starts_with("http"))
        );
        for r in d
            .requests
            .iter()
            .filter(|r| r.body.language == ApiLanguage::Json)
        {
            raw(r);
        }
    }
    let d = open("petstore.yaml");
    let r = request(&d, "GET /pets/{petId}");
    assert_eq!(
        (r.url.as_str(), rows(&r.path_vars)),
        ("{{baseUrl}}/pets/:petId", vec!["petId=string".to_owned()])
    );
    let d = open("uspto.yaml");
    let r = request(&d, "POST /{dataset}/{version}/records");
    assert_eq!(r.url, "{{baseUrl}}/:dataset/:version/records");
    assert_eq!(rows(&r.path_vars), ["dataset=oa_citations", "version=v1"]);
    assert_eq!(
        rows(&r.body.url_encoded),
        ["criteria=*:*", "~start=0", "~rows=100"]
    );
    let d = open("api-with-examples.yaml");
    let e = examples(&d, request(&d, "GET /"));
    assert_eq!(e.len(), 2);
    assert_eq!(e[0].status_text, "OK");
    assert!(e[0].body.contains("CURRENT"));
}

#[test]
fn servers_relative_to_the_address() {
    let text =
        "openapi: 3.0.0\ninfo: {title: T, version: '1'}\nservers: [{url: ../v3/}]\npaths: {}\n";
    let read_at = |name: &str| {
        let input = Input::Text {
            name: name.into(),
            text: text.into(),
        };
        let d = read(&input, &ReadOptions::default()).unwrap().remove(0);
        (
            d.collection.unwrap().variables[0].value.value.clone(),
            d.notes.len(),
        )
    };
    assert_eq!(
        read_at("https://h.example/docs/api/openapi.yaml?x=1"),
        ("https://h.example/docs/v3".into(), 0)
    );
    assert_eq!(read_at(""), ("http://localhost/../v3".into(), 1));
}
