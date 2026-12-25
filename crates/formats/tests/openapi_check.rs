#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use hostdeck_formats::schema_check::check;

fn problems(spec: &str, op: &str, status: u16, media: &str, body: &str) -> Vec<String> {
    let text = std::fs::read_to_string(format!(
        "{}/tests/openapi/{spec}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    check(&text, op, status, media, body)
        .unwrap()
        .into_iter()
        .map(|p| format!("{}: {}", p.pointer, p.message))
        .collect()
}

#[test]
fn responses_of_3_0() {
    let ok = |b: &str| {
        problems(
            "shop.yaml",
            "GET /orders",
            200,
            "application/json; charset=utf-8",
            b,
        )
    };
    assert_eq!(
        ok(
            r#"[{"id": 1, "total": 0.5, "note": null, "customer": {"orders": [{"id": 2, "total": 1}]}}]"#
        ),
        [""; 0]
    );
    let bad = ok(
        r#"[{"id": "1", "total": 0, "created": "yesterday", "customer": {"orders": [{"total": 1}]}}]"#,
    );
    assert_eq!(bad.len(), 4, "{bad:#?}");
    assert!(bad.iter().any(|p| p.starts_with("/0/id: ")));
    assert!(
        bad.iter().any(|p| p.starts_with("/0/total: ")),
        "exclusiveMinimum of 3.0"
    );
    assert!(bad.iter().any(|p| p.starts_with("/0/created: ")));
    assert!(
        bad.iter().any(|p| p.starts_with("/0/customer/orders/0: ")),
        "recursive"
    );
    assert_eq!(ok("[").len(), 1);
    assert_eq!(
        problems("shop.yaml", "GET /orders", 200, "text/csv", "a").len(),
        1
    );
}

#[test]
fn which_response() {
    // "4XX", then "default".
    let title = r#"{"title": 1}"#;
    for status in [404, 503] {
        let p = problems(
            "shop.yaml",
            "GET /orders",
            status,
            "application/problem+json",
            title,
        );
        assert!(p[0].starts_with("/title: "), "{p:?}");
    }
    assert_eq!(
        problems("shop.yaml", "POST /orders", 500, "application/json", "{}").len(),
        1
    );
    assert!(problems("shop.yaml", "POST /orders", 204, "", "").is_empty());
    assert!(
        check(
            "{\"openapi\":\"3.0.0\",\"paths\":{}}",
            "GET /x",
            200,
            "",
            ""
        )
        .is_err()
    );
}

#[test]
fn swagger_and_3_1() {
    let pet = |b: &str| {
        problems(
            "swagger-petstore-expanded.yaml",
            "GET /pets/{id}",
            200,
            "application/json",
            b,
        )
        .len()
    };
    assert_eq!(
        (pet(r#"{"id": 1, "name": "x"}"#), pet(r#"{"id": 1}"#)),
        (0, 1)
    );
    let text = r##"{"openapi":"3.1.0","paths":{"/a":{"get":{"responses":{"200":{"content":{"application/json":{"schema":
      {"type":["object","null"],"required":["w","r"],"properties":{"w":{"type":"string","writeOnly":true},"r":{"$ref":"#lim","maximum":5}}}}}}}}}},
      "components":{"schemas":{"L":{"$anchor":"lim","exclusiveMinimum":0}}}}"##;
    let n = |b: &str| {
        check(text, "GET /a", 200, "application/json", b)
            .unwrap()
            .len()
    };
    assert_eq!(
        [
            n("null"),
            n(r#"{"r":1}"#),
            n(r#"{"r":0}"#),
            n(r#"{"r":9}"#),
            n("{}")
        ],
        [0, 0, 1, 1, 1]
    );
}
