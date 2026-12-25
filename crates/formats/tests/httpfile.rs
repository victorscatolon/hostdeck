#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hostdeck_core::api::*;
use hostdeck_formats::{Document, Input, OutFile, ReadOptions, WriteOptions, read, write};
use std::path::PathBuf;

fn open(name: &str) -> Document {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/httpfile")
        .join(name);
    let mut all = read(&Input::Path(path), &ReadOptions::default()).unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}
fn text(source: &str) -> Document {
    let input = Input::Text {
        name: "a.http".into(),
        text: source.into(),
    };
    read(&input, &ReadOptions::default()).unwrap().remove(0)
}
fn rows(rows: &[ApiParam]) -> Vec<String> {
    let row = |p: &ApiParam| {
        let mark = if p.enabled { "" } else { "~" };
        format!("{mark}{}={}", p.key, p.value)
    };
    rows.iter().map(row).collect()
}
fn variables(rows: &[ApiVariable]) -> Vec<String> {
    let row = |v: &ApiVariable| {
        let mark = if v.secret { "*" } else { "" };
        format!("{mark}{}={}", v.key, v.value.value)
    };
    rows.iter().map(row).collect()
}
fn params(a: &ApiAuth) -> Vec<String> {
    let one = |(k, v): (&String, &ApiValue)| format!("{k}={}", v.value);
    a.params.iter().map(one).collect()
}
fn named<'a>(d: &'a Document, name: &str) -> &'a ApiRequest {
    d.requests.iter().find(|r| r.name == name).unwrap()
}
fn notes(all: &[ApiConversionNote], code: ApiNoteCode) -> Vec<String> {
    let same = all.iter().filter(|n| n.code == code);
    same.map(|n| format!("{}: {}", n.place, n.detail)).collect()
}

#[test]
fn both_dialects() {
    let d = open("shop.http");
    let c = d.collection.as_ref().unwrap();
    assert_eq!((d.format, c.name.as_str()), (ApiFormat::HttpFile, "shop"));
    assert_eq!(
        variables(&c.variables),
        [
            "host=https://shop.example",
            "page=2",
            "*apiKey=k-123456",
            "region=eu"
        ]
    );
    let names: Vec<&str> = d.requests.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "List orders",
            "Create",
            "POST /login",
            "Photo",
            "File",
            "Graph",
            "Short",
            "Relative",
            "Live",
            "Call"
        ]
    );

    let r = named(&d, "List orders");
    assert_eq!(
        (r.method.as_str(), r.url.as_str(), r.description.as_str()),
        ("GET", "{{host}}/orders", "All of them")
    );
    assert_eq!(rows(&r.query), ["page={{page}}", "sort=date"]);
    assert_eq!(rows(&r.headers), ["Accept=application/json", "~X-Old=1"]);
    assert_eq!(r.auth.kind, ApiAuthKind::Basic);
    assert_eq!(
        params(&r.auth),
        ["password={{password}}", "username={{user}}"]
    );
    assert_eq!(
        (
            r.settings.follow_redirects,
            r.settings.timeout_ms,
            r.settings.http_version
        ),
        (Some(false), Some(5000), Some(ApiHttpVersion::Http2))
    );

    let r = named(&d, "Create");
    assert_eq!(rows(&r.path_vars), ["id="]);
    assert_eq!(
        rows(&r.headers),
        ["Content-Type=application/json", "X-Request-Id={{$guid}}"]
    );
    assert_eq!(
        (r.body.raw.as_str(), r.body.language),
        (
            "{\n  \"at\": \"{{$timestamp}}\",\n\n  \"from\": \"{{list.response.body.id}}\"\n}",
            ApiLanguage::Json
        )
    );
    assert_eq!(
        r.scripts.pre_request,
        "// HTTP client script, not run:\n//   request.variables.set(\"id\", \"1\");"
    );
    assert!(r.scripts.test.contains("//   client.test(\"ok\""));

    let r = named(&d, "POST /login");
    assert_eq!(rows(&r.body.url_encoded), ["user=ana maria", "note=1&2"]);
    assert_eq!(
        (r.auth.kind, params(&r.auth)),
        (ApiAuthKind::Bearer, vec!["token={{token}}".to_owned()])
    );

    let r = named(&d, "Photo");
    assert!(r.headers.is_empty());
    let f = &r.body.form;
    assert_eq!(
        (f[0].key.as_str(), f[0].value.as_str(), f[0].file),
        ("title", "My photo", false)
    );
    assert_eq!(
        (f[1].key.as_str(), f[1].file, f[1].content_type.as_deref()),
        ("photo", true, Some("image/png"))
    );
    assert!(f[1].files.is_empty(), "nothing of the disk is chosen alone");

    let r = named(&d, "File");
    assert_eq!(
        (r.body.mode, r.settings.cookies),
        (ApiBodyMode::File, Some(false))
    );
    assert_eq!(r.body.file_path, None);
    assert_eq!(
        (r.auth.kind, params(&r.auth)),
        (
            ApiAuthKind::Digest,
            vec!["password=secret-1".to_owned(), "username=ana".into()]
        )
    );

    let r = named(&d, "Graph");
    assert_eq!(
        (r.body.mode, r.method.as_str()),
        (ApiBodyMode::Graphql, "POST")
    );
    assert!(r.headers.is_empty());
    assert_eq!(
        r.body.graphql_query,
        "query One($id: ID!) {\n  one(id: $id) { name }\n}"
    );
    assert_eq!(r.body.graphql_variables, "{ \"id\": 1 }");

    let r = named(&d, "Short");
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("GET", "https://shop.example/health")
    );
    let r = named(&d, "Relative");
    assert_eq!(r.url, "http://localhost:8080/status");
    assert!(r.headers.is_empty());
    assert_eq!(
        params(&r.auth),
        [
            "accessKey=key-1",
            "region=eu-west-1",
            "secretKey=secret-1",
            "service=s3"
        ]
    );
    let r = named(&d, "Live");
    assert_eq!(
        (r.kind, r.body.raw.as_str()),
        (ApiRequestKind::WebSocket, "{\"hello\": 1}")
    );
    let r = named(&d, "Call");
    assert_eq!(
        (r.kind, r.url.as_str()),
        (ApiRequestKind::Grpc, "shop.example:50051")
    );
    assert_eq!(
        (r.grpc.service.as_str(), r.grpc.method.as_str(), r.grpc.tls),
        ("shop.v1.Orders", "Get", true)
    );
    assert_eq!(r.grpc.message, "{ \"id\": 1 }");

    assert_eq!(
        notes(&d.notes, ApiNoteCode::ForeignScript),
        ["Create: pre-request", "Create: response"]
    );
    assert_eq!(
        notes(&d.notes, ApiNoteCode::LocalFile),
        ["Create: response", "Photo: photo", "File: body"]
    );
    assert_eq!(
        notes(&d.notes, ApiNoteCode::UnsupportedField),
        ["Create: {{list.response.body.id}}", ": dev: Security"]
    );
}

#[test]
fn environments_next_to_the_file() {
    let d = open("shop.http");
    let all: Vec<_> = d
        .environments
        .iter()
        .map(|e| (e.name.as_str(), variables(&e.variables)))
        .collect();
    let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        all,
        [
            (
                "dev",
                s(&[
                    "host=http://localhost:8080",
                    "port=8080",
                    "*user=maria",
                    "*password=dev-password"
                ])
            ),
            ("prod", s(&["host=https://shop.example"])),
        ]
    );
}

#[test]
fn public_files() {
    let d = open("eshop-catalog.http");
    let c = d.collection.as_ref().unwrap();
    assert_eq!(
        variables(&c.variables)[..2],
        ["HostAddress=http://localhost:5222", "ApiVersion=1.0"]
    );
    assert_eq!(d.requests[0].name, "GET /openapi/v1.json");
    assert_eq!(rows(&d.requests[3].query), ["api-version={{ApiVersion}}"]);

    let d = open("fhir-json-patch.http");
    let r = named(&d, "Get the bearer token, if authentication is enabled");
    assert_eq!(
        rows(&r.body.url_encoded)[..2],
        [
            "grant_type=client_credentials",
            "client_id=globalAdminServicePrincipal"
        ]
    );
    let r = d.requests.iter().find(|r| r.method == "PATCH").unwrap();
    assert_eq!(r.description, "Add an address");
    assert_eq!(r.auth.kind, ApiAuthKind::Bearer);
    let v: serde_json::Value = serde_json::from_str(&r.body.raw).unwrap();
    assert_eq!(v[0]["path"], "/address/0");
}

#[test]
fn odd_blocks() {
    // A `>` or `<` that is content is not a command.
    let d = text("POST https://a.example\nContent-Type: application/xml\n\n<a>\n  <b/>\n</a>\n");
    assert_eq!(d.requests[0].body.raw, "<a>\n  <b/>\n</a>");
    assert!(d.notes.is_empty());
    let d = text("POST https://a.example\n\n> quoted\n");
    assert_eq!(d.requests[0].body.raw, "> quoted");
    // A script that never ends.
    let d = text("GET https://a.example\n\n> {%\nclient.log(1)\n");
    assert!(d.requests[0].scripts.test.contains("client.log(1)"));
    // Base64 is not a user and a password.
    let d = text("GET https://a.example\nAuthorization: Basic YTpi\n");
    assert_eq!(d.requests[0].auth.kind, ApiAuthKind::Inherit);
    assert_eq!(rows(&d.requests[0].headers), ["Authorization=Basic YTpi"]);
    assert!(text("###\n\n###\n# x\n").requests.is_empty());
}

fn content(files: &[OutFile], path: &str) -> String {
    let file = files.iter().find(|f| f.path == path);
    String::from_utf8(file.unwrap().data.clone()).unwrap()
}

/// Everything that is not an id or a position.
fn same(a: &Document, b: &Document) {
    assert_eq!(a.requests.len(), b.requests.len());
    for (a, b) in a.requests.iter().zip(&b.requests) {
        let clean = |r: &ApiRequest| ApiRequest {
            id: String::new(),
            collection_id: String::new(),
            folder_id: None,
            sort: 0.0,
            scripts: ApiScripts::default(),
            ..r.clone()
        };
        assert_eq!(clean(a), clean(b));
    }
}

#[test]
fn round_trip() {
    let d = open("shop.http");
    let options = WriteOptions {
        secrets: true,
        examples: false,
    };
    let (files, out) = write(&d, ApiFormat::HttpFile, &options).unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "shop.http",
            "http-client.env.json",
            "http-client.private.env.json"
        ]
    );
    assert!(notes(&out, ApiNoteCode::UnsupportedAuth).is_empty());
    let folder = tempfile::tempdir().unwrap();
    for f in &files {
        std::fs::write(folder.path().join(&f.path), &f.data).unwrap();
    }
    let input = Input::Path(folder.path().join("shop.http"));
    let again = read(&input, &ReadOptions::default()).unwrap().remove(0);
    same(&d, &again);
    let values = |d: &Document| variables(&d.collection.as_ref().unwrap().variables);
    assert_eq!(values(&d), values(&again));
    let environments = |d: &Document| -> Vec<Vec<String>> {
        let one = |e: &ApiEnvironment| {
            let mut v = variables(&e.variables);
            v.sort();
            v
        };
        d.environments.iter().map(one).collect()
    };
    assert_eq!(environments(&d), environments(&again));
}

#[test]
fn secrets_stay() {
    let d = open("shop.http");
    let options = WriteOptions::default();
    let (files, out) = write(&d, ApiFormat::HttpFile, &options).unwrap();
    for f in &files {
        let t = String::from_utf8(f.data.clone()).unwrap();
        for secret in ["k-123456", "secret-1", "dev-password", "maria\""] {
            assert!(!t.contains(secret), "{}: {secret}", f.path);
        }
    }
    let http = content(&files, "shop.http");
    assert!(http.contains("Authorization: Basic {{user}} {{password}}"));
    assert!(!files.iter().any(|f| f.path.contains("private")));
    assert!(notes(&out, ApiNoteCode::SecretLeftOut).contains(&": apiKey".to_owned()));
}

#[test]
fn what_would_break_the_file() {
    let mut d = text("### a\nPOST https://a.example/:id\n\nx\n");
    let r = &mut d.requests[0];
    r.name = "two\nlines".into();
    r.description = "@name other\nabout".into();
    r.path_vars[0].value = "7".into();
    r.body.raw = "one\n### two\nGET https://b.example".into();
    r.headers.push(ApiParam {
        key: "X-A".into(),
        value: "1\nX-B: 2".into(),
        enabled: true,
        ..ApiParam::default()
    });
    let (files, _) = write(&d, ApiFormat::HttpFile, &WriteOptions::default()).unwrap();
    let again = text(&content(&files, "a.http"));
    assert_eq!(again.requests.len(), 1);
    let r = &again.requests[0];
    assert_eq!(
        (r.name.as_str(), r.url.as_str()),
        ("two lines", "https://a.example/7")
    );
    assert_eq!(rows(&r.headers), ["X-A=1 X-B: 2"]);
    assert!(r.body.raw.contains("### two"));
}

#[test]
fn many_variables() {
    let start = std::time::Instant::now();
    let source: String = (0..200_000).map(|i| format!("@v{i}=1\n")).collect();
    let d = text(&(source + "GET https://a.example\n"));
    assert_eq!(d.requests.len(), 1);
    assert!(start.elapsed().as_secs() < 20);
}
