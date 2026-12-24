#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_core::ErrorCode;
use hostdeck_core::db::*;
use hostdeck_core::model::DbDriver;
use hostdeck_db::{open, test_connection};
use std::time::{Duration, Instant};

const CH: DbDriver = DbDriver::Clickhouse;

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn values_scripts_and_errors() {
    with_database(CH, |t| async move {
        let s = open(t).await.unwrap();
        assert!(s.server_version().contains("25.8"), "{}", s.server_version());
        let cases = [
            ("toUInt64(18446744073709551615)", "18446744073709551615"),
            ("toDecimal128('1.10', 10)", "1.1"),
            ("0.1 + 0.2", "0.30000000000000004"),
            ("'l\\'\u{e9} \u{1F980}\\n'", "l'\u{e9} \u{1F980}\n"),
            ("toDateTime64('2024-02-29 12:34:56.123', 3, 'UTC')", "2024-02-29 12:34:56.123"),
            ("[1, 2]", "[1,2]"),
            ("map('a', 1)", "{'a':1}"),
            ("CAST(NULL AS Nullable(String))", "NULL"),
            ("true", "true"),
        ];
        let sql = format!("SELECT {}", cases.map(|c| c.0).join(", "));
        assert_eq!(last(&s, &sql).await.text()[0], cases.map(|c| c.1));
        let sets = ok(&s, "CREATE TABLE a (id UInt32, t String) ENGINE = MergeTree ORDER BY id; INSERT INTO a VALUES (1, 'x;y'), (2, 'z'); SELECT * FROM a ORDER BY id").await;
        assert_eq!((sets.len(), sets[1].affected), (3, 2));
        assert_eq!(sets[2].text(), vec![vec!["1", "x;y"], vec!["2", "z"]]);
        assert!(sets[2].editable.is_none());
        // The session is one.
        ok(&s, "SET max_threads = 1; CREATE TEMPORARY TABLE tmp (n Int8); INSERT INTO tmp VALUES (7)").await;
        assert_eq!(one(&s, "SELECT n + toUInt8(getSetting('max_threads')) FROM tmp").await, "8");
        let set = last(&s, "SELECT * FROM a WHERE id = 99").await;
        assert_eq!((set.columns.len(), set.rows.len()), (2, 0));
        assert_eq!(last(&s, "SELECT 1 AS a, 2 AS b FORMAT CSV").await.text(), vec![vec!["1,2"]]);
        let e = run(&s, "SELECT nope").await.unwrap_err();
        assert!(e.message.contains("nope") && e.detail.as_deref() == Some("47"), "{e:?}");
        // Fails after the first rows have already left.
        let e = run(&s, "SELECT throwIf(number = 3000000) FROM numbers(4000000) SETTINGS max_block_size = 1000").await.unwrap_err();
        assert!(e.message.contains("throwIf"), "{e:?}");
        assert_eq!(code(run(&s, "DROP TABLE a").await), ErrorCode::ConfirmationRequired);
        assert_eq!(code(run(&s, "TRUNCATE TABLE a").await), ErrorCode::ConfirmationRequired);
        let dir = tempfile::tempdir().unwrap();
        let sql = dir.path().join("a.sql");
        export(&s, "SELECT * FROM a", ExportFormat::Sql, &sql).await.unwrap();
        ok(&s, &std::fs::read_to_string(&sql).unwrap()).await;
        assert_eq!(one(&s, "SELECT count() FROM a").await, "4");
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn pages_and_cancel() {
    let s = open(target(CH)).await.unwrap();
    let mut r = start(&s, "SELECT number FROM system.numbers", 100)
        .await
        .unwrap();
    let mut sets = Vec::new();
    for page in 1..=2 {
        assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
        assert_eq!(sets[0].rows.len(), page * 100);
        r.handle.fetch_more().unwrap();
    }
    assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
    let since = Instant::now();
    assert_eq!(one(&s, "SELECT 1").await, "1");
    let mut r = start(
        &s,
        "SELECT count() FROM system.numbers WHERE NOT ignore(sipHash64(number))",
        0,
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    r.handle.cancel().await;
    assert_eq!(
        code(r.read(&mut Vec::new()).await.map(|_| ())),
        ErrorCode::Cancelled
    );
    assert_eq!(one(&s, "SELECT count() FROM system.processes WHERE query LIKE '%NOT ignore(%' AND query NOT LIKE '%processes%'").await, "0");
    assert!(since.elapsed() < Duration::from_secs(15));
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn read_only_and_introspection() {
    with_database(CH, |t| async move {
        let db = t.database.clone().unwrap();
        let w = open(t.clone()).await.unwrap();
        ok(&w, "CREATE TABLE a (id UInt32, `b``c` Nullable(String), INDEX ix id TYPE minmax) ENGINE = MergeTree ORDER BY id; CREATE VIEW vw AS SELECT * FROM a").await;
        assert!(w.children(&[]).await.unwrap().iter().any(|n| n.name == db && n.kind == DbNodeKind::Database));
        let list = async |path: &[&str]| -> Vec<(String, String)> {
            let path: Vec<String> = [db.as_str()].iter().chain(path).map(|p| (*p).to_owned()).collect();
            w.children(&path).await.unwrap().into_iter().map(|n| (n.name, n.detail.unwrap_or_default())).collect()
        };
        assert_eq!(list(&["tables"]).await, [("a".to_owned(), "MergeTree".to_owned())]);
        assert_eq!(list(&["views"]).await[0].0, "vw");
        assert_eq!(list(&["tables", "a", "columns"]).await[1], ("b`c".to_owned(), "Nullable(String)".to_owned()));
        assert_eq!(list(&["tables", "a", "indexes"]).await[0].0, "ix");
        assert!(!list(&["tables", "a", "keys"]).await.is_empty());
        assert_eq!(w.completion().await.unwrap().iter().find(|t| t.name == "a").unwrap().columns, ["id", "b`c"]);
        assert!(w.ddl(&table(Some(&db), "a")).await.unwrap().contains("ENGINE = MergeTree"));
        assert!(!w.explain("SELECT * FROM a WHERE id = 1", false, CancellationToken::new()).await.unwrap().is_empty());
        let s = open(DbTarget { read_only: true, ..t }).await.unwrap();
        for sql in ["INSERT INTO a VALUES (1, NULL)", "DROP TABLE a", "SET readonly = 0", "ALTER TABLE a DELETE WHERE 1", "SELECT 1; TRUNCATE TABLE a"] {
            assert_eq!(code(run(&s, sql).await), ErrorCode::ReadOnly, "{sql}");
        }
        assert_eq!(one(&s, "SELECT count() FROM a SETTINGS max_threads = 1").await, "0");
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn connection_failures_are_clear() {
    let mut t = target(CH);
    t.password = Some(hostdeck_core::Secret::new("wrong"));
    assert_eq!(code(test_connection(t).await), ErrorCode::AuthFailed);
    // Another HTTP server is not a ClickHouse.
    let mut t = target(CH);
    t.port = 49000;
    assert_eq!(code(test_connection(t).await), ErrorCode::Network);
    let mut t = target(CH);
    t.port = 1;
    assert_eq!(code(test_connection(t).await), ErrorCode::Network);
}
