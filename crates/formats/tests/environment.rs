#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::api::*;
use portopus_formats::{Input, ReadOptions, read};

/// "name: key=value ~off=value *secret=value" for each environment.
fn found(name: &str, text: &str) -> (ApiFormat, Vec<String>) {
    let input = Input::Text {
        name: name.into(),
        text: text.into(),
    };
    let mut all = read(&input, &ReadOptions::default()).unwrap();
    assert_eq!(all.len(), 1);
    let document = all.remove(0);
    assert!(document.collection.is_none());
    let environments = document.environments.iter().map(|e| {
        assert!(!e.global && e.collection_id.is_none());
        let row = |v: &ApiVariable| {
            let off = if v.enabled { "" } else { "~" };
            let secret = if v.secret { "*" } else { "" };
            format!(" {off}{secret}{}={}", v.key, v.value.value)
        };
        format!(
            "{}:{}",
            e.name,
            e.variables.iter().map(row).collect::<String>()
        )
    });
    (document.format, environments.collect())
}

#[test]
fn hoppscotch() {
    let all = r#"[
      {"v": 2, "id": "a", "name": "Staging", "variables": [
        {"key": "base", "initialValue": "https://old", "currentValue": "https://st", "secret": false},
        {"key": "pin", "initialValue": "1234", "currentValue": "", "secret": true}]},
      {"v": 2, "id": "b", "name": "Empty", "variables": []}]"#;
    let expected = vec![
        "Staging: base=https://st *pin=1234".to_owned(),
        "Empty:".into(),
    ];
    assert_eq!(found("x.json", all), (ApiFormat::Hoppscotch, expected));
    let one = r#"{"name": "Old", "variables": [{"key": "a", "value": "1"}]}"#;
    assert_eq!(
        found("", one),
        (ApiFormat::Hoppscotch, vec!["Old: a=1".into()])
    );
}

#[test]
fn thunder_client() {
    let text = r#"{"client": "Thunder Client", "environmentName": "Prod", "version": "1.2",
      "variables": [{"name": "base", "value": "https://p"}, {"name": "n", "value": "2", "isActive": false}]}"#;
    assert_eq!(
        found("thunder-environment_Prod.json", text),
        (
            ApiFormat::ThunderClient,
            vec!["Prod: base=https://p ~n=2".into()]
        )
    );
    let old =
        r#"{"clientName": "Thunder Client", "name": "Dev", "data": [{"name": "a", "value": "1"}]}"#;
    assert_eq!(
        found("", old),
        (ApiFormat::ThunderClient, vec!["Dev: a=1".into()])
    );
}

#[test]
fn bruno() {
    let text = r#"{"name": "Local", "variables": [
      {"name": "host", "value": "http://localhost", "enabled": true, "secret": false, "type": "text"},
      {"name": "key", "value": "", "enabled": false, "secret": true, "type": "text"}],
      "info": {"type": "bruno-environment"}}"#;
    assert_eq!(
        found("Local.json", text),
        (
            ApiFormat::Bruno,
            vec!["Local: host=http://localhost ~*key=".into()]
        )
    );
    let bru = "vars {\n  host: http://localhost\n}\n";
    assert_eq!(found("Local.bru", bru).1, ["Local: host=http://localhost"]);
}

#[test]
fn http_client() {
    let text = r#"{"$shared": {"v": "1", "host": "none"},
      "dev": {"host": "http://localhost", "port": 8080, "SSLConfiguration": {"verify": false}},
      "prod": {"host": "https://p", "token": "s3cr3t-value"}}"#;
    let expected = vec![
        "dev: v=1 host=http://localhost port=8080".to_owned(),
        "prod: v=1 host=https://p *token=s3cr3t-value".into(),
    ];
    assert_eq!(
        found("http-client.env.json", text),
        (ApiFormat::HttpEnvironment, expected)
    );
}

#[test]
fn dotenv() {
    let text = "# comment\r\nexport BASE=https://h/#a # note\r\nA=1\r\nA=2\r\nDB_PASSWORD='a #bcd'\r\n\
                TEXT=\"one\\ntwo\r\nthree\" # end\r\nOPEN=\"x\r\nEMPTY=\r\nnot a variable\r\n";
    let expected = "BASE=https://h/#a A=2 *DB_PASSWORD=a #bcd TEXT=one\ntwo\nthree OPEN=\"x EMPTY=";
    for (name, environment) in [
        (".env", ".env"),
        (".env.local", ".env.local"),
        ("staging.env", "staging"),
    ] {
        assert_eq!(
            found(name, text),
            (
                ApiFormat::Dotenv,
                vec![format!("{environment}: {expected}")]
            )
        );
    }
    // Pasted, without a name, only when there is nothing else in it.
    assert_eq!(found("", "A=1\n\nB=2").1, ["Environment: A=1 B=2"]);
    for text in ["a: 1\nb=2", "just text"] {
        let input = Input::Text {
            name: String::new(),
            text: text.into(),
        };
        assert!(read(&input, &ReadOptions::default()).is_err(), "{text}");
    }
}

#[test]
fn others_keep_their_format() {
    let postman = r#"{"id": "1", "name": "P", "values": [{"key": "a", "value": "1", "enabled": true}],
      "_postman_variable_scope": "environment"}"#;
    assert_eq!(
        found("p.json", postman),
        (ApiFormat::PostmanEnvironment, vec!["P: a=1".into()])
    );
}
