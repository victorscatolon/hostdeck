#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::api::*;
use portopus_formats::{Document, Input, ReadOptions, read};
use std::path::PathBuf;

fn open(name: &str) -> Document {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/insomnia")
        .join(name);
    let mut all = read(&Input::Path(path), &ReadOptions::default()).unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}
fn rows(rows: &[ApiParam]) -> Vec<String> {
    rows.iter()
        .map(|p| format!("{}{}={}", if p.enabled { "" } else { "~" }, p.key, p.value))
        .collect()
}
fn variables(vars: &[ApiVariable]) -> Vec<String> {
    vars.iter()
        .map(|v| {
            format!(
                "{}{}{}={}",
                if v.enabled { "" } else { "~" },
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
fn named<'a>(d: &'a Document, name: &str) -> &'a ApiRequest {
    d.requests.iter().find(|r| r.name == name).unwrap()
}
fn notes(d: &Document, code: ApiNoteCode) -> Vec<String> {
    d.notes
        .iter()
        .filter(|n| n.code == code)
        .map(|n| format!("{}: {}", n.place, n.detail))
        .collect()
}

#[test]
fn version_5() {
    let d = open("shop-v5.yaml");
    let c = d.collection.as_ref().unwrap();
    assert_eq!(
        (d.format, c.name.as_str(), c.description.as_str()),
        (ApiFormat::Insomnia5, "Shop", "The shop")
    );
    assert_eq!(
        (c.auth.kind, params(&c.auth)),
        (ApiAuthKind::Bearer, vec!["token={{auth.token}}".to_owned()])
    );
    assert_eq!(
        variables(&c.variables),
        [
            "base_url=https://{{host}}",
            "host=shop.example",
            "*auth.token=abc12345",
            "tags=[\"a\",\"b\"]",
            "tags.0=a",
            "tags.1=b"
        ]
    );
    let envs: Vec<_> = d
        .environments
        .iter()
        .map(|e| (e.name.as_str(), e.color.as_deref(), variables(&e.variables)))
        .collect();
    let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        envs,
        [
            (
                "Staging",
                Some("#ff0000"),
                s(&["host=staging.example", "*db.port=5432"])
            ),
            (
                "Pairs",
                None,
                s(&["host=kv.example", "~off=x", "*vault.pin="])
            ),
        ]
    );
    assert_eq!(d.environments[0].collection_id.as_ref(), Some(&c.id));

    let f = &d.folders[0];
    assert_eq!(
        (f.name.as_str(), f.description.as_str()),
        ("Orders", "About orders")
    );
    assert_eq!(variables(&f.variables), ["page_size=50"]);
    assert_eq!(
        params(&f.auth),
        ["in=header", "key=X-Key", "value={{api key}}"]
    );
    assert_eq!(f.scripts.pre_request, "pm.environment.set('a', '1');");

    let r = named(&d, "List");
    assert_eq!(r.folder_id.as_ref(), Some(&f.id));
    assert_eq!(
        (r.method.as_str(), r.url.as_str(), r.description.as_str()),
        ("GET", "{{base_url}}/orders/:id/lines", "Lists")
    );
    assert_eq!(rows(&r.query), ["fixed=1", "limit={{page_size}}", "~old=x"]);
    assert_eq!(r.query[1].description, "How many");
    assert_eq!(rows(&r.path_vars), ["id=7"]);
    assert_eq!(rows(&r.headers), ["x-folder=own", "X-All=folder"]);
    assert_eq!(r.auth.kind, ApiAuthKind::None);
    assert_eq!(
        (
            r.settings.encode_url,
            r.settings.follow_redirects,
            r.settings.cookies
        ),
        (Some(false), Some(false), Some(false))
    );
    assert_eq!(
        r.scripts.test,
        "pm.test('ok', () => pm.response.code === 200);"
    );
    assert_eq!(
        r.scripts.pre_request,
        "// Insomnia script, not run:\n// const x = insomnia.vault.get('a');"
    );
    let e = &d.examples[0];
    assert_eq!(
        (&e.request_id, e.name.as_str(), e.status, e.body.as_str()),
        (&r.id, "Found", 200, "{\"a\":1}")
    );
    assert_eq!(e.language, ApiLanguage::Json);

    let r = named(&d, "Upload");
    assert_eq!(rows(&r.headers), ["X-Folder={{tenant}}", "X-All=folder"]);
    assert!(r.body.form[0].file && r.body.form[0].files.is_empty());
    assert_eq!(r.body.form[1].value, "{{$guid}}");
    let r = named(&d, "Login");
    assert_eq!(rows(&r.body.url_encoded)[0], "user=ana");
    assert!(r.folder_id.is_none());
    assert_eq!(rows(&r.headers), ["X-All=1"]);
    assert_eq!(
        params(&r.auth),
        [
            "accessTokenUrl=https://id/t",
            "authUrl=https://id/a",
            "clientId=c",
            "clientSecret=s",
            "client_authentication=header",
            "grant_type=authorization_code_with_pkce",
            "redirect_uri=http://localhost/cb",
            "scope=a b"
        ]
    );
    let r = named(&d, "Chat");
    assert_eq!(
        (r.kind, r.body.raw.as_str()),
        (ApiRequestKind::WebSocket, "{\"hi\": 1}")
    );
    let r = named(&d, "Say");
    assert_eq!(r.kind, ApiRequestKind::Grpc);
    assert_eq!(
        (r.url.as_str(), r.grpc.tls, r.grpc.reflection),
        ("grpc.example:443", true, false)
    );
    assert_eq!(
        (
            r.grpc.service.as_str(),
            r.grpc.method.as_str(),
            r.grpc.message.as_str()
        ),
        ("pkg.Greeter", "SayHello", "{\"name\": \"x\"}")
    );

    assert_eq!(
        notes(&d, ApiNoteCode::ForeignScript),
        ["Orders / List: pre-request"]
    );
    assert_eq!(
        notes(&d, ApiNoteCode::LocalFile),
        ["Orders / Upload: f", "Say: .proto"]
    );
    assert_eq!(
        notes(&d, ApiNoteCode::UnsupportedField),
        ["Login: {% prompt %}"]
    );
    assert_eq!(
        notes(&d, ApiNoteCode::UnsupportedRequest),
        ["Live: Socket.IO"]
    );
    assert_eq!(notes(&d, ApiNoteCode::SecretLeftOut), [": pin"]);
}

#[test]
fn version_4() {
    let d = open("insomnia_v4.json");
    let c = d.collection.as_ref().unwrap();
    assert_eq!(
        (d.format, c.name.as_str()),
        (ApiFormat::Insomnia4, "Swagger Petstore 1.0.0")
    );
    assert_eq!(
        variables(&c.variables),
        ["base_url={{scheme}}://{{host}}{{base_path}}"]
    );
    assert_eq!(
        (d.requests.len(), d.folders.len(), d.environments.len()),
        (13, 1, 1)
    );
    assert_eq!(
        variables(&d.environments[0].variables),
        [
            "scheme=http",
            "base_path=/v2",
            "host=petstore.swagger.io",
            "*apiKey=apiKey"
        ]
    );
    let r = named(&d, "Example 2");
    assert_eq!(r.folder_id.as_ref(), Some(&d.folders[0].id));
    assert_eq!(notes(&d, ApiNoteCode::ForeignScript), [": ExampleSuite"]);
}

#[test]
fn version_4_details() {
    let text = r#"{"_type":"export","__export_format":4,"resources":[
      {"_id":"r1","_type":"request","parentId":"w","name":"B","metaSortKey":2,"url":"{{ _.u }}","method":"PUT","body":{"mimeType":"application/xml","text":"<a>{{ _.u }}</a>"},
       "preRequestScript":"insomnia.test('x')","settingFollowRedirects":"on","authentication":{"type":"iam","accessKeyId":"AK","secretAccessKey":"SK","region":"r"},"headers":[{"name":"Content-Type","value":"text/xml"}]},
      {"_id":"r2","_type":"request","parentId":"w","name":"A","metaSortKey":1,"url":"x.example","description":"d","body":{}},
      {"_id":"w","_type":"workspace","parentId":null,"name":"One"},
      {"_id":"w2","_type":"workspace","parentId":null,"name":"Two"},
      {"_id":"g","_type":"request_group","parentId":"g","name":"loop"},
      {"_id":"ws","_type":"websocket_request","parentId":"w2","name":"S","url":"ws://h"},
      {"_id":"p","_type":"websocket_payload","parentId":"ws","value":"hello"}]}"#;
    let docs = read(
        &Input::Text {
            name: String::new(),
            text: text.into(),
        },
        &ReadOptions::default(),
    )
    .unwrap();
    assert_eq!(docs.len(), 2);
    let names: Vec<_> = docs[0]
        .requests
        .iter()
        .map(|r| (r.name.as_str(), r.description.as_str()))
        .collect();
    assert_eq!(names, [("A", "d"), ("B", "")]);
    let r = &docs[0].requests[1];
    assert_eq!(
        (r.body.language, r.body.raw.as_str()),
        (ApiLanguage::Xml, "<a>{{u}}</a>")
    );
    assert_eq!(
        (r.scripts.pre_request.as_str(), r.settings.follow_redirects),
        ("pm.test('x')", Some(true))
    );
    assert_eq!(
        (r.auth.kind, params(&r.auth)),
        (
            ApiAuthKind::AwsV4,
            ["accessKey=AK", "region=r", "secretKey=SK"]
                .map(str::to_owned)
                .to_vec()
        )
    );
    assert_eq!(docs[1].requests[0].body.raw, "hello");
}

#[test]
fn public_files() {
    let d = open("graphql.yaml");
    let r = named(&d, "GraphQL request with variables");
    assert_eq!(r.body.mode, ApiBodyMode::Graphql);
    assert!(
        r.body
            .graphql_query
            .starts_with("query($vars: VarsInput) {")
    );
    assert!(r.body.graphql_variables.contains("\"intVar\": 3"));
    assert_eq!(
        named(&d, "GraphQL request with number")
            .body
            .graphql_variables,
        "{ \"inputVar\": {{intVar}} }"
    );
    let d = open("environments.yaml");
    assert_eq!(
        d.requests[0].body.raw,
        "{{exampleObject.anotherString}}\n{{exampleString}}\n{{exampleNumber}}\n{{exampleObject.anotherNumber}}"
    );
    assert_eq!(
        variables(&d.environments[0].variables),
        [
            "exampleString=subenvA0",
            "exampleNumber=1111",
            "exampleObject.anotherString=subenvA1",
            "exampleObject.anotherNumber=1111"
        ]
    );
    let d = open("auth-types.yaml");
    assert_eq!(
        (d.requests[0].auth.kind, d.requests[1].auth.kind),
        (ApiAuthKind::Basic, ApiAuthKind::Oauth1)
    );
    assert_eq!(
        rows(&d.requests[0].headers),
        ["~Authorization=Basic dXNlcjpwYXNz"]
    );
    assert_eq!(notes(&d, ApiNoteCode::UnsupportedField), [": cookies"]);
    let d = open("production_environment.yaml");
    assert!(d.collection.is_none());
    assert_eq!(
        (
            d.environments[0].name.as_str(),
            &d.environments[0].collection_id
        ),
        ("Production", &None)
    );
    let d = open("security_collection.yaml");
    assert!(
        d.requests
            .iter()
            .any(|r| r.scripts.test.starts_with("pm.test('Status is 200'"))
    );
    assert!(!open("after-response-collection.yaml").requests.is_empty());
}
