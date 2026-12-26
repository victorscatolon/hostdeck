#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::api::*;
use portopus_formats::curl::{parse, parse_with_notes};
use portopus_formats::{Input, ReadOptions, read};

fn curl(text: &str) -> ApiRequest {
    parse(text)
        .expect("is cURL")
        .unwrap_or_else(|e| panic!("{text}: {}", e.message))
}
fn codes(text: &str) -> Vec<(ApiNoteCode, String)> {
    let notes = parse_with_notes(text).unwrap().unwrap().1;
    notes.into_iter().map(|n| (n.code, n.detail)).collect()
}
fn pairs(list: &[ApiParam]) -> Vec<(&str, &str)> {
    list.iter()
        .map(|p| (p.key.as_str(), p.value.as_str()))
        .collect()
}
fn param<'a>(r: &'a ApiRequest, key: &str) -> &'a str {
    &r.auth.params[key].value
}

#[test]
fn other_text_is_not_curl() {
    for text in [
        "",
        "curl",
        "https://x",
        "curly x",
        "echo curl x",
        "GET /",
        "currently -x",
    ] {
        assert!(parse(text).is_none(), "{text}");
    }
    for text in [
        "curl x",
        "  $ curl x",
        "/usr/bin/curl x",
        "curl.exe x",
        "PS C:\\Users\\a> curl.exe x",
        "CURL x",
        "curl\\\n x",
    ] {
        let given = text.replace("curl\\\n", "curl \\\n");
        assert_eq!(curl(&given).url, "http://x", "{text}");
    }
}

#[test]
fn as_chrome_copies_it() {
    let r = curl(
        r#"curl 'https://api.example.com/v1/orders?page=1&q=a%20b' \
  -H 'accept: application/json, text/plain, */*' \
  -H 'authorization: Bearer abc.def' \
  -b 'sid=1; theme=dark' \
  -H 'content-type: application/json' \
  --data-raw $'{"note":"it\'s \u0021 ok\\n"}' \
  --compressed --insecure"#,
    );
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("POST", "https://api.example.com/v1/orders")
    );
    assert_eq!(pairs(&r.query), [("page", "1"), ("q", "a%20b")]);
    assert_eq!(
        pairs(&r.headers),
        [
            ("accept", "application/json, text/plain, */*"),
            ("content-type", "application/json"),
            ("Cookie", "sid=1; theme=dark")
        ]
    );
    assert_eq!(
        (r.auth.kind, param(&r, "token")),
        (ApiAuthKind::Bearer, "abc.def")
    );
    assert_eq!(
        (r.body.mode, r.body.language),
        (ApiBodyMode::Raw, ApiLanguage::Json)
    );
    assert_eq!(r.body.raw, r#"{"note":"it's ! ok\n"}"#);
    assert_eq!(r.name, "api.example.com/v1/orders");
}

#[test]
fn as_chrome_copies_it_for_windows() {
    let r = curl(
        "curl ^\"https://x.example/a?b=1^&c=2^\" ^\r\n  -X ^\"PUT^\" ^\r\n  -H ^\"content-type: application/json^\" ^\r\n  --data-raw ^\"^{^\\^\"a^\\^\":1^}^\"",
    );
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("PUT", "https://x.example/a")
    );
    assert_eq!(pairs(&r.query), [("b", "1"), ("c", "2")]);
    assert_eq!(r.body.raw, "{\"a\":1}");
}

#[test]
fn a_form_sent_by_a_browser() {
    let r = curl(
        "curl 'https://x/up' -H 'content-type: multipart/form-data; boundary=----WebKitFormBoundaryA1' --data-raw $'------WebKitFormBoundaryA1\\r\\nContent-Disposition: form-data; name=\"title\"\\r\\n\\r\\none\\r\\ntwo\\r\\n------WebKitFormBoundaryA1\\r\\nContent-Disposition: form-data; name=\"f\"; filename=\"a.png\"\\r\\nContent-Type: image/png\\r\\n\\r\\n\\r\\n------WebKitFormBoundaryA1--\\r\\n'",
    );
    assert_eq!(r.body.mode, ApiBodyMode::FormData);
    assert_eq!(
        (r.body.form[0].key.as_str(), r.body.form[0].value.as_str()),
        ("title", "one\ntwo")
    );
    assert!(r.body.form[1].file && r.body.form[1].content_type.as_deref() == Some("image/png"));
    assert!(r.headers.is_empty());
}

#[test]
fn methods() {
    for (text, method) in [
        ("curl x", "GET"),
        ("curl -I x", "HEAD"),
        ("curl -d a=1 x", "POST"),
        ("curl -F a=1 x", "POST"),
        ("curl -T f x", "PUT"),
        ("curl -G -d a=1 x", "GET"),
        ("curl -XDELETE x", "DELETE"),
        ("curl -sSLX PATCH x -d a=1", "PATCH"),
        ("curl --request QUERY x", "QUERY"),
        ("curl --json '{}' x", "POST"),
    ] {
        assert_eq!(curl(text).method, method, "{text}");
    }
}

#[test]
fn data() {
    let r = curl("curl x -d 'a=1&b=x%26y+z' --data-urlencode 'c=ç &' --data-raw @d=1");
    assert_eq!(r.body.mode, ApiBodyMode::UrlEncoded);
    assert_eq!(
        pairs(&r.body.url_encoded),
        [("a", "1"), ("b", "x&y z"), ("c", "ç &"), ("@d", "1")]
    );
    // Not a form, but sent as one: the header says what cURL would say.
    let r = curl("curl x -d '{\"a\": 1}'");
    assert_eq!(
        (r.body.mode, r.body.raw.as_str()),
        (ApiBodyMode::Raw, "{\"a\": 1}")
    );
    assert_eq!(
        pairs(&r.headers),
        [("Content-Type", "application/x-www-form-urlencoded")]
    );
    let r = curl("curl x --json '{\"a\":' --json '1}'");
    assert_eq!(r.body.raw, "{\"a\":1}");
    assert_eq!(
        pairs(&r.headers),
        [
            ("Content-Type", "application/json"),
            ("Accept", "application/json")
        ]
    );
    let r = curl("curl -G x?z=0 -d a=1 --data-urlencode 'b=1 2' --url-query c=3");
    assert_eq!(
        pairs(&r.query),
        [("z", "0"), ("a", "1"), ("b", "1%202"), ("c", "3")]
    );
    assert_eq!(r.body.mode, ApiBodyMode::None);
    let r = curl("curl x -H 'Content-Type: application/json' -d @- <<EOF\n{\n  \"a\": 1\n}\nEOF\n");
    assert_eq!(r.body.raw, "{  \"a\": 1}");
}

#[test]
fn local_files_have_to_be_chosen_again() {
    for text in [
        "curl x -d @/etc/passwd",
        "curl x --data-binary @a",
        "curl x -T /etc/passwd",
        "curl x --json @a",
        "curl x --data-urlencode n@a",
    ] {
        let r = curl(text);
        assert_eq!(
            (r.body.mode, r.body.file_path),
            (ApiBodyMode::File, None),
            "{text}"
        );
        assert_eq!(codes(text), [(ApiNoteCode::LocalFile, "body".into())]);
    }
}

#[test]
fn forms() {
    let text = "curl x -F 'a=1;2' -F 'b=@/etc/passwd;type=image/png;filename=x.png' -F 'c={\"k\":1};type=application/json' -F 'd=\"x;type=y\"' --form-string 'e=@no;type=z' -F 'f=\"a \\\"q\\\"\"'";
    let r = curl(text);
    let fields: Vec<_> = r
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
        fields,
        [
            ("a", "1;2", false, None),
            ("b", "", true, Some("image/png")),
            ("c", "{\"k\":1}", false, Some("application/json")),
            ("d", "x;type=y", false, None),
            ("e", "@no;type=z", false, None),
            ("f", "a \"q\"", false, None),
        ]
    );
    assert!(r.body.form.iter().all(|f| f.files.is_empty()));
}

#[test]
fn authentication() {
    let r = curl("curl -u ana:p:w x");
    assert_eq!(
        (r.auth.kind, param(&r, "username"), param(&r, "password")),
        (ApiAuthKind::Basic, "ana", "p:w")
    );
    assert_eq!(
        curl("curl --digest -u a:b x").auth.kind,
        ApiAuthKind::Digest
    );
    assert_eq!(
        curl("curl --ntlm --user a:b x").auth.kind,
        ApiAuthKind::Ntlm
    );
    let r = curl("curl https://ana:p%40@x.example/a@b");
    assert_eq!(
        (r.url.as_str(), param(&r, "password")),
        ("https://x.example/a@b", "p@")
    );
    let r = curl("curl x --aws-sigv4 aws:amz:us-east-1:s3 --user \"$KEY:$SECRET\"");
    assert_eq!(r.auth.kind, ApiAuthKind::AwsV4);
    let params: Vec<_> = r
        .auth
        .params
        .iter()
        .map(|(k, v)| (k.as_str(), v.value.as_str()))
        .collect();
    assert_eq!(
        params,
        [
            ("accessKey", "{{KEY}}"),
            ("region", "us-east-1"),
            ("secretKey", "{{SECRET}}"),
            ("service", "s3")
        ]
    );
    // Not that of the collection.
    assert_eq!(curl("curl x").auth.kind, ApiAuthKind::None);
}

#[test]
fn the_rest_is_noted_or_ignored() {
    let r = curl(
        "curl -L --max-redirs 3 -m 2.5 --http1.1 -A ua -e 'http://r;auto' -r 0-9 -s -o out -w '%{http_code}' -kv --retry 3 x",
    );
    assert_eq!(r.settings.follow_redirects, Some(true));
    assert_eq!(
        (r.settings.max_redirects, r.settings.timeout_ms),
        (Some(3), Some(2500))
    );
    assert_eq!(r.settings.http_version, Some(ApiHttpVersion::Http1));
    assert_eq!(
        pairs(&r.headers),
        [
            ("User-Agent", "ua"),
            ("Referer", "http://r"),
            ("Range", "bytes=0-9")
        ]
    );
    use ApiNoteCode::*;
    assert_eq!(codes("curl -k x"), [(TlsCheckOff, "--insecure".into())]);
    assert_eq!(
        codes("curl -x http://u:hunter2@p x"),
        [(UnsupportedField, "--proxy".into())]
    );
    assert_eq!(
        codes("curl --made-up x"),
        [(UnsupportedField, "--made-up".into())]
    );
    assert_eq!(
        codes("curl x -H 'X-Api-Key: 1234567890'"),
        [(SecretInPlainField, "X-Api-Key".into())]
    );
    assert_eq!(
        codes("curl x --next y"),
        [(UnsupportedRequest, "--next".into())]
    );
    assert_eq!(codes("curl -sS --compressed x"), []);
}

#[test]
fn errors() {
    for text in ["curl -H", "curl -v", "curl 'x", "curl -d"] {
        assert!(parse(text).unwrap().is_err(), "{text}");
    }
}

#[test]
fn several_commands_make_a_collection() {
    let text = "curl 'https://a/1' \\\n  -H 'a: b' ;\ncurl 'https://a/2' --data-raw 'x=1' &\ncurl https://a/3";
    let input = Input::Text {
        name: String::new(),
        text: text.into(),
    };
    let doc = read(&input, &ReadOptions::default()).unwrap().remove(0);
    let list: Vec<_> = doc
        .requests
        .iter()
        .map(|r| (r.method.as_str(), r.url.as_str()))
        .collect();
    assert_eq!(
        list,
        [
            ("GET", "https://a/1"),
            ("POST", "https://a/2"),
            ("GET", "https://a/3")
        ]
    );
    assert_eq!(doc.format, ApiFormat::Curl);
}
