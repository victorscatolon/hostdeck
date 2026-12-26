#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::api::*;
use portopus_formats::{Document, Input, ReadOptions, WriteOptions, read, write};
use serde_json::Value;
use std::path::PathBuf;

fn open(name: &str) -> Document {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/har")
        .join(name);
    let mut all = read(&Input::Path(path), &ReadOptions::default()).unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}
fn rows(rows: &[ApiParam]) -> Vec<String> {
    let row = |p: &ApiParam| format!("{}={}", p.key, p.value);
    rows.iter().map(row).collect()
}
fn options(secrets: bool) -> WriteOptions {
    WriteOptions {
        secrets,
        examples: true,
    }
}
fn noted(notes: &[ApiConversionNote], code: ApiNoteCode, detail: &str) -> bool {
    notes.iter().any(|n| n.code == code && n.detail == detail)
}

#[test]
fn recorded_by_a_browser() {
    let d = open("shop.har");
    let c = d.collection.as_ref().unwrap();
    assert_eq!(
        (d.format, c.name.as_str(), c.description.as_str()),
        (ApiFormat::Har, "shop", "Recorded")
    );
    // By page, and by server where there is none.
    let folders: Vec<&str> = d.folders.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(folders, ["Orders", "cdn.example:8443"]);
    let of = |i: usize| {
        d.requests
            .iter()
            .filter(|r| r.folder_id.as_ref() == Some(&d.folders[i].id))
            .count()
    };
    assert_eq!((of(0), of(1)), (3, 4));

    let r = &d.requests[0];
    assert_eq!(
        (r.name.as_str(), r.method.as_str(), r.url.as_str()),
        ("GET /orders", "GET", "https://shop.example/orders")
    );
    assert_eq!(rows(&r.query), ["page=2", "q=a%20b"]);
    assert_eq!(
        rows(&r.headers),
        [
            "Accept=application/json",
            "Authorization=Bearer abcdef123456"
        ]
    );
    let e = &d.examples[0];
    assert_eq!(
        (e.name.as_str(), e.status, e.body.as_str(), e.language),
        ("200 OK", 200, "{\"ok\":true}", ApiLanguage::Json)
    );
    assert_eq!(e.request_id, r.id);
    assert_eq!(rows(&e.headers), ["content-type=application/json"]);

    let r = &d.requests[1];
    assert_eq!(r.body.mode, ApiBodyMode::UrlEncoded);
    assert_eq!(rows(&r.body.url_encoded), ["user=ana maria", "note=1&2"]);
    assert_eq!(d.examples[1].status_text, "Moved");

    let r = &d.requests[2];
    assert_eq!(r.body.mode, ApiBodyMode::FormData);
    assert!(r.headers.is_empty(), "the boundary recorded is not reused");
    let form: Vec<_> = r
        .body
        .form
        .iter()
        .map(|f| {
            (
                f.key.as_str(),
                f.value.as_str(),
                f.file,
                f.content_type.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        form,
        [
            ("title", "My photo", false, None),
            ("photo", "", true, Some("image/png"))
        ]
    );

    // Binary, so only the answer without content is kept.
    assert_eq!(
        (d.examples[3].status, d.examples[3].body.as_str()),
        (200, "")
    );
    assert_eq!(d.requests[5].kind, ApiRequestKind::WebSocket);
    assert!(d.examples.iter().all(|e| e.request_id != d.requests[5].id));
    let r = &d.requests[6];
    assert_eq!(
        (r.body.raw.as_str(), r.body.language),
        ("{\"a\":1}", ApiLanguage::Json)
    );
    assert_eq!(rows(&r.headers), ["Content-Type=application/vnd.shop+json"]);

    assert!(noted(
        &d.notes,
        ApiNoteCode::UnsupportedRequest,
        "2 static files (images, fonts, styles, scripts)"
    ));
    assert!(noted(&d.notes, ApiNoteCode::LocalFile, "photo"));
    assert!(noted(
        &d.notes,
        ApiNoteCode::SecretInPlainField,
        "Authorization"
    ));
    assert!(noted(&d.notes, ApiNoteCode::UnsupportedBody, "image/png"));
}

#[test]
fn public_files() {
    let d = open("har-fulfill.har");
    assert_eq!(d.folders[0].name, "Hey");
    assert_eq!((d.requests.len(), d.examples.len()), (5, 5));
    assert_eq!(
        (d.examples[3].status, d.examples[3].name.as_str()),
        (301, "301 Moved Permanently")
    );
    assert!(d.examples[1].body.contains("background"));
    assert_eq!(open("har-redirect.har").requests.len(), 3);
}

/// What the specification says every file has.
fn valid(file: &Value) {
    let log = &file["log"];
    assert_eq!(log["version"], "1.2");
    assert!(log["creator"]["name"].is_string() && log["creator"]["version"].is_string());
    let pages: Vec<&str> = log["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            assert!(p["startedDateTime"].is_string() && p["pageTimings"].is_object());
            p["id"].as_str().unwrap()
        })
        .collect();
    for e in log["entries"].as_array().unwrap() {
        if let Some(p) = e.get("pageref") {
            assert!(pages.contains(&p.as_str().unwrap()));
        }
        let date = e["startedDateTime"].as_str().unwrap();
        assert!(
            date.len() == 24 && date.starts_with("20") && date.ends_with('Z'),
            "{date}"
        );
        assert!(e["time"].is_number() && e["cache"].is_object());
        for k in ["send", "wait", "receive"] {
            assert!(e["timings"][k].is_number());
        }
        for (part, texts) in [
            ("request", vec!["method", "url", "httpVersion"]),
            ("response", vec!["statusText", "httpVersion", "redirectURL"]),
        ] {
            for k in texts {
                assert!(e[part][k].is_string(), "{part}.{k}");
            }
            for k in ["cookies", "headers"] {
                assert!(e[part][k].is_array(), "{part}.{k}");
            }
            for k in ["headersSize", "bodySize"] {
                assert!(e[part][k].is_number(), "{part}.{k}");
            }
        }
        assert!(e["request"]["queryString"].is_array());
        assert!(e["response"]["status"].is_number());
        assert!(e["response"]["content"]["mimeType"].is_string());
        if let Some(p) = e["request"].get("postData") {
            assert!(p["mimeType"].is_string());
        }
    }
}

#[test]
fn round_trip() {
    for name in ["shop.har", "har-fulfill.har", "har-redirect.har"] {
        let d = open(name);
        let (files, _) = write(&d, ApiFormat::Har, &options(true)).unwrap();
        assert_eq!(files.len(), 1);
        let text = String::from_utf8(files[0].data.clone()).unwrap();
        valid(&serde_json::from_str(&text).unwrap());
        let input = Input::Text {
            name: files[0].path.clone(),
            text,
        };
        let again = read(&input, &ReadOptions::default()).unwrap().remove(0);
        assert_eq!(again.requests.len(), d.requests.len(), "{name}");
        for (a, b) in d.requests.iter().zip(&again.requests) {
            let folder = |d: &Document, r: &ApiRequest| {
                let f = d
                    .folders
                    .iter()
                    .find(|f| Some(&f.id) == r.folder_id.as_ref());
                f.unwrap().name.clone()
            };
            assert_eq!(folder(&d, a), folder(&again, b));
            assert_eq!(
                (&a.name, &a.method, &a.url, rows(&a.query)),
                (&b.name, &b.method, &b.url, rows(&b.query))
            );
            assert_eq!(a.body.mode, b.body.mode);
            assert_eq!(a.body.raw, b.body.raw);
            assert_eq!(rows(&a.body.url_encoded), rows(&b.body.url_encoded));
            assert_eq!(a.body.form, b.body.form);
        }
        let answers = |d: &Document| -> Vec<(u16, String, String)> {
            let one = |e: &ApiExample| (e.status, e.status_text.clone(), e.body.clone());
            d.examples.iter().map(one).collect()
        };
        assert_eq!(answers(&d), answers(&again));
    }
}

#[test]
fn what_is_sent_is_what_goes_out() {
    let auth = |kind, params: &[(&str, &str)]| ApiAuth {
        kind,
        params: params
            .iter()
            .map(|(k, v)| (k.to_string(), ApiValue::plain(*v)))
            .collect(),
        ..ApiAuth::default()
    };
    let variable = |k: &str, v: &str, secret| ApiVariable {
        key: k.into(),
        value: ApiValue::plain(v),
        secret,
        enabled: true,
        ..ApiVariable::default()
    };
    let request = |id: &str, url: &str| ApiRequest {
        id: id.into(),
        name: id.into(),
        url: url.into(),
        ..ApiRequest::default()
    };
    let d = Document {
        collection: Some(ApiCollection {
            name: "A/B".into(),
            variables: vec![
                variable("host", "https://a.example", false),
                variable("key", "hidden-value", true),
            ],
            auth: auth(
                ApiAuthKind::Basic,
                &[("username", "ana"), ("password", "pa:ss")],
            ),
            ..ApiCollection::default()
        }),
        requests: vec![
            ApiRequest {
                path_vars: vec![ApiParam {
                    key: "id".into(),
                    value: "7".into(),
                    enabled: true,
                    ..ApiParam::default()
                }],
                ..request("one", "{{host}}/x/:id")
            },
            ApiRequest {
                auth: auth(
                    ApiAuthKind::ApiKey,
                    &[("key", "k"), ("value", "{{key}}"), ("in", "query")],
                ),
                sort: 1.0,
                ..request("two", "{{host}}/y")
            },
            ApiRequest {
                auth: auth(ApiAuthKind::Hawk, &[("authId", "x")]),
                sort: 2.0,
                ..request("three", "{{host}}/z")
            },
        ],
        ..Document::default()
    };
    let (files, notes) = write(&d, ApiFormat::Har, &options(true)).unwrap();
    assert_eq!(files[0].path, "A-B.har");
    let v: Value = serde_json::from_slice(&files[0].data).unwrap();
    valid(&v);
    let sent = |i: usize| &v["log"]["entries"][i]["request"];
    assert_eq!(sent(0)["url"], "https://a.example/x/7");
    // `ana:pa:ss`
    assert_eq!(sent(0)["headers"][0]["value"], "Basic YW5hOnBhOnNz");
    assert_eq!(sent(1)["url"], "https://a.example/y?k={{key}}");
    assert!(noted(&notes, ApiNoteCode::UnsupportedAuth, "hawk"));

    let (files, notes) = write(&d, ApiFormat::Har, &options(false)).unwrap();
    let text = String::from_utf8(files[0].data.clone()).unwrap();
    assert!(!text.contains("YW5h") && !text.contains("hidden-value"));
    assert!(noted(&notes, ApiNoteCode::SecretLeftOut, "authorization"));
}
