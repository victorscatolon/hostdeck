#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_core::ErrorCode;
use hostdeck_core::db::*;
use hostdeck_core::model::DbDriver;
use hostdeck_db::{open, test_connection};
use std::time::{Duration, Instant};

const ORA: DbDriver = DbDriver::Oracle;

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn values_are_exact() {
    let s = open(target(ORA)).await.unwrap();
    assert!(
        s.server_version().contains("Oracle"),
        "{}",
        s.server_version()
    );
    let cases = [
        (
            "12345678901234567890123456789012345678",
            "12345678901234567890123456789012345678",
        ),
        ("CAST(1.10 AS NUMBER(5,2))", "1.1"),
        ("0.5", "0.5"),
        ("0.1d + 0.2d", "0.30000000000000004"),
        ("0.1f", "0.1"),
        ("DATE '2024-02-29'", "2024-02-29 00:00:00"),
        (
            "TIMESTAMP '2024-02-29 12:34:56.123456789'",
            "2024-02-29 12:34:56.123456789",
        ),
        (
            "TIMESTAMP '2024-02-29 12:34:56 -03:00'",
            "2024-02-29 15:34:56 +00:00",
        ),
        ("INTERVAL '1' DAY", "P1DT0H0M0S"),
        ("INTERVAL '2-3' YEAR TO MONTH", "P2Y3M"),
        ("HEXTORAW('00FF27')", "0x00ff27"),
        ("TO_CLOB('long')", "long"),
        ("TO_BLOB(HEXTORAW('AB'))", "0xab"),
        ("N'\u{e9}\u{1F980}'", "\u{e9}\u{1F980}"),
        ("TRUE", "true"),
        (
            "JSON('{\"b\":1.10,\"a\":[null,true]}')",
            "{\"a\":[null,true],\"b\":1.1}",
        ),
        ("TO_VECTOR('[1,2.5]')", "[1,2.5]"),
        ("''", "null"),
    ];
    for (expr, expected) in cases {
        let got = one(&s, &format!("SELECT {expr} AS c FROM dual")).await;
        assert_eq!(expected.to_lowercase(), got.to_lowercase(), "{expr}");
    }
    let set = last(&s, "SELECT ROWID, d.* FROM dual d").await;
    assert_eq!(set.rows[0][0].as_deref().map(str::len), Some(18));
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn scripts_and_autocommit() {
    with_database(ORA, |t| async move {
        let s = open(t.clone()).await.unwrap();
        let other = open(t).await.unwrap();
        let sets = ok(
            &s,
            "CREATE TABLE a (id NUMBER(10), t VARCHAR2(20));
CREATE OR REPLACE FUNCTION f RETURN NUMBER IS BEGIN RETURN 7; END;
/
INSERT INTO a VALUES (1, 'x;y');
UPDATE a SET id = 2 WHERE id = 1;
BEGIN INSERT INTO a VALUES (f(), q'[it's]'); END;
/
SELECT * FROM a ORDER BY id;",
        )
        .await;
        assert_eq!(sets.len(), 6);
        assert_eq!((sets[2].affected, sets[3].affected), (1, 1));
        assert_eq!(sets[5].text(), vec![vec!["2", "x;y"], vec!["7", "it's"]]);
        // Each statement is committed, except in a transaction the user opened.
        assert_eq!(one(&other, "SELECT count(*) FROM a").await, "2");
        ok(
            &s,
            "SET TRANSACTION READ WRITE; INSERT INTO a VALUES (3, NULL)",
        )
        .await;
        assert_eq!(one(&other, "SELECT count(*) FROM a").await, "2");
        ok(&s, "ROLLBACK").await;
        assert_eq!(one(&s, "SELECT count(*) FROM a").await, "2");
        ok(
            &s,
            "SAVEPOINT p; INSERT INTO a VALUES (3, NULL); COMMIT; INSERT INTO a VALUES (4, NULL)",
        )
        .await;
        assert_eq!(one(&other, "SELECT count(*) FROM a").await, "4");
        let set = last(&s, "SELECT * FROM a WHERE id = 99").await;
        assert_eq!((set.columns.len(), set.rows.len()), (2, 0));
        let e = run(&s, "SELECT nope FROM dual").await.unwrap_err();
        assert!(
            e.message.contains("NOPE") && e.detail.as_deref() == Some("ORA-00904"),
            "{e:?}"
        );
        assert_eq!(
            code(run(&s, "DELETE FROM a").await),
            ErrorCode::ConfirmationRequired
        );
        assert_eq!(
            code(run(&s, "DROP TABLE a").await),
            ErrorCode::ConfirmationRequired
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn pages_and_cancel() {
    with_database(ORA, |t| async move {
        let s = open(t).await.unwrap();
        let sid = "SELECT SYS_CONTEXT('USERENV', 'SID') FROM dual";
        let pid = one(&s, sid).await;
        let many = "SELECT LEVEL AS n FROM dual CONNECT BY LEVEL <= 5000000";
        let mut r = start(&s, many, 100).await.unwrap();
        let mut sets = Vec::new();
        for page in 1..=2 {
            assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
            assert_eq!(sets[0].rows.len(), page * 100);
            r.handle.fetch_more().unwrap();
        }
        assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
        assert_eq!(one(&s, sid).await, pid);
        let since = Instant::now();
        let mut r = start(&s, "BEGIN DBMS_SESSION.SLEEP(60); END;", 0)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        r.handle.cancel().await;
        assert!(since.elapsed() < Duration::from_secs(15));
        assert_eq!(
            code(r.read(&mut Vec::new()).await.map(|_| ())),
            ErrorCode::Cancelled
        );
        assert_eq!(one(&s, "SELECT 1 FROM dual").await, "1");
    })
    .await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn edits_and_files() {
    with_database(ORA, |t| async move {
        let owner = t.username.to_uppercase();
        let s = open(t).await.unwrap();
        ok(&s, "CREATE TABLE t (id NUMBER PRIMARY KEY, name VARCHAR2(100)); INSERT INTO t VALUES (1,'a'); INSERT INTO t VALUES (2,'b')").await;
        let to = last(&s, "SELECT * FROM t").await.editable.expect("editable");
        assert_eq!((&to.table, to.key_columns.as_slice()), (&table(Some(&owner), "T"), &["ID".to_owned()][..]));
        let update = |id: &str, v: &str| RowEdit::Update { key: vec![cell("ID", Some(id))], changes: vec![cell("NAME", Some(v))] };
        let nasty = "l'\u{e9}t\u{e9} \\ \"x\" ; -- \u{1F980}\n%_";
        let all = [update("1", nasty), RowEdit::Delete { key: vec![cell("ID", Some("2"))] },
            RowEdit::Insert { values: vec![cell("ID", Some("4")), cell("NAME", None)] }];
        assert_eq!(s.apply_edits(&to.table, &all).await.unwrap(), 3);
        let expected = vec![vec!["1", nasty], vec!["4", "NULL"]];
        assert_eq!(last(&s, "SELECT * FROM t ORDER BY id").await.text(), expected);
        assert_eq!(code(s.apply_edits(&to.table, &[update("1", "new"), update("9", "x")]).await), ErrorCode::Conflict);
        assert_eq!(last(&s, "SELECT * FROM t ORDER BY id").await.text(), expected);
        // Nothing stays open afterwards.
        ok(&s, "INSERT INTO t VALUES (5, 'z'); ROLLBACK").await;
        assert_eq!(one(&s, "SELECT count(*) FROM t").await, "3");

        ok(&s, "CREATE TABLE a (id NUMBER PRIMARY KEY, d NUMBER(20,5), t VARCHAR2(200), c CLOB, b RAW(20), q DATE, m TIMESTAMP(9));
            CREATE TABLE b AS SELECT * FROM a; CREATE TABLE c AS SELECT * FROM a;
            INSERT INTO a VALUES (99999999999999999999, 1.10, 'x, \"y\"', 'it''s', HEXTORAW('00FF'), DATE '2024-02-29', TIMESTAMP '2024-02-29 01:02:03.123456789');
            INSERT INTO a (id) VALUES (2)").await;
        let dir = tempfile::tempdir().unwrap();
        let all = |t: &str| format!("SELECT * FROM {t} ORDER BY id");
        let csv = dir.path().join("a.csv");
        assert_eq!(export(&s, "SELECT * FROM a", ExportFormat::Csv, &csv).await.unwrap(), 2);
        let options = import_of(&csv, table(Some(&owner), "B"), &["ID", "D", "T", "C", "B", "Q", "M"]);
        assert_eq!(import(&s, &options).await.unwrap(), 2);
        assert_eq!(last(&s, &all("a")).await.rows, last(&s, &all("b")).await.rows);
        let sql = dir.path().join("a.sql");
        export(&s, "SELECT * FROM a", ExportFormat::Sql, &sql).await.unwrap();
        let text = std::fs::read_to_string(&sql).unwrap().replace("INTO \"A\"", "INTO \"C\"");
        ok(&s, &text).await;
        assert_eq!(last(&s, &all("a")).await.rows, last(&s, &all("c")).await.rows, "{text}");
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn read_only_and_introspection() {
    with_database(ORA, |t| async move {
        let owner = t.username.to_uppercase();
        let w = open(t.clone()).await.unwrap();
        ok(&w, "CREATE TABLE parent (id NUMBER PRIMARY KEY);
            CREATE TABLE child (id NUMBER PRIMARY KEY, parent NUMBER REFERENCES parent, n VARCHAR2(20) DEFAULT 'x' NOT NULL);
            CREATE UNIQUE INDEX nn ON child (n, parent); CREATE VIEW vw AS SELECT * FROM parent;
            CREATE FUNCTION f RETURN NUMBER IS PRAGMA AUTONOMOUS_TRANSACTION; BEGIN INSERT INTO parent VALUES (99); COMMIT; RETURN 1; END;
/
CREATE FUNCTION g RETURN NUMBER IS BEGIN INSERT INTO parent VALUES (98); RETURN 1; END;").await;
        let roots = w.children(&[]).await.unwrap();
        assert_eq!((roots[0].name.as_str(), roots[0].kind), (owner.as_str(), DbNodeKind::Schema));
        let list = async |path: &[&str]| -> Vec<(String, String)> {
            let path: Vec<String> = [owner.as_str()].iter().chain(path).map(|p| (*p).to_owned()).collect();
            w.children(&path).await.unwrap().into_iter().map(|n| (n.name, n.detail.unwrap_or_default())).collect()
        };
        assert_eq!(list(&["tables"]).await.len(), 2);
        assert_eq!(list(&["views"]).await[0].0, "VW");
        assert_eq!(list(&["routines"]).await.len(), 2);
        let columns = list(&["tables", "CHILD", "columns"]).await;
        assert!(columns.len() == 3 && columns[2].1.contains("VARCHAR2(20) NOT NULL"), "{columns:?}");
        assert!(list(&["tables", "CHILD", "indexes"]).await.iter().any(|i| i.0 == "NN" && i.1 == "UNIQUE (N, PARENT)"));
        assert!(list(&["tables", "CHILD", "keys"]).await.iter().any(|k| k.1.contains("-> PARENT")));
        assert!(w.completion().await.unwrap().iter().any(|t| t.name == "CHILD" && t.columns == ["ID", "PARENT", "N"]));
        let ddl = w.ddl(&table(Some(&owner), "CHILD")).await.unwrap();
        assert!(ddl.contains("CREATE TABLE") && ddl.ends_with(';'), "{ddl}");
        confirmed(&w, "DROP TABLE child", &["child"]).await.unwrap();
        run(&w, &ddl).await.unwrap_or_else(|e| panic!("{e:?}\n{ddl}"));
        assert!(w.ddl(&table(Some(&owner), "VW")).await.unwrap().contains("VIEW"));
        let plan = w.explain("SELECT * FROM parent WHERE id = 1", false, CancellationToken::new()).await.unwrap();
        assert!(plan.contains("INDEX UNIQUE SCAN"), "{plan}");

        let s = open(DbTarget { read_only: true, ..t }).await.unwrap();
        for sql in ["INSERT INTO parent VALUES (2)", "BEGIN DELETE FROM parent; END;", "ALTER SESSION SET CURRENT_SCHEMA = SYS",
            "SET TRANSACTION READ WRITE", "CREATE TABLE x (a NUMBER)", "SELECT 1 FROM dual; DROP TABLE parent", "CALL f()"] {
            assert_eq!(code(run(&s, sql).await), ErrorCode::ReadOnly, "{sql}");
        }
        assert!(run(&s, "SELECT g() FROM dual").await.is_err());
        assert_eq!(one(&s, "SELECT count(*) FROM parent").await, "0");
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn connection_failures_are_clear() {
    let mut t = target(ORA);
    t.password = Some(hostdeck_core::Secret::new("wrong"));
    assert_eq!(code(test_connection(t).await), ErrorCode::AuthFailed);
    let mut t = target(ORA);
    t.database = Some("NOPE".into());
    let e = test_connection(t).await.unwrap_err();
    assert!(e.message.contains("NOPE"), "{e:?}");
    let mut t = target(ORA);
    t.database = None;
    assert_eq!(code(test_connection(t).await), ErrorCode::InvalidInput);
    let s = open(target(ORA)).await.unwrap();
    let killer = open(target(ORA)).await.unwrap();
    let id = one(
        &s,
        "SELECT sid || ',' || serial# FROM v$session WHERE sid = SYS_CONTEXT('USERENV', 'SID')",
    )
    .await;
    let _ = run(
        &killer,
        &format!("ALTER SYSTEM KILL SESSION '{id}' IMMEDIATE"),
    )
    .await;
    let _ = run(&s, "SELECT 1 FROM dual").await;
    assert_eq!(one(&s, "SELECT 1 FROM dual").await, "1");
}
