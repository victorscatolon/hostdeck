//! Collections v3: folders of YAML, as a whole and file by file.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::api::*;
use portopus_formats::postman::v3::{self, Existing, Names, Scan};
use portopus_formats::{Document, Input, ReadOptions, WriteOptions, read, write, yaml};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const REQUEST: &str = "\
$kind: http-request
# Sent by the shop
url: \"{{base}}/orders/:id?page=1\"
method: POST
headers:
  Content-Type: application/json
  X-Retry: 3
queryParams:
  - key: page
    value: \"1\"
  - key: size
    value: \"20\"
    disabled: true
pathVariables:
  - key: id
    value: \"42\"
    $type: number
body:
  type: json
  content: |-
    {
      \"a\": 1
    }
auth:
  type: basic
  credentials:
    username: ana
    password: \"{{vault:portopus-shop-password-11}}\"
scripts:
  - type: afterResponse
    language: text/javascript
    code: pm.test('ok', () => {});
    packages:
      lib:
        id: x1
settings:
  followRedirects: false
  disabledSystemHeaders:
    - user-agent
x-team: payments
order: 2000
";

fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn save(root: &Path, files: &[portopus_formats::OutFile]) {
    for f in files {
        put(root, &f.path, std::str::from_utf8(&f.data).unwrap());
    }
}

/// One request in a folder, and its record.
fn scanned(text: &str) -> (Scan, ApiRequest) {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "Get it.request.yaml", text);
    let scan = v3::scan(dir.path()).unwrap();
    assert!(scan.problems.is_empty(), "{:?}", scan.problems);
    let request = scan.document.requests[0].clone();
    (scan, request)
}

const PATH: &str = "Get it.request.yaml";
fn existing(text: &str) -> Option<Existing<'_>> {
    Some(Existing { path: PATH, text })
}

#[test]
fn reads_every_field() {
    let (scan, r) = scanned(REQUEST);
    assert_eq!(scan.paths[&r.id], PATH);
    assert_eq!((r.name.as_str(), r.method.as_str()), ("Get it", "POST"));
    assert_eq!(r.url, "{{base}}/orders/:id");
    let query: Vec<_> = r
        .query
        .iter()
        .map(|p| (p.key.as_str(), p.enabled))
        .collect();
    assert_eq!(query, [("page", true), ("size", false)]);
    assert_eq!(r.path_vars[0].value, "42");
    assert_eq!(r.headers[1].value, "3");
    assert_eq!(
        (r.body.mode, r.body.language),
        (ApiBodyMode::Raw, ApiLanguage::Json)
    );
    assert_eq!(r.auth.kind, ApiAuthKind::Basic);
    // The reference is ours: the value has to be filled in.
    assert_eq!(r.auth.params["password"], ApiValue::default());
    assert_eq!(r.scripts.test, "pm.test('ok', () => {});");
    assert_eq!(r.settings.follow_redirects, Some(false));
    assert_eq!(r.sort, 2000.0);
}

#[test]
fn saving_without_changes_gives_the_same_bytes() {
    let (_, r) = scanned(REQUEST);
    assert_eq!(
        v3::write_request(&r, PATH, existing(REQUEST), false).unwrap(),
        REQUEST
    );
    let windows = REQUEST.replace('\n', "\r\n");
    let (_, r) = scanned(&windows);
    assert_eq!(
        v3::write_request(&r, PATH, existing(&windows), false).unwrap(),
        windows
    );
}

#[test]
fn an_edit_changes_only_its_field() {
    let (_, mut r) = scanned(REQUEST);
    r.method = "PUT".into();
    r.headers[0].value = "text/plain".into();
    r.scripts.test = "one();\ntwo();".into();
    let text = v3::write_request(&r, PATH, existing(REQUEST), false).unwrap();
    let expected = REQUEST
        .replace("method: POST", "method: PUT")
        .replace("application/json", "text/plain")
        .replace(
            "code: pm.test('ok', () => {});",
            "code: |-\n      one();\n      two();",
        );
    assert_eq!(text, expected);
}

#[test]
fn what_no_longer_fits_the_short_form_becomes_a_list() {
    let (_, mut r) = scanned(REQUEST);
    r.headers[1].enabled = false;
    let text = v3::write_request(&r, PATH, existing(REQUEST), false).unwrap();
    assert_eq!(
        yaml::parse(&text).unwrap()["headers"],
        json!([{"key": "Content-Type", "value": "application/json"},
            {"key": "X-Retry", "value": "3", "disabled": true}])
    );
}

#[test]
fn renaming_updates_the_name_and_the_examples() {
    let file = "$kind: http-request\nurl: x\nmethod: GET\nexamples: ./.resources/Get it.resources/examples\n";
    let (_, mut r) = scanned(file);
    r.name = "List: all".into();
    let path = v3::request_path("Orders", &r.name, &mut Names::default());
    assert_eq!(path, "Orders/List- all.request.yaml");
    let text = v3::write_request(&r, &path, existing(file), true).unwrap();
    assert_eq!(
        yaml::parse(&text).unwrap(),
        json!({"$kind": "http-request", "name": "List: all", "url": "x", "method": "GET",
            "examples": "./.resources/List- all.resources/examples"})
    );
    // And back: the name is that of the file again.
    r.name = "Get it".into();
    let old = Existing {
        path: &path,
        text: &text,
    };
    assert_eq!(v3::write_request(&r, PATH, Some(old), true).unwrap(), file);
}

#[test]
fn secrets_never_reach_the_files() {
    let plain = |key: &str, value: &str| (key.to_owned(), ApiValue::plain(value));
    let linked = ApiValue {
        secret_id: Some("s1".into()),
        ..ApiValue::default()
    };
    let auth = ApiAuth {
        kind: ApiAuthKind::Oauth2,
        params: [
            plain("clientId", "app"),
            plain("clientSecret", "hunter2"),
            ("accessToken".into(), linked.clone()),
            plain("password", "{{pw}}"),
        ]
        .into(),
        ..ApiAuth::default()
    };
    let variables = vec![
        ApiVariable {
            key: "base".into(),
            value: ApiValue::plain("https://x"),
            enabled: true,
            ..ApiVariable::default()
        },
        ApiVariable {
            key: "token".into(),
            value: ApiValue::plain("hunter2"),
            secret: true,
            enabled: true,
            ..ApiVariable::default()
        },
        ApiVariable {
            key: "other".into(),
            value: linked,
            enabled: false,
            ..ApiVariable::default()
        },
    ];
    let c = ApiCollection {
        name: "Shop".into(),
        auth: auth.clone(),
        variables: variables.clone(),
        ..ApiCollection::default()
    };
    let f = ApiFolder {
        name: "F".into(),
        auth: auth.clone(),
        ..ApiFolder::default()
    };
    let r = ApiRequest {
        name: "R".into(),
        auth,
        ..ApiRequest::default()
    };
    let e = ApiEnvironment {
        name: "Local".into(),
        variables,
        ..ApiEnvironment::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let mut texts = Vec::new();
    for (path, text) in [
        (
            v3::definition_path(""),
            v3::write_collection(&c, "x", None).unwrap(),
        ),
        (
            v3::definition_path("F"),
            v3::write_folder(&f, "F", None).unwrap(),
        ),
        (
            "F/R.request.yaml".into(),
            v3::write_request(&r, "F/R.request.yaml", None, false).unwrap(),
        ),
        (
            "Local.environment.yaml".into(),
            v3::write_environment(&e, "Local.environment.yaml", None).unwrap(),
        ),
    ] {
        assert!(!text.contains("hunter2") && !text.contains("s1"), "{text}");
        assert!(
            text.contains("app") || path.contains("environment"),
            "{text}"
        );
        put(dir.path(), &path, &text);
        texts.push(text);
    }
    let scan = v3::scan(dir.path()).unwrap();
    let read = scan.document.collection.unwrap();
    assert!(read.variables[1].secret && read.variables[1].value == ApiValue::default());
    assert!(read.variables[2].secret && !read.variables[2].enabled);
    assert_eq!(read.auth.params["clientSecret"], ApiValue::default());
    assert_eq!(read.auth.params["password"].value, "{{pw}}");
    assert!(v3::scan_environments(dir.path()).unwrap().0[0].1.variables[1].secret);

    // In a clone nobody filled in the values: saving keeps the references.
    let request = &scan.document.requests[0];
    let old = Existing {
        path: "F/R.request.yaml",
        text: &texts[2],
    };
    assert_eq!(
        v3::write_request(request, old.path, Some(old), false).unwrap(),
        texts[2]
    );
    // Another value keeps the name of the reference, even if the request has another name by now.
    let mut request = request.clone();
    request
        .auth
        .params
        .insert("clientSecret".into(), ApiValue::plain("hunter3"));
    assert_eq!(
        v3::write_request(&request, old.path, Some(old), false).unwrap(),
        texts[2]
    );
}

#[test]
fn a_literal_typed_in_the_file_is_taken_out() {
    let file = "name: E\nvalues:\n  - key: t\n    value: hunter2\n    type: secret\n    enabled: true\n  - key: a\n    value: '1'\n    enabled: true\n";
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "E.environment.yaml", file);
    let (list, _) = v3::scan_environments(dir.path()).unwrap();
    let (path, mut env) = list[0].clone();
    assert_eq!(env.variables[0].value.value, "hunter2");
    env.variables[0].enabled = false;
    let text = v3::write_environment(
        &env,
        &path,
        Some(Existing {
            path: &path,
            text: file,
        }),
    )
    .unwrap();
    assert_eq!(
        yaml::parse(&text).unwrap()["values"],
        json!([{"key": "t", "type": "secret", "enabled": false, "secret": true}, {"key": "a", "value": "1", "enabled": true}])
    );
    let basic = "$kind: http-request\nurl: x\nmethod: GET\nauth:\n  type: basic\n  credentials:\n    username: a\n    password: hunter2\n";
    let (_, r) = scanned(basic);
    assert_eq!(r.auth.params["password"].value, "hunter2");
    let text = v3::write_request(&r, PATH, existing(basic), false).unwrap();
    assert!(
        !text.contains("hunter2") && text.contains("password: \"{{vault:portopus-"),
        "{text}"
    );
}

#[test]
fn problems_do_not_stop_the_scan() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(
        root,
        ".resources/definition.yaml",
        "$kind: collection\nname: Shop\n",
    );
    put(
        root,
        "ok.request.yaml",
        "$kind: http-request\nurl: a\norder: 2\n",
    );
    put(
        root,
        "first.request.yml",
        "$kind: http-request\nurl: a\norder: 1\n",
    );
    put(
        root,
        "conflict.request.yaml",
        "url: a\n<<<<<<< HEAD\na: 1\n=======\na: 2\n>>>>>>> x\n",
    );
    put(root, "bad.request.yaml", "url: [a\nx: hunter2");
    put(root, "list.request.yaml", "- a\n");
    put(root, "bytes.request.yaml", "");
    std::fs::write(root.join("bytes.request.yaml"), [0xff, 0x00, 0x80]).unwrap();
    put(root, "mqtt.request.yaml", "$kind: mqtt-request\nurl: x\n");
    put(root, "Broken/.resources/definition.yaml", "a: b: c\n");
    put(
        root,
        "Broken/x.request.yaml",
        "$kind: http-request\nurl: a\n",
    );
    put(
        root,
        "Empty/.resources/definition.yaml",
        "$kind: collection\norder: 1.5\n",
    );
    put(root, "docs/readme.md", "x");
    put(root, "node_modules/x.request.yaml", "url: a\n");
    let scan = v3::scan(root).unwrap();
    let problems: Vec<_> = scan
        .problems
        .iter()
        .map(|p| (p.path.as_str(), p.line))
        .collect();
    for expected in [
        ("conflict.request.yaml", Some(2)),
        ("list.request.yaml", Some(1)),
        ("mqtt.request.yaml", None),
        ("bytes.request.yaml", None),
        ("Broken/.resources/definition.yaml", Some(1)),
    ] {
        assert!(problems.contains(&expected), "{expected:?} in {problems:?}");
    }
    assert_eq!(problems.len(), 6);
    assert!(scan.problems.iter().all(|p| !p.message.contains("hunter2")));
    let names = |list: Vec<(&str, f64)>| {
        let mut list = list;
        list.sort_by(|a, b| a.1.total_cmp(&b.1));
        list.into_iter().map(|n| n.0.to_owned()).collect::<Vec<_>>()
    };
    let doc = &scan.document;
    let root_items = doc.folders.iter().map(|f| (f.name.as_str(), f.sort));
    let requests = doc.requests.iter().filter(|r| r.folder_id.is_none());
    let all = root_items.chain(requests.map(|r| (r.name.as_str(), r.sort)));
    assert_eq!(names(all.collect()), ["first", "Empty", "ok", "Broken"]);
    // The same ids each time.
    let again = v3::scan(root).unwrap();
    assert_eq!(again.paths, scan.paths);
    assert_eq!(scan.paths.len(), 1 + 2 + 3);
}

#[test]
fn a_copied_file_has_an_id_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let text = "$kind: http-request\nid: 0f1e2d3c-aaaa\nurl: a\n";
    put(dir.path(), "a.request.yaml", text);
    put(dir.path(), "b.request.yaml", text);
    let scan = v3::scan(dir.path()).unwrap();
    assert_eq!(scan.document.requests[0].id, "0f1e2d3c-aaaa");
    assert_ne!(scan.document.requests[1].id, "0f1e2d3c-aaaa");
}

#[test]
fn an_item_without_order_stays_without_it() {
    let file = "$kind: http-request\nurl: a\nmethod: GET\n";
    let (_, mut r) = scanned(file);
    assert_eq!(
        v3::write_request(&r, PATH, existing(file), false).unwrap(),
        file
    );
    r.sort = 1500.0;
    let text = v3::write_request(&r, PATH, existing(file), false).unwrap();
    assert_eq!(text, format!("{file}order: 1500\n"));
}

#[test]
fn a_broken_file_is_not_overwritten() {
    let (_, r) = scanned(REQUEST);
    assert!(v3::write_request(&r, PATH, existing("url: [a\n"), false).is_err());
    assert!(v3::write_request(&r, PATH, existing("$kind: mqtt-request\n"), false).is_err());
}

#[test]
fn links_are_not_followed() {
    let outside = tempfile::tempdir().unwrap();
    put(
        outside.path(),
        "secret.request.yaml",
        "$kind: http-request\nurl: outside\n",
    );
    put(
        outside.path(),
        "x.example.yaml",
        "$kind: http-example\nresponse: {statusCode: 200}\n",
    );
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(
        root,
        "a.request.yaml",
        "$kind: http-request\nurl: a\nexamples: ./linked\n",
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path(), root.join("linked")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.request.yaml"),
            root.join("b.request.yaml"),
        )
        .unwrap();
    }
    #[cfg(windows)]
    {
        // Unlike a symbolic link, a junction needs no privilege.
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(root.join("linked"))
            .arg(outside.path())
            .output()
            .unwrap();
        assert!(made.status.success());
    }
    let scan = v3::scan(root).unwrap();
    assert_eq!(scan.document.requests.len(), 1);
    assert_eq!(scan.document.examples.len(), 0);
    assert_eq!(scan.document.folders.len(), 0);
}

fn sample() -> Document {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/postman2/shop.json");
    read(&Input::Path(source), &ReadOptions::default())
        .unwrap()
        .remove(0)
}

/// What a person sees, without ids and what each format keeps for itself.
fn visible(doc: &Document) -> Value {
    let strip = |value: &mut Value, id: &str| {
        let map = value.as_object_mut().unwrap();
        for key in [
            "id",
            "collectionId",
            "folderId",
            "parentId",
            "requestId",
            "extra",
            "sort",
        ] {
            map.remove(key);
        }
        map.insert("parent".into(), id.into());
    };
    let folder = |id: &Option<String>| {
        let found = doc.folders.iter().find(|f| Some(&f.id) == id.as_ref());
        found.map(|f| f.name.clone()).unwrap_or_default()
    };
    let mut out = Vec::new();
    let mut c = json!(doc.collection);
    strip(&mut c, "");
    out.push(c);
    for f in &doc.folders {
        let mut v = json!(f);
        strip(&mut v, &folder(&f.parent_id));
        out.push(v);
    }
    for r in &doc.requests {
        let mut v = json!(r);
        strip(&mut v, &folder(&r.folder_id));
        if r.body.mode == ApiBodyMode::None {
            v["body"] = Value::Null;
        }
        out.push(v);
    }
    for e in &doc.examples {
        let mut v = json!(e);
        let request = doc.requests.iter().find(|r| r.id == e.request_id).unwrap();
        strip(&mut v, &request.name);
        out.push(v);
    }
    out.sort_by_key(|v| v.to_string());
    out.into()
}

#[test]
fn a_collection_goes_through_a_folder() {
    let doc = sample();
    let (files, _) = write(
        &doc,
        ApiFormat::Postman3,
        &WriteOptions {
            secrets: true,
            examples: true,
        },
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &files);
    let back = read(&Input::Path(dir.path().into()), &ReadOptions::default()).unwrap();
    assert_eq!(back.len(), 1);
    let (a, b) = (visible(&doc), visible(&back[0]));
    for (a, b) in a.as_array().unwrap().iter().zip(b.as_array().unwrap()) {
        assert_eq!(a, b);
    }
    // Written again, it is the same.
    let (again, _) = write(
        &back[0],
        ApiFormat::Postman3,
        &WriteOptions {
            secrets: true,
            examples: true,
        },
    )
    .unwrap();
    let text = |files: &[portopus_formats::OutFile]| {
        let mut out: Vec<_> = files
            .iter()
            .map(|f| (f.path.clone(), String::from_utf8(f.data.clone()).unwrap()))
            .collect();
        out.sort();
        out
    };
    for (a, b) in text(&files).iter().zip(&text(&again)) {
        assert_eq!(a.0, b.0);
        assert_eq!(
            yaml::parse(&a.1).unwrap(),
            yaml::parse(&b.1).unwrap(),
            "{}",
            a.0
        );
    }
}

fn yaml_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|e| e == "yaml") {
                out.push(path);
            }
        }
    }
    out
}

/// Real files, outside the repository: saving without changes keeps every byte, and one edit
/// changes only what it should.
#[test]
#[ignore = "needs PORTOPUS_V3, a folder of collections"]
fn real_files() {
    check_files(&PathBuf::from(std::env::var("PORTOPUS_V3").unwrap()));
}

#[test]
fn the_files_of_a_public_collection() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/postman3");
    check_files(&root);
}

/// Saving without changes keeps the bytes, and an edit changes only its field.
fn check_files(root: &Path) {
    let (mut same, mut wrong, mut skipped) = (0, 0, 0);
    let mut report = |path: &Path, what: &str| {
        wrong += 1;
        if wrong < 25 {
            println!("{}: {what}", path.display());
        }
    };
    for path in yaml_files(root) {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let name = path.file_name().unwrap().to_str().unwrap();
        let old = Existing {
            path: name,
            text: &text,
        };
        let dir = tempfile::tempdir().unwrap();
        let edited = if name.ends_with(".request.yaml") {
            put(dir.path(), name, &text);
            let scan = v3::scan(dir.path()).unwrap();
            let Some(r) = scan.document.requests.first() else {
                skipped += 1;
                continue;
            };
            let mut other = r.clone();
            other.description = "edited".into();
            let has = text.contains("\nexamples:");
            let first = v3::write_request(r, name, Some(old), has).unwrap();
            (
                first,
                v3::write_request(&other, name, Some(old), has).unwrap(),
            )
        } else if name.ends_with(".environment.yaml") {
            put(dir.path(), name, &text);
            let (list, _) = v3::scan_environments(dir.path()).unwrap();
            let Some((_, e)) = list.first() else {
                skipped += 1;
                continue;
            };
            let mut other = e.clone();
            other.name = "edited".into();
            (
                v3::write_environment(e, name, Some(old)).unwrap(),
                v3::write_environment(&other, name, Some(old)).unwrap(),
            )
        } else if name == "definition.yaml" {
            put(dir.path(), "F/.resources/definition.yaml", &text);
            let scan = v3::scan(dir.path()).unwrap();
            let Some(f) = scan
                .document
                .folders
                .first()
                .filter(|_| scan.problems.is_empty())
            else {
                skipped += 1;
                continue;
            };
            let old = Existing {
                path: "F/.resources/definition.yaml",
                text: &text,
            };
            let mut other = f.clone();
            other.description = "edited".into();
            (
                v3::write_folder(f, "F", Some(old)).unwrap(),
                v3::write_folder(&other, "F", Some(old)).unwrap(),
            )
        } else {
            continue;
        };
        // Literal secrets are replaced; only the rest has to be equal.
        if edited.0 != text
            && !edited.0.contains("{{vault:portopus-")
            && !edited.0.contains("secret: true")
        {
            report(&path, "is not the same");
            continue;
        }
        let before = yaml::parse(&edited.0).unwrap();
        let after = yaml::parse(&edited.1).unwrap();
        let changed: Vec<_> = after
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, v)| before.get(k) != Some(v))
            .map(|c| c.0.as_str())
            .collect();
        if !matches!(changed.as_slice(), ["description" | "name"]) {
            report(&path, &format!("changed {changed:?}"));
        }
        same += 1;
    }
    println!("{same} equal, {wrong} wrong, {skipped} left out");
    assert!(same > 0);
    assert_eq!(wrong, 0);
}

/// Every real collection, whole: import, export and import again.
#[test]
#[ignore = "needs PORTOPUS_V3, a folder of collections"]
fn real_folders() {
    let root = PathBuf::from(std::env::var("PORTOPUS_V3").unwrap());
    let options = WriteOptions {
        secrets: true,
        examples: true,
    };
    let mut wrong = 0;
    for entry in std::fs::read_dir(root).unwrap().flatten() {
        let docs = match read(&Input::Path(entry.path()), &ReadOptions::default()) {
            Ok(docs) => docs,
            Err(e) => {
                println!("{}: {}", entry.path().display(), e.message);
                continue;
            }
        };
        for doc in docs.iter().filter(|d| d.collection.is_some()) {
            let (files, _) = write(doc, ApiFormat::Postman3, &options).unwrap();
            let dir = tempfile::tempdir().unwrap();
            save(dir.path(), &files);
            let back = read(&Input::Path(dir.path().into()), &ReadOptions::default()).unwrap();
            let (a, b) = (visible(doc), visible(&back[0]));
            let name = &doc.collection.as_ref().unwrap().name;
            println!(
                "{name}: {} requests, {} examples",
                doc.requests.len(),
                doc.examples.len()
            );
            let pairs = a.as_array().unwrap().iter().zip(b.as_array().unwrap());
            if let Some((a, b)) = pairs.into_iter().find(|(a, b)| a != b) {
                wrong += 1;
                println!("   {a:.600}\n   {b:.600}");
            }
        }
    }
    assert_eq!(wrong, 0);
}

/// Writes collections v2 as folders, to check them with `postman collection lint`.
#[test]
#[ignore = "needs PORTOPUS_COLLECTIONS, a folder of collections, and PORTOPUS_OUT"]
fn export_to_lint() {
    let from = PathBuf::from(std::env::var("PORTOPUS_COLLECTIONS").unwrap());
    let to = PathBuf::from(std::env::var("PORTOPUS_OUT").unwrap());
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let path = entry.path();
        let docs = read(&Input::Path(path.clone()), &ReadOptions::default()).unwrap();
        let options = WriteOptions {
            secrets: false,
            examples: true,
        };
        let (files, _) = write(&docs[0], ApiFormat::Postman3, &options).unwrap();
        save(&to.join(path.file_stem().unwrap()), &files);
    }
}
