#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use portopus_core::ErrorCode;
use portopus_core::db::*;
use portopus_db::{csv_preview, dump, open, restore, test_connection};
use std::time::{Duration, Instant};

/// An empty file is an empty database; opening does not create files, so that a typo shows up.
fn fresh(path: &std::path::Path) -> DbTarget {
    std::fs::File::create_new(path).unwrap();
    sqlite(path)
}

#[tokio::test]
async fn values_state_and_introspection() {
    let dir = tempfile::tempdir().unwrap();
    let t = fresh(&dir.path().join("á b.db"));
    let s = open(t).await.unwrap();
    ok(&s, "CREATE TABLE t (id INTEGER PRIMARY KEY, a, b REAL, c BLOB, d TEXT, e DECIMAL(10,2)); INSERT INTO t VALUES
        (1, 9223372036854775807, 0.1, X'00FF', 'é;''', 1.5), (2, 'text', 1e300, NULL, NULL, 'abc'), (3, 1.0, 9007199254740993, X'', '', 3)").await;
    let set = last(&s, "SELECT * FROM t ORDER BY id").await;
    let r = set.text();
    assert_eq!(
        r[0],
        ["1", "9223372036854775807", "0.1", "0x00FF", "é;'", "1.5"]
    );
    assert_eq!(r[1][1..5], ["text", "1e300", "NULL", "NULL"]);
    assert_eq!(r[2][1], "1.0");
    assert_eq!(r[2][3], "0x");
    assert!(set.editable.is_some());
    ok(&s, "CREATE TABLE nulls (i INTEGER, r REAL, n NUMERIC, b BOOLEAN, d DATETIME); INSERT INTO nulls DEFAULT VALUES").await;
    assert_eq!(
        last(&s, "SELECT * FROM nulls").await.rows,
        vec![vec![None; 5]]
    );
    confirmed(&s, "DROP TABLE nulls", &["nulls"]).await.unwrap();
    ok(&s, "CREATE TEMP TABLE tmp (a); INSERT INTO tmp VALUES (5); BEGIN; INSERT INTO t (id) VALUES (9)").await;
    assert_eq!(one(&s, "SELECT a FROM tmp").await, "5");
    ok(&s, "ROLLBACK").await;
    assert_eq!(
        last(&s, "SELECT * FROM t WHERE id = 9").await.columns.len(),
        6
    );
    ok(&s, "CREATE TRIGGER tr AFTER INSERT ON t BEGIN UPDATE t SET d = CASE WHEN 1 THEN 'x' END WHERE id = NEW.id; END; INSERT INTO t (id) VALUES (10)").await;
    assert_eq!(one(&s, "SELECT d FROM t WHERE id=10").await, "x");
    ok(&s, "CREATE TABLE f (x INTEGER REFERENCES t (id), y TEXT, UNIQUE (y, x)); CREATE VIEW v AS SELECT 1 AS one; CREATE INDEX ix ON t (a)").await;
    let path = |p: &[&str]| p.iter().map(|p| (*p).to_owned()).collect::<Vec<_>>();
    let main = s.children(&[]).await.unwrap()[0].name.clone();
    assert_eq!(
        s.children(&path(&[&main, "tables"])).await.unwrap().len(),
        2
    );
    assert_eq!(
        s.children(&path(&[&main, "views"])).await.unwrap()[0].name,
        "v"
    );
    assert_eq!(
        s.children(&path(&[&main, "tables", "t", "columns"]))
            .await
            .unwrap()
            .len(),
        6
    );
    assert!(
        s.children(&path(&[&main, "tables", "t", "indexes"]))
            .await
            .unwrap()
            .iter()
            .any(|i| i.name == "ix")
    );
    assert!(
        !s.children(&path(&[&main, "tables", "f", "keys"]))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        s.completion()
            .await
            .unwrap()
            .iter()
            .any(|t| t.name == "f" && t.columns == ["x", "y"])
    );
    let ddl = s.ddl(&table(Some(&main), "t")).await.unwrap();
    assert!(
        ddl.contains("CREATE TABLE t") && ddl.contains("ix") && ddl.contains("tr"),
        "{ddl}"
    );
    assert!(
        s.explain(
            "SELECT * FROM t WHERE a = 1",
            false,
            CancellationToken::new()
        )
        .await
        .unwrap()
        .contains("ix")
    );
    s.close().await;
}

#[tokio::test]
async fn edits() {
    let dir = tempfile::tempdir().unwrap();
    let t = fresh(&dir.path().join("a.db"));
    let s = open(t.clone()).await.unwrap();
    ok(&s, "PRAGMA journal_mode = WAL").await;
    let other = open(t).await.unwrap();
    ok(&s, "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT); INSERT INTO t VALUES (1,'a'),(2,'b'),(3,'c')").await;
    edits_are_safe(&s, &other, &table(Some("main"), "t")).await;
}

#[tokio::test]
async fn read_only_cannot_be_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let t = fresh(&dir.path().join("a.db"));
    let w = open(t.clone()).await.unwrap();
    ok(
        &w,
        "CREATE TABLE t (id INTEGER PRIMARY KEY); INSERT INTO t VALUES (1)",
    )
    .await;
    w.close().await;
    let s = open(DbTarget {
        read_only: true,
        ..t
    })
    .await
    .unwrap();
    let attach = format!("ATTACH '{}' AS x", dir.path().join("new.db").display());
    for sql in [
        "INSERT INTO t VALUES (2)",
        "PRAGMA query_only = 0",
        "PRAGMA query_only(off)",
        &attach,
        "VACUUM INTO 'x'",
        "SELECT 1; DELETE FROM t WHERE id=1",
    ] {
        assert_eq!(code(run(&s, sql).await), ErrorCode::ReadOnly, "{sql}");
    }
    assert_eq!(one(&s, "SELECT count(*) FROM t").await, "1");
    // Opening read-only does not create the file.
    let missing = dir.path().join("no-such.db");
    assert!(
        test_connection(DbTarget {
            read_only: true,
            ..sqlite(&missing)
        })
        .await
        .is_err()
    );
    assert!(!missing.exists());
}

#[tokio::test]
async fn cancels_and_pages() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(fresh(&dir.path().join("a.db"))).await.unwrap();
    ok(&s, "CREATE TEMP TABLE kept (a)").await;
    const FOREVER: &str = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n)";
    let mut r = start(&s, &format!("{FOREVER} SELECT count(*) FROM n"), 0)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!s.children(&[]).await.unwrap().is_empty());
    let since = Instant::now();
    r.handle.cancel().await;
    assert!(
        since.elapsed() < Duration::from_secs(2),
        "{:?}",
        since.elapsed()
    );
    assert_eq!(
        r.read(&mut Vec::new()).await.err().unwrap().code,
        ErrorCode::Cancelled
    );
    assert_eq!(one(&s, "SELECT count(*) FROM kept").await, "0");
    let mut r = start(&s, &format!("{FOREVER} SELECT i FROM n"), 50)
        .await
        .unwrap();
    let mut sets = Vec::new();
    assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
    r.handle.fetch_more().unwrap();
    assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
    assert_eq!(sets[0].rows.len(), 100);
    assert_eq!(one(&s, "SELECT count(*) FROM kept").await, "0");
    assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Finished));
}

#[tokio::test]
async fn csv_import() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(fresh(&dir.path().join("a.db"))).await.unwrap();
    ok(
        &s,
        "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, n NUMERIC)",
    )
    .await;
    let csv = dir.path().join("e.csv");
    std::fs::write(
        &csv,
        "\u{feff}côde;ignore;name\r\n1;x;\"a;b\"\r\n\r\n2;y;\r\n3;z;\"\"\r\n",
    )
    .unwrap();
    let p = csv_preview(&csv, None).await.unwrap();
    assert_eq!((p.delimiter.as_str(), p.rows[0].len()), (";", 3));
    assert_eq!(p.rows[0][0], "côde");
    let options = CsvImport {
        delimiter: p.delimiter,
        mapping: vec![Some("id".into()), None, Some("name".into())],
        ..import_of(&csv, table(Some("main"), "t"), &[])
    };
    assert_eq!(import(&s, &options).await.unwrap(), 3);
    assert_eq!(
        last(&s, "SELECT id, name FROM t").await.text(),
        vec![["1", "a;b"], ["2", "NULL"], ["3", ""]]
    );

    // A single column: empty and null values survive the round trip.
    ok(&s, "CREATE TABLE one (v TEXT); CREATE TABLE two (v TEXT); INSERT INTO one VALUES ('a'), (NULL), (''), ('b')").await;
    let one_column = dir.path().join("one.csv");
    export(&s, "SELECT v FROM one", ExportFormat::Csv, &one_column)
        .await
        .unwrap();
    assert_eq!(
        import(
            &s,
            &import_of(&one_column, table(Some("main"), "two"), &["v"])
        )
        .await
        .unwrap(),
        4
    );
    assert_eq!(
        last(&s, "SELECT v FROM two").await.rows,
        last(&s, "SELECT v FROM one").await.rows
    );

    // Failure far from the beginning: nothing remains, and the line is the file's.
    let mut text = String::from("id,name\n");
    for i in 100..5100 {
        text.push_str(&format!("{i},n{i}\n"));
    }
    text.push_str("1,repeated\n");
    std::fs::write(&csv, &text).unwrap();
    let options = import_of(&csv, table(Some("main"), "t"), &["id", "name"]);
    let e = import(&s, &options).await.unwrap_err();
    assert!(e.message.starts_with("line 5002"), "{e:?}");
    assert_eq!(one(&s, "SELECT count(*) FROM t").await, "3");
    std::fs::write(&csv, "id,name\n7,a\n8\n").unwrap();
    assert!(
        import(&s, &options)
            .await
            .unwrap_err()
            .message
            .contains("line 3")
    );
    let (tx, _all) = progress();
    let cancel = CancellationToken::new();
    cancel.cancel();
    std::fs::write(&csv, "id,name\n7,a\n").unwrap();
    assert_eq!(
        code(s.import_csv(&options, tx, cancel).await),
        ErrorCode::Cancelled
    );
    assert_eq!(one(&s, "SELECT count(*) FROM t").await, "3");
}

#[tokio::test]
async fn dump_and_restore() {
    let dir = tempfile::tempdir().unwrap();
    let (db, copy, other) = (
        dir.path().join("a.db"),
        dir.path().join("d'ump.db"),
        dir.path().join("new.db"),
    );
    let s = open(fresh(&db)).await.unwrap();
    ok(&s, "PRAGMA journal_mode = WAL; CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT); INSERT INTO t VALUES (1,'original')").await;
    let go = async |from: &std::path::Path, to: &std::path::Path, back: bool| {
        let (tx, all) = progress();
        let cancel = CancellationToken::new();
        let r = if back {
            restore(&sqlite(to), None, from, tx, cancel).await
        } else {
            dump(&sqlite(from), None, to, tx, cancel).await
        };
        r.map(|()| all)
    };
    // Dump with the database in use, without what was not committed.
    ok(&s, "BEGIN; INSERT INTO t VALUES (2,'pending')").await;
    let all = go(&db, &copy, false).await.unwrap().await.unwrap();
    assert_eq!(
        all.last().unwrap().done,
        std::fs::metadata(&copy).unwrap().len()
    );
    ok(&s, "COMMIT").await;
    // While in use, the restore refuses and nothing changes.
    assert_eq!(
        go(&copy, &db, true).await.err().unwrap().code,
        ErrorCode::Conflict
    );
    assert_eq!(one(&s, "SELECT count(*) FROM t").await, "2");
    s.close().await;
    go(&copy, &db, true).await.unwrap();
    let s = open(sqlite(&db)).await.unwrap();
    assert_eq!(
        last(&s, "SELECT * FROM t").await.text(),
        vec![["1", "original"]]
    );
    assert_eq!(one(&s, "PRAGMA journal_mode").await, "wal");
    s.close().await;
    go(&copy, &other, true).await.unwrap();
    assert!(other.exists());
    std::fs::write(&copy, "this is not a database").unwrap();
    assert!(go(&copy, &db, true).await.is_err());
    assert_eq!(
        go(&db, &db, false).await.err().unwrap().code,
        ErrorCode::InvalidInput
    );
    let ro = DbTarget {
        read_only: true,
        ..sqlite(&db)
    };
    let (tx, _all) = progress();
    assert_eq!(
        code(restore(&ro, None, &other, tx, CancellationToken::new()).await),
        ErrorCode::ReadOnly
    );
    let left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(
        left.iter().all(|n| !n.to_string_lossy().contains(".part")),
        "{left:?}"
    );
}
