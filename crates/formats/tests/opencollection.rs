#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hostdeck_core::api::*;
use hostdeck_formats::{
    Document, Input, OutFile, ReadOptions, WriteOptions, opencollection, read, write, yaml,
};
use serde_json::Value;
use std::path::PathBuf;

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/opencollection")
        .join(name)
}
fn open(name: &str) -> Document {
    let mut all = read(&Input::Path(path(name)), &ReadOptions::default()).unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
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
        let off = if v.enabled { "" } else { "~" };
        let secret = if v.secret { "*" } else { "" };
        format!("{off}{secret}{}={}", v.key, v.value.value)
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
fn folder_of_bruno() {
    let d = open("shop-bru");
    let c = d.collection.as_ref().unwrap();
    assert_eq!(
        (d.format, c.name.as_str(), c.description.as_str()),
        (ApiFormat::Bruno, "Shop", "# Shop\n\nAll of it.")
    );
    assert_eq!(
        (c.auth.kind, params(&c.auth)),
        (ApiAuthKind::Bearer, vec!["token={{token}}".to_owned()])
    );
    assert_eq!(variables(&c.variables), ["page=2"]);
    assert_eq!(c.proxy, "http://proxy.example:3128");
    assert!(c.client_certs.is_empty());
    assert_eq!(
        c.scripts.pre_request,
        "// Bruno script, not run:\n// bru.setVar(\"a\", 1);"
    );

    let environments: Vec<_> = d
        .environments
        .iter()
        .map(|e| (e.name.as_str(), variables(&e.variables)))
        .collect();
    let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        environments,
        [
            (
                "Local",
                s(&[
                    "host=http://localhost:8080",
                    "~old=1",
                    "key=one\n  two",
                    "*token=",
                    "~*password="
                ])
            ),
            (
                "Prod",
                s(&[
                    "host=https://shop.example",
                    "~old=1",
                    "key=one\n  two",
                    "*token=",
                    "~*password="
                ])
            ),
        ]
    );
    assert_eq!(d.environments[0].color.as_deref(), Some("#ff0000"));
    assert_eq!(d.environments[0].variables[2].description, "Many lines");

    assert_eq!(d.folders.len(), 1);
    let f = &d.folders[0];
    assert_eq!(
        (f.name.as_str(), f.auth.kind),
        ("The orders", ApiAuthKind::Inherit)
    );
    assert_eq!(variables(&f.variables), ["size=50"]);
    let names: Vec<&str> = d.requests.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Create", "List", "Upload", "Graph"]);

    let r = named(&d, "List");
    assert_eq!(r.folder_id.as_ref(), Some(&f.id));
    assert_eq!(
        (r.method.as_str(), r.url.as_str(), r.description.as_str()),
        ("GET", "{{host}}/orders/:id", "Lists **all**.")
    );
    assert_eq!(rows(&r.query), ["page={{page}}", "~sort=date"]);
    assert_eq!(r.query[0].description, "Which one");
    assert_eq!(rows(&r.path_vars), ["id=7"]);
    assert_eq!(
        rows(&r.headers),
        ["Accept=application/json", "X-Folder=1", "X-All=folder"]
    );
    assert_eq!(r.auth.kind, ApiAuthKind::Inherit);
    assert_eq!(
        r.settings,
        ApiSettings {
            encode_url: Some(false),
            timeout_ms: Some(5000),
            follow_redirects: Some(false),
            max_redirects: Some(3),
            ..ApiSettings::default()
        }
    );
    // After the response, both.
    assert!(r.scripts.test.contains("// bru.setVar(\"n\", res.body.n);"));
    assert!(r.scripts.test.contains("//   expect(res.status)"));
    let e = &d.examples[0];
    assert_eq!(
        (
            e.name.as_str(),
            e.status,
            e.status_text.as_str(),
            e.body.as_str()
        ),
        ("Fine", 200, "OK", "{\n  \"ok\": true\n}")
    );
    assert_eq!((&e.request_id, e.language), (&r.id, ApiLanguage::Json));
    assert_eq!(rows(&e.headers), ["Content-Type=application/json"]);

    let r = named(&d, "Create");
    assert_eq!(
        (r.body.raw.as_str(), r.body.language),
        ("{\n  \"a\": [\n    1\n  ]\n}", ApiLanguage::Json)
    );
    assert_eq!(
        params(&r.auth),
        [
            "accessTokenUrl=https://id.example/token",
            "addTokenTo=header",
            "authUrl=https://id.example/authorize",
            "clientId=web",
            "clientSecret=secret-1",
            "client_authentication=header",
            "grant_type=authorization_code_with_pkce",
            "headerPrefix=Bearer",
            "redirect_uri=http://localhost/cb",
            "scope=read write"
        ]
    );

    let r = named(&d, "Upload");
    assert_eq!(r.auth.kind, ApiAuthKind::None);
    let form: Vec<_> = r
        .body
        .form
        .iter()
        .map(|f| (f.key.as_str(), f.value.as_str(), f.file, f.enabled))
        .collect();
    assert_eq!(
        form,
        [
            ("title", "Mine", false, true),
            ("photo", "", true, true),
            ("off", "x", false, false)
        ]
    );
    assert_eq!(r.body.form[0].content_type.as_deref(), Some("text/plain"));
    assert!(r.body.form[1].files.is_empty());

    let r = named(&d, "Graph");
    assert_eq!(
        (
            r.body.mode,
            r.body.graphql_query.as_str(),
            r.body.graphql_variables.as_str()
        ),
        (ApiBodyMode::Graphql, "{ one { id } }", "{\"a\": 1}")
    );
    // The name of the authentication is kept, its values are not.
    assert_eq!(r.auth.kind, ApiAuthKind::Unsupported);
    assert!(!format!("{r:?}").contains("secret-2"));

    assert_eq!(
        notes(&d.notes, ApiNoteCode::InvalidPart),
        [": assets/broken.bru"]
    );
    assert_eq!(
        notes(&d.notes, ApiNoteCode::LocalFile),
        [": certificate: api.example", "Upload: photo"]
    );
    assert_eq!(
        notes(&d.notes, ApiNoteCode::ForeignScript),
        [": pre-request", "The orders / List: response"]
    );
    assert_eq!(
        notes(&d.notes, ApiNoteCode::UnsupportedField),
        [
            "The orders / List: actions",
            "The orders / List: assertions",
            "The orders / List: variables of the request"
        ]
    );
    assert_eq!(
        notes(&d.notes, ApiNoteCode::UnsupportedAuth),
        ["Graph: wsse"]
    );
}

#[test]
fn folder_of_open_collection() {
    let d = open("shop-yml");
    let c = d.collection.as_ref().unwrap();
    assert_eq!(
        (d.format, c.name.as_str(), c.description.as_str()),
        (ApiFormat::OpenCollection, "Shop", "# Shop")
    );
    assert_eq!(c.proxy, "https://proxy.example:443");
    assert_eq!(variables(&c.variables), ["size=50", "kind=b"]);
    assert_eq!(params(&c.auth), ["in=query", "key=X-Key", "value={{key}}"]);
    assert_eq!(
        variables(&d.environments[0].variables),
        ["host=http://localhost", "*key="]
    );
    let f = &d.folders[0];
    assert_eq!(
        (
            f.description.as_str(),
            params(&f.auth),
            f.settings.timeout_ms
        ),
        (
            "About orders",
            vec!["password=secret-1".to_owned(), "username=ana".into()],
            Some(1000)
        )
    );

    let r = named(&d, "Sparql");
    assert_eq!(r.body.raw, "SELECT * WHERE {}");
    assert_eq!(
        rows(&r.headers),
        ["X-All=yes", "Content-Type=application/sparql-query"]
    );
    assert_eq!(
        (r.settings.http_version, r.settings.follow_redirects),
        (Some(ApiHttpVersion::Http2), None)
    );
    let r = named(&d, "Stream");
    assert_eq!(
        (r.kind, r.url.as_str(), r.grpc.tls, r.grpc.message.as_str()),
        (
            ApiRequestKind::Grpc,
            "shop.example:50051",
            true,
            "{\"a\":1}\n{\"b\":2}"
        )
    );
    assert_eq!(
        (r.grpc.service.as_str(), r.grpc.method.as_str()),
        ("shop.v1.Orders", "Watch")
    );
    let r = named(&d, "Login");
    assert_eq!(rows(&r.body.url_encoded), ["user=ana", "~old=1"]);
    // Without the word, the one of the collection is not used.
    assert_eq!(r.auth.kind, ApiAuthKind::None);
    assert_eq!(notes(&d.notes, ApiNoteCode::InvalidPart), [": Broken.yml"]);
    assert_eq!(
        notes(&d.notes, ApiNoteCode::UnsupportedBody),
        ["Orders / Sparql: 1 / 2"]
    );
}

#[test]
fn public_files() {
    let r = &open("request.bru").requests[0];
    assert_eq!(
        (r.name.as_str(), r.method.as_str()),
        ("Send Bulk SMS", "GET")
    );
    assert_eq!(
        rows(&r.query),
        [
            "apiKey=secret",
            "numbers=998877665",
            "key with spaces=is allowed",
            "colon:parameter=is allowed",
            "nested escaped \"quote\"=is allowed",
            "{braces}=is allowed",
            "~disabled:colon:parameter=is allowed",
            "~message=hello"
        ]
    );
    assert_eq!(rows(&r.path_vars), ["id=123"]);
    assert_eq!(params(&r.auth), ["token=123"]);
    assert_eq!(r.body.raw, "{\n  \"hello\": \"world\"\n}");

    let d = open("examples-complex.bru");
    let examples: Vec<_> = d
        .examples
        .iter()
        .map(|e| (e.name.as_str(), e.status, e.language))
        .collect();
    assert_eq!(
        examples,
        [
            ("JSON API Example", 201, ApiLanguage::Json),
            ("XML API Example", 201, ApiLanguage::Xml),
            ("Text API Example", 201, ApiLanguage::Text)
        ]
    );
    assert_eq!(d.examples[2].body, "Success: true\nFormat: text\nID: 3");

    let d = open("form-data-complex.bru");
    let r = &d.requests[0];
    assert!(r.body.form[0].file && !r.body.form[3].file);
    assert_eq!(r.body.form[3].value, "finance,q4,2024");
    assert_eq!(d.examples.len(), 2);

    let r = &open("SayHello.bru").requests[0];
    assert_eq!(
        (r.kind, r.url.as_str(), r.grpc.service.as_str()),
        (ApiRequestKind::Grpc, "{{host}}", "hello.HelloService")
    );
    assert_eq!(r.grpc.message, "{\n  \"greeting\": \"supra\"\n}");

    let d = open("ws-collection.yml");
    let r = &d.requests[0];
    assert_eq!(
        (r.kind, r.url.as_str(), r.body.language, r.body.raw.as_str()),
        (
            ApiRequestKind::WebSocket,
            "ws://localhost:8081/ws/echo",
            ApiLanguage::Json,
            "{\n  \"hello\": \"world\"\n}"
        )
    );
}

fn validate(files: &[OutFile]) -> Value {
    let schema = std::fs::read_to_string(path("opencollection.schema.json")).unwrap();
    let schema: Value = serde_json::from_str(&schema).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    assert_eq!(files.len(), 1);
    let text = String::from_utf8(files[0].data.clone()).unwrap();
    let value = yaml::parse(&text).unwrap();
    let errors: Vec<String> = validator
        .iter_errors(&value)
        .map(|e| format!("{}: {e}", e.instance_path()))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}\n{text}");
    value
}
fn options(secrets: bool) -> WriteOptions {
    WriteOptions {
        secrets,
        examples: true,
    }
}
fn save(files: &[OutFile]) -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    for f in files {
        let path = folder.path().join(&f.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, &f.data).unwrap();
    }
    folder
}

/// Everything that is not an id or a position.
fn same(a: &Document, b: &Document) {
    let folder = |d: &Document, id: &Option<String>| {
        let f = d.folders.iter().find(|f| Some(&f.id) == id.as_ref());
        f.map(|f| f.name.clone())
    };
    let sorted = |d: &Document| {
        let mut all: Vec<ApiRequest> = d
            .requests
            .iter()
            .map(|r| ApiRequest {
                id: String::new(),
                collection_id: String::new(),
                sort: 0.0,
                folder_id: folder(d, &r.folder_id),
                ..r.clone()
            })
            .collect();
        all.sort_by(|a, b| (&a.folder_id, &a.name).cmp(&(&b.folder_id, &b.name)));
        all
    };
    let (x, y) = (sorted(a), sorted(b));
    assert_eq!(x.len(), y.len());
    for (x, y) in x.iter().zip(&y) {
        assert_eq!(x, y);
    }
    for (x, y) in a.folders.iter().zip(&b.folders) {
        assert_eq!(
            (&x.name, &x.description, &x.auth, &x.variables, &x.settings),
            (&y.name, &y.description, &y.auth, &y.variables, &y.settings)
        );
        assert_eq!((&x.scripts, &x.extra), (&y.scripts, &y.extra));
    }
    let (x, y) = (
        a.collection.as_ref().unwrap(),
        b.collection.as_ref().unwrap(),
    );
    assert_eq!(
        (&x.name, &x.description, &x.auth, &x.variables, &x.proxy),
        (&y.name, &y.description, &y.auth, &y.variables, &y.proxy)
    );
    assert_eq!((&x.scripts, &x.extra), (&y.scripts, &y.extra));
    let examples = |d: &Document| -> Vec<ApiExample> {
        let one = |e: &ApiExample| ApiExample {
            id: String::new(),
            collection_id: String::new(),
            request_id: String::new(),
            sort: 0.0,
            ..e.clone()
        };
        d.examples.iter().map(one).collect()
    };
    assert_eq!(examples(a), examples(b));
    for (x, y) in a.environments.iter().zip(&b.environments) {
        assert_eq!(
            (&x.name, &x.color, &x.variables),
            (&y.name, &y.color, &y.variables)
        );
    }
}

#[test]
fn round_trip() {
    for name in ["shop-bru", "shop-yml", "request.bru", "ws-collection.yml"] {
        let mut d = open(name);
        // Said with a note, and not written.
        for r in &mut d.requests {
            if r.auth.kind == ApiAuthKind::Unsupported {
                r.auth = ApiAuth {
                    kind: ApiAuthKind::None,
                    ..ApiAuth::default()
                };
            }
        }
        let (files, _) = opencollection::write_bundled(&d, &options(true)).unwrap();
        validate(&files);
        let input = Input::Text {
            name: files[0].path.clone(),
            text: String::from_utf8(files[0].data.clone()).unwrap(),
        };
        same(&d, &read(&input, &ReadOptions::default()).unwrap()[0]);

        let (files, _) = write(&d, ApiFormat::OpenCollection, &options(true)).unwrap();
        let folder = save(&files);
        let input = Input::Path(folder.path().to_path_buf());
        same(&d, &read(&input, &ReadOptions::default()).unwrap()[0]);
    }
}

#[test]
fn layout_of_the_folder() {
    let mut d = open("shop-yml");
    let mut other = named(&d, "Login").clone();
    other.name = "LOGIN".into();
    other.id = "x".into();
    other.sort = 1000.0;
    d.requests.push(other);
    d.folders[0].name = "../a:b".into();
    let (files, _) = write(&d, ApiFormat::OpenCollection, &options(true)).unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "opencollection.yml",
            "environments/Local.yml",
            "-.-a-b/folder.yml",
            "-.-a-b/Sparql.yml",
            "Login.yml",
            "Stream.yml",
            "LOGIN-1.yml"
        ]
    );
}

/// The other readers of the crate give documents that also have to be valid.
#[test]
fn from_other_formats() {
    let tests = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests");
    for name in [
        "openapi/shop.yaml",
        "openapi/petstore-expanded.yaml",
        "insomnia/shop-v5.yaml",
        "insomnia/auth-types.yaml",
        "har/shop.har",
        "httpfile/shop.http",
    ] {
        let input = Input::Path(tests.join(name));
        let d = read(&input, &ReadOptions::default()).unwrap().remove(0);
        for secrets in [true, false] {
            let (files, _) = opencollection::write_bundled(&d, &options(secrets)).unwrap();
            validate(&files);
        }
    }
}

#[test]
fn secrets_stay_and_scripts_do_not_run() {
    let mut d = open("shop-bru");
    let c = d.collection.as_mut().unwrap();
    c.variables.push(ApiVariable {
        key: "hidden".into(),
        value: ApiValue::plain("value-of-it"),
        secret: true,
        enabled: true,
        ..ApiVariable::default()
    });
    c.scripts.pre_request = "pm.test('a')".into();
    c.scripts.test = "}\npm.x".into();
    let (files, out) = opencollection::write_bundled(&d, &options(false)).unwrap();
    let v = validate(&files);
    let text = String::from_utf8(files[0].data.clone()).unwrap();
    assert!(!text.contains("value-of-it") && !text.contains("secret-1"));
    let left = notes(&out, ApiNoteCode::SecretLeftOut);
    assert!(left.contains(&": hidden".to_owned()), "{left:?}");
    assert!(
        left.contains(&"The orders / Create: auth: clientSecret".to_owned()),
        "{left:?}"
    );
    assert_eq!(
        v["request"]["scripts"][1]["code"],
        "// Postman script, not run:\n// }\n// pm.x"
    );
    // The scripts of Bruno go back as they were, while nobody changes them.
    let list = &v["items"][0]["items"][1];
    assert_eq!(list["info"]["name"], "List");
    assert_eq!(list["runtime"]["scripts"][0]["type"], "after-response");
    assert_eq!(list["runtime"]["scripts"][1]["type"], "tests");
    assert_eq!(list["runtime"]["actions"][0]["variable"]["name"], "next");
}

#[test]
fn a_folder_that_stops_the_authentication() {
    let mut d = open("shop-yml");
    d.folders[0].auth = ApiAuth {
        kind: ApiAuthKind::None,
        ..ApiAuth::default()
    };
    let (files, _) = opencollection::write_bundled(&d, &options(true)).unwrap();
    let v = validate(&files);
    assert!(v["items"][0]["items"][0]["http"].get("auth").is_none());
}

/// Each file of a folder cut in several places, and without each of its lines.
#[test]
fn broken_folders() {
    for name in ["shop-bru", "shop-yml"] {
        let root = path(name);
        let mut names = Vec::new();
        let mut pending = vec![root.clone()];
        while let Some(folder) = pending.pop() {
            for e in std::fs::read_dir(folder).unwrap() {
                let p = e.unwrap().path();
                match p.is_dir() {
                    true => pending.push(p),
                    false => names.push(p.strip_prefix(&root).unwrap().to_path_buf()),
                }
            }
        }
        let folder = tempfile::tempdir().unwrap();
        for n in &names {
            let to = folder.path().join(n);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(root.join(n), to).unwrap();
        }
        for n in &names {
            let whole = std::fs::read_to_string(root.join(n)).unwrap();
            let lines: Vec<&str> = whole.lines().collect();
            let cuts = (0..12).map(|i| whole[..whole.len() * i / 12].to_owned());
            let without = (0..lines.len()).map(|i| {
                let mut l = lines.clone();
                l.remove(i);
                l.join("\n")
            });
            for broken in cuts.chain(without) {
                std::fs::write(folder.path().join(n), &broken).unwrap();
                let input = Input::Path(folder.path().to_path_buf());
                for d in read(&input, &ReadOptions::default()).unwrap_or_default() {
                    write(&d, ApiFormat::OpenCollection, &options(false)).unwrap();
                }
            }
            std::fs::write(folder.path().join(n), &whole).unwrap();
        }
    }
}

#[test]
fn large_environments() {
    // Many of them based on a large one.
    let start = std::time::Instant::now();
    let base: Vec<Value> = (0..5000)
        .map(|i| serde_json::json!({"name": format!("v{i}"), "value": ""}))
        .collect();
    let mut all = vec![serde_json::json!({"name": "base", "variables": base})];
    all.extend((0..5000).map(|i| serde_json::json!({"name": format!("e{i}"), "extends": "base"})));
    let text = serde_json::json!({"opencollection": "1.0.0", "config": {"environments": all}});
    let input = Input::Text {
        name: String::new(),
        text: text.to_string(),
    };
    assert!(read(&input, &ReadOptions::default()).is_err());
    assert!(start.elapsed().as_secs() < 20);
}
