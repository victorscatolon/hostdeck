#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_core::ErrorCode;
use hostdeck_core::db::*;
use hostdeck_core::model::{DbDriver, TlsMode};
use hostdeck_db::{open, test_connection};
use std::time::{Duration, Instant};

const MS: DbDriver = DbDriver::Sqlserver;

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn values_are_exact() {
    let s = open(target(MS)).await.unwrap();
    assert!(
        s.server_version().contains("SQL Server"),
        "{}",
        s.server_version()
    );
    let cases = [
        ("CAST(9223372036854775807 AS bigint)", "9223372036854775807"),
        ("CAST(1.10 AS decimal(5,2))", "1.10"),
        (
            "CAST('-1234567890123456789012345678.1234567890' AS decimal(38,10))",
            "-1234567890123456789012345678.1234567890",
        ),
        ("CAST(0.1 AS float) + 0.2", "0.30000000000000004"),
        ("CAST(0.1 AS real)", "0.1"),
        ("CAST('2024-02-29' AS date)", "2024-02-29"),
        (
            "CAST('2024-02-29 12:34:56.1234567' AS datetime2)",
            "2024-02-29 12:34:56.1234567",
        ),
        (
            "CAST('2024-02-29 12:34:56.123' AS datetime)",
            "2024-02-29 12:34:56.123",
        ),
        (
            "CAST('2024-02-29 12:34:56 -03:00' AS datetimeoffset(0))",
            "2024-02-29 12:34:56 -03:00",
        ),
        ("CAST('23:59:59.5' AS time(1))", "23:59:59.5"),
        ("0x00FF27", "0x00ff27"),
        ("CAST(1 AS bit)", "1"),
        ("N'\u{e9}\u{1F980}'", "\u{e9}\u{1F980}"),
        (
            "CAST('A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11' AS uniqueidentifier)",
            "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11",
        ),
        ("CAST('<a/>' AS xml)", "<a/>"),
        ("CAST(12.5 AS money)", "12.5000"),
        ("NULL", "null"),
    ];
    let sql = format!(
        "SELECT {}",
        cases
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{} AS c{i}", c.0))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let set = last(&s, &sql).await;
    for ((expr, expected), got) in cases.iter().zip(&set.text()[0]) {
        assert_eq!(*expected, got.to_lowercase(), "{expr}");
    }
    assert_eq!(set.columns[1].db_type, "decimal(5,2)");
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn scripts_transactions_and_errors() {
    with_database(MS, |t| async move {
        let s = open(t.clone()).await.unwrap();
        let other = open(t).await.unwrap();
        let sets = ok(&s, "CREATE TABLE a (id int);\nGO\nCREATE PROCEDURE p AS SELECT 1 AS x; SELECT 2 AS y;\nGO\nEXEC p; INSERT INTO a VALUES (1), (2); UPDATE a SET id = 3 WHERE id = 1").await;
        assert_eq!(sets.last().unwrap().affected, 1);
        assert_eq!(sets[sets.len() - 2].affected, 2);
        ok(&s, "CREATE TABLE #tmp (n int); INSERT INTO #tmp VALUES (7)").await;
        assert_eq!(one(&s, "SELECT n FROM #tmp").await, "7");
        let set = last(&s, "SELECT * FROM a WHERE id = 99").await;
        assert_eq!((set.columns.len(), set.rows.len()), (1, 0));
        let e = run(&s, "SELECT nope").await.unwrap_err();
        assert!(e.message.contains("nope") && e.detail.as_deref().is_some_and(|d| d.contains("207")), "{e:?}");
        ok(&s, "BEGIN TRANSACTION; INSERT INTO a VALUES (5)").await;
        assert_eq!(one(&other, "SELECT count(*) FROM a WITH (READPAST)").await, "2");
        ok(&s, "ROLLBACK").await;
        assert_eq!(one(&other, "SELECT count(*) FROM a").await, "2");
        assert_eq!(code(run(&s, "DELETE FROM a").await), ErrorCode::ConfirmationRequired);
        assert_eq!(code(run(&s, "DROP TABLE a").await), ErrorCode::ConfirmationRequired);
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn pages_and_cancel() {
    let s = open(target(MS)).await.unwrap();
    let pid = one(&s, "SELECT @@SPID").await;
    let many = "SELECT a.object_id FROM sys.all_objects a CROSS JOIN sys.all_objects b CROSS JOIN sys.all_objects c";
    let mut r = start(&s, many, 100).await.unwrap();
    let mut sets = Vec::new();
    for page in 1..=2 {
        assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
        assert_eq!(sets[0].rows.len(), page * 100);
        r.handle.fetch_more().unwrap();
    }
    assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
    assert_eq!(one(&s, "SELECT @@SPID").await, pid);
    // Cancelling while the rows arrive keeps the connection, with its open transaction.
    ok(&s, "BEGIN TRANSACTION").await;
    for wait in [0, 20, 150, 400] {
        let mut r = start(&s, many, 0).await.unwrap();
        r.events.recv().await.unwrap();
        let reader = tokio::spawn(async move { while r.events.recv().await.is_some() {} });
        tokio::time::sleep(Duration::from_millis(wait)).await;
        r.handle.cancel().await;
        reader.await.unwrap();
        assert_eq!(
            one(&s, "SELECT CONCAT(@@SPID, '-', @@TRANCOUNT)").await,
            format!("{pid}-1"),
            "{wait}"
        );
    }
    ok(&s, "ROLLBACK").await;
    let since = Instant::now();
    assert!(since.elapsed() < Duration::from_secs(5));
    let mut r = start(&s, "WAITFOR DELAY '00:01:00'", 0).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    r.handle.cancel().await;
    assert!(since.elapsed() < Duration::from_secs(10));
    assert_eq!(
        code(r.read(&mut Vec::new()).await.map(|_| ())),
        ErrorCode::Cancelled
    );
    assert_eq!(one(&s, "SELECT @@SPID").await, pid);
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn edits_and_files() {
    with_database(MS, |t| async move {
        let db = t.database.clone().unwrap();
        let s = open(t.clone()).await.unwrap();
        let other = open(t).await.unwrap();
        ok(&s, "CREATE TABLE t (id int PRIMARY KEY, name nvarchar(100)); INSERT INTO t VALUES (1,'a'),(2,'b'),(3,'c')").await;
        // Readers do not wait for writers, as in the other databases.
        ok(&open(target(MS)).await.unwrap(), &format!("ALTER DATABASE {db} SET READ_COMMITTED_SNAPSHOT ON WITH ROLLBACK IMMEDIATE")).await;
        let _ = (run(&s, "SELECT 1").await, run(&other, "SELECT 1").await);
        edits_are_safe(&s, &other, &table(Some("dbo"), "t")).await;
        ok(&s, "CREATE TABLE a (id bigint PRIMARY KEY, d decimal(20,5), t nvarchar(max), b varbinary(max), q datetime2, f bit, u uniqueidentifier);
            SELECT * INTO b FROM a; SELECT * INTO c FROM a;
            INSERT INTO a VALUES (9223372036854775807, 1.10, N'x, \"\u{1F980}\"', 0x00ff, '2024-02-29 01:02:03.1234567', 1, 'A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11'), (2, NULL, 'l''a', 0x, NULL, 0, NULL)").await;
        let dir = tempfile::tempdir().unwrap();
        let all = |t: &str| format!("SELECT * FROM {t} ORDER BY id");
        let csv = dir.path().join("a.csv");
        assert_eq!(export(&s, "SELECT * FROM a", ExportFormat::Csv, &csv).await.unwrap(), 2);
        let options = import_of(&csv, table(Some("dbo"), "b"), &["id", "d", "t", "b", "q", "f", "u"]);
        assert_eq!(import(&s, &options).await.unwrap(), 2);
        assert_eq!(last(&s, &all("a")).await.rows, last(&s, &all("b")).await.rows);
        let sql = dir.path().join("a.sql");
        export(&s, "SELECT * FROM a", ExportFormat::Sql, &sql).await.unwrap();
        let text = std::fs::read_to_string(&sql).unwrap().replace("INTO [a]", "INTO [c]");
        ok(&s, &text).await;
        assert_eq!(last(&s, &all("a")).await.rows, last(&s, &all("c")).await.rows, "{text}");
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn read_only_and_introspection() {
    with_database(MS, |t| async move {
        let w = open(t.clone()).await.unwrap();
        ok(&w, "CREATE SCHEMA app;\nGO\nCREATE TABLE app.parent (id int PRIMARY KEY);
            CREATE TABLE app.[chi]]ld] (id int IDENTITY PRIMARY KEY, parent int REFERENCES app.parent, n nvarchar(20) NOT NULL DEFAULT 'x');
            CREATE UNIQUE INDEX nn ON app.[chi]]ld] (n, parent);\nGO\nCREATE VIEW app.vw AS SELECT * FROM app.parent;\nGO\nCREATE PROCEDURE app.p AS INSERT INTO app.parent VALUES (9)").await;
        assert!(w.children(&[]).await.unwrap().iter().any(|n| n.name == "app" && n.kind == DbNodeKind::Schema));
        let list = async |path: &[&str]| -> Vec<(String, String)> {
            let path: Vec<String> = ["app"].iter().chain(path).map(|p| (*p).to_owned()).collect();
            w.children(&path).await.unwrap().into_iter().map(|n| (n.name, n.detail.unwrap_or_default())).collect()
        };
        assert_eq!(list(&["tables"]).await.len(), 2);
        assert_eq!(list(&["views"]).await[0].0, "vw");
        assert_eq!(list(&["routines"]).await[0].0, "p");
        let columns = list(&["tables", "chi]ld", "columns"]).await;
        assert!(columns.len() == 3 && columns[2].1.contains("nvarchar(20)"), "{columns:?}");
        assert!(list(&["tables", "chi]ld", "indexes"]).await.iter().any(|i| i.0 == "nn"));
        assert!(list(&["tables", "chi]ld", "keys"]).await.iter().any(|k| k.1.contains("parent")));
        assert!(w.completion().await.unwrap().iter().any(|t| t.name == "chi]ld" && t.columns == ["id", "parent", "n"]));
        let child = table(Some("app"), "chi]ld");
        let ddl = w.ddl(&child).await.unwrap();
        confirmed(&w, "DROP TABLE app.[chi]]ld]", &["chi]ld"]).await.unwrap();
        run(&w, &ddl).await.unwrap_or_else(|e| panic!("{e:?}\n{ddl}"));
        assert!(w.ddl(&table(Some("app"), "vw")).await.unwrap().contains("VIEW"));
        let plan = w.explain("SELECT * FROM app.parent", false, CancellationToken::new()).await.unwrap();
        assert!(plan.contains("Index Scan"), "{plan}");
        assert_eq!(one(&w, "SELECT 1").await, "1");

        let s = open(DbTarget { read_only: true, ..t }).await.unwrap();
        for sql in ["INSERT INTO app.parent VALUES (2)", "EXEC app.p", "SELECT * INTO x FROM app.parent", "SELECT 1; DROP TABLE app.parent",
            "EXEC('DELETE FROM app.parent')", "sp_who", "DECLARE @a int; DELETE FROM app.parent"] {
            assert_eq!(code(run(&s, sql).await), ErrorCode::ReadOnly, "{sql}");
        }
        assert_eq!(one(&s, "SELECT count(*) FROM app.parent").await, "0");
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn connection_failures_are_clear() {
    let mut t = target(MS);
    t.password = Some(hostdeck_core::Secret::new("wrong"));
    assert_eq!(code(test_connection(t).await), ErrorCode::AuthFailed);
    // The server's certificate is self-signed.
    let secure = |tls| DbTarget { tls, ..target(MS) };
    test_connection(secure(TlsMode::Required)).await.unwrap();
    assert_eq!(
        code(test_connection(secure(TlsMode::VerifyFull)).await),
        ErrorCode::Network
    );
    let s = open(target(MS)).await.unwrap();
    let killer = open(target(MS)).await.unwrap();
    let pid = one(&s, "SELECT @@SPID").await;
    ok(&killer, &format!("KILL {pid}")).await;
    let _ = run(&s, "SELECT 1").await;
    assert_eq!(one(&s, "SELECT 1").await, "1");
}
