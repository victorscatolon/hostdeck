#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_core::ErrorCode;
use hostdeck_core::db::*;
use hostdeck_core::model::{DbDriver, TlsMode};
use hostdeck_db::{ExecuteRequest, open, test_connection};
use std::time::{Duration, Instant};

const MYSQL: DbDriver = DbDriver::Mysql;

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn values_are_exact() {
    with_database(MYSQL, |t| async move {
        let s = open(t).await.unwrap();
        assert!(s.server_version().contains("8.4"), "{}", s.server_version());
        ok(&s, "SET SESSION sql_mode = 'ALLOW_INVALID_DATES'").await;
        ok(&s, "CREATE TABLE v (id INT PRIMARY KEY, big BIGINT UNSIGNED, d DECIMAL(65,30), f FLOAT, g DOUBLE, dt DATETIME(6), day DATE,
            ts TIMESTAMP NULL, h TIME(3), y YEAR, b BLOB, bn BINARY(3), bits BIT(12), j JSON, e ENUM('á','b'), st SET('x','y'),
            geo POINT, c VARCHAR(20), tiny TINYINT(1))").await;
        ok(&s, r#"INSERT INTO v VALUES (1, 18446744073709551615, 12345678901234567890123456789012345.123456789012345678901234567890,
            16777217, 1.7976931348623157e308, '0000-00-00 00:00:00', '2023-02-31', '2024-02-29 23:59:59', '-838:59:59.000', 1901,
            X'00FF27', X'41', b'101010101010', '{"n": 12345678901234567890, "s": "é"}', 'á', 'x,y', POINT(1.5,-2), 'a\0b', 1)"#).await;
        ok(&s, "INSERT INTO v (id, f, g, dt) VALUES (2, 3.1415927, 0.1, '2024-01-01 10:00:00.123456')").await;
        let set = last(&s, "SELECT * FROM v ORDER BY id").await;
        let r = set.text();
        assert_eq!(r[0][..11], ["1", "18446744073709551615", "12345678901234567890123456789012345.123456789012345678901234567890",
            "16777216", "1.7976931348623157e308", "0000-00-00 00:00:00", "2023-02-31", "2024-02-29 23:59:59", "-838:59:59", "1901", "0x00FF27"]);
        assert_eq!(r[0][11..16], ["0x410000", "101010101010", r#"{"n": 12345678901234567890, "s": "é"}"#, "á", "x,y"]);
        assert!(r[0][16].starts_with("0x"), "{}", r[0][16]);
        assert_eq!(r[0][17..], ["a\0b", "1"]);
        assert_eq!(r[1][..7], ["2", "NULL", "NULL", "3.1415927", "0.1", "2024-01-01 10:00:00.123456", "NULL"]);
        // The round trip through text finds the same row.
        assert_eq!(one(&s, "SELECT COUNT(*) FROM v WHERE id=2 AND f = CAST('3.1415927' AS FLOAT)").await, "1");
        // Without FLOAT it goes through the text protocol; no type changes shape.
        let set = last(&s, "SELECT big, d, g, dt, day, bits, j, geo, NULL, 1.10, 'x' FROM v WHERE id=1").await;
        assert_eq!(set.text()[0][3], "0000-00-00 00:00:00.000000");
        assert_eq!(set.text()[0][5], "101010101010");
        assert_eq!(set.text()[0][9], "1.10");
        let kinds: Vec<_> = set.columns.iter().map(|c| c.kind).collect();
        assert_eq!(kinds[..4], [CellKind::Integer, CellKind::Decimal, CellKind::Float, CellKind::DateTime]);
        s.close().await;
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn session_state_and_scripts() {
    with_database(MYSQL, |t| async move {
        let s = open(t.clone()).await.unwrap();
        let other = open(t).await.unwrap();
        ok(&s, "SET @x = 41; CREATE TEMPORARY TABLE tmp (a INT); INSERT INTO tmp VALUES (1),(2)").await;
        assert_eq!(one(&s, "SELECT @x + 1").await, "42");
        assert_eq!(one(&s, "SELECT COUNT(*) FROM tmp").await, "2");
        ok(&s, "CREATE TABLE a (id INT PRIMARY KEY, v VARCHAR(50)); START TRANSACTION; INSERT INTO a VALUES (1,'x;y'),(2,'-- z')").await;
        assert_eq!(one(&other, "SELECT COUNT(*) FROM a").await, "0");
        ok(&s, "COMMIT").await;
        assert_eq!(one(&other, "SELECT COUNT(*) FROM a").await, "2");

        let sets = ok(&s, "DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1 AS one; SELECT id, v FROM a ORDER BY id; UPDATE a SET v='k' WHERE id=1; END$$\nDELIMITER ;\nCALL p(); SELECT 'end' -- comment ; here\n;").await;
        let shape: Vec<_> = sets.iter().map(|s| (s.columns.len(), s.rows.len())).collect();
        assert_eq!(shape, [(0, 0), (1, 1), (2, 2), (1, 1)]);
        assert!(sets.iter().all(|s| s.done));
        ok(&s, "CREATE TRIGGER tr BEFORE INSERT ON a FOR EACH ROW BEGIN IF NEW.id = 9 THEN SET NEW.v = 'nine'; END IF; END; INSERT INTO a (id) VALUES (9)").await;
        assert_eq!(one(&s, "SELECT v FROM a WHERE id=9").await, "nine");

        let set = last(&s, "UPDATE a SET v = 'w' WHERE id IN (1,2)").await;
        assert_eq!((set.affected, set.returned, set.columns.len()), (2, 0, 0));
        // Empty still shows the header.
        let set = last(&s, "SELECT id, v FROM a WHERE id = 777").await;
        assert_eq!((set.columns.len(), set.rows.len()), (2, 0));

        // Failure in the middle: what came before arrives, the rest does not run.
        let mut r = start(&s, "SELECT 1; SELECT nope; SELECT 3", 0).await.unwrap();
        let mut sets = Vec::new();
        let e = r.read(&mut sets).await.err().unwrap();
        assert_eq!((e.code, sets.len()), (ErrorCode::Database, 2));
        assert!(e.message.contains("nope") && e.detail.is_some(), "{e:?}");

        // The mode changes the lexing of the server and of the splitter.
        ok(&s, "SET sql_mode = 'NO_BACKSLASH_ESCAPES'").await;
        let sets = ok(&s, r"SELECT '\'; SELECT 2").await;
        assert_eq!((sets.len(), sets[0].text()[0][0]), (2, r"\"));
        s.close().await;
        other.close().await;
        assert_eq!(code(s.children(&[]).await), ErrorCode::Conflict);
    }).await;
}

const SERIES: &str = "SELECT a.n*1000+b.n*100+c.n*10+d.n AS n FROM
    (SELECT 0 n UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9) a,
    (SELECT 0 n UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9) b,
    (SELECT 0 n UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9) c,
    (SELECT 0 n UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9) d";

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn pages() {
    let s = open(target(MYSQL)).await.unwrap();
    ok(&s, "SET @kept = 7").await;
    let mut r = start(&s, SERIES, 100).await.unwrap();
    let mut sets = Vec::new();
    for page in 1..=3 {
        assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
        assert_eq!(sets[0].rows.len(), page * 100);
        r.handle.fetch_more().unwrap();
        assert_eq!(code(r.handle.fetch_more()), ErrorCode::Conflict);
    }
    assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
    // A new execution ends the idle result without losing the session.
    assert_eq!(one(&s, "SELECT @kept").await, "7");
    assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Finished));
    assert_eq!((sets[0].returned, sets[0].done), (400, true));
    assert_eq!(code(r.handle.fetch_more()), ErrorCode::Conflict);
    // An exact page does not announce a continuation.
    let mut r = start(&s, "SELECT 1 UNION ALL SELECT 2", 2).await.unwrap();
    assert!(matches!(
        r.read(&mut Vec::new()).await.unwrap(),
        Stop::Finished
    ));
    s.close().await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn cancels_on_the_server() {
    let s = open(target(MYSQL)).await.unwrap();
    let watcher = open(target(MYSQL)).await.unwrap();
    let id = one(&s, "SELECT CONNECTION_ID()").await;
    ok(&s, "SET @kept = 7").await;
    let state = format!(
        "SELECT CONCAT(command,'|',COALESCE(info,'')) FROM information_schema.processlist WHERE id={id}"
    );
    for sql in [
        "SELECT SLEEP(60)",
        &format!("SELECT COUNT(*) FROM ({SERIES}) x, ({SERIES}) y, ({SERIES}) z"),
    ] {
        let mut r = start(&s, sql, 0).await.unwrap();
        eventually("running", || async {
            one(&watcher, &state).await.starts_with("Query|SELECT")
        })
        .await;
        assert_eq!(code(run(&s, "SELECT 1").await), ErrorCode::Conflict);
        // The tree responds while the query runs.
        let since = Instant::now();
        assert!(!s.children(&[]).await.unwrap().is_empty());
        assert!(since.elapsed() < Duration::from_secs(3));
        let since = Instant::now();
        r.handle.cancel().await;
        assert!(
            since.elapsed() < Duration::from_secs(5),
            "{:?}",
            since.elapsed()
        );
        assert_eq!(
            r.read(&mut Vec::new()).await.err().unwrap().code,
            ErrorCode::Cancelled
        );
        assert!(one(&watcher, &state).await.starts_with("Sleep|"));
    }
    assert_eq!(
        one(&s, "SELECT CONCAT(CONNECTION_ID(), '/', @kept)").await,
        format!("{id}/7")
    );
    // Dropping the receiver also interrupts.
    drop(start(&s, "SELECT SLEEP(61)", 0).await.unwrap().events);
    eventually("stopped", || async {
        one(&watcher, &state).await.starts_with("Sleep|")
    })
    .await;
    // Cancelling in the middle of a large result preserves the session.
    let mut r = start(
        &s,
        &format!("SELECT x.n, y.n FROM ({SERIES}) x, ({SERIES}) y"),
        0,
    )
    .await
    .unwrap();
    r.events.recv().await.unwrap();
    r.handle.cancel().await;
    drop(r);
    assert_eq!(one(&s, "SELECT CONNECTION_ID()").await, id);
    s.close().await;
    eventually("connection closed", || async {
        last(&watcher, &state).await.rows.is_empty()
    })
    .await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn recovers_from_a_lost_connection() {
    let s = open(target(MYSQL)).await.unwrap();
    let killer = open(target(MYSQL)).await.unwrap();
    let id = one(&s, "SELECT CONNECTION_ID()").await;
    let mut r = start(&s, "SELECT SLEEP(60)", 0).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    ok(&killer, &format!("KILL {id}")).await;
    let e = r.read(&mut Vec::new()).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::Network, "{e:?}");
    let new = one(&s, "SELECT CONNECTION_ID()").await;
    assert_ne!(new, id);
    // Killed while idle: the first execution reports it, the next one already uses another
    // connection.
    ok(&killer, &format!("KILL {new}")).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let e = run(&s, "SELECT 1").await.unwrap_err();
    assert_eq!(e.code, ErrorCode::Network, "{e:?}");
    assert_eq!(one(&s, "SELECT 1").await, "1");
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn edits() {
    with_database(MYSQL, |t| async move {
        let db = t.database.clone().unwrap();
        let s = open(t.clone()).await.unwrap();
        let other = open(t).await.unwrap();
        ok(&s, "CREATE TABLE t (id INT PRIMARY KEY, name VARCHAR(100)); INSERT INTO t VALUES (1,'a'),(2,'b'),(3,'c')").await;
        edits_are_safe(&s, &other, &table(Some(&db), "t")).await;
        // A value that is too long is an error, not a silent truncation, even without strict mode
        // in the session.
        ok(&s, "SET sql_mode=''").await;
        let long = "x".repeat(101);
        let edit = [RowEdit::Update { key: vec![cell("id", Some("1"))], changes: vec![cell("name", Some(&long))] }];
        assert_eq!(code(s.apply_edits(&table(Some(&db), "t"), &edit).await), ErrorCode::Database);
        assert_eq!(one(&s, "SELECT @@sql_mode").await, "");

        ok(&s, "CREATE TABLE u (a BIGINT UNSIGNED NOT NULL, b BLOB, c BIT(9), j JSON, UNIQUE KEY (a)); INSERT INTO u VALUES (18446744073709551615, X'00', b'1', '{}');
            CREATE TABLE n (a INT, UNIQUE KEY (a)); CREATE TABLE m (id INT PRIMARY KEY) ENGINE=MyISAM; INSERT INTO m VALUES (1),(2)").await;
        assert!(last(&s, "SELECT * FROM n").await.editable.is_none());
        let u = last(&s, "SELECT * FROM u").await.editable.unwrap();
        let key = vec![cell("a", Some("18446744073709551615"))];
        let changes = vec![cell("b", Some("0xDEADBEEF")), cell("c", Some("100000001")), cell("j", Some(r#"{"a":"\"\\"}"#))];
        assert_eq!(s.apply_edits(&u.table, &[RowEdit::Update { key, changes }]).await.unwrap(), 1);
        assert_eq!(last(&s, "SELECT * FROM u").await.text()[0], ["18446744073709551615", "0xDEADBEEF", "100000001", r#"{"a": "\"\\"}"#]);
        let del = |i: &str| RowEdit::Delete { key: vec![cell("id", Some(i))] };
        assert_eq!(code(s.apply_edits(&table(Some(&db), "m"), &[del("1"), del("2")]).await), ErrorCode::Unsupported);
        assert_eq!(s.apply_edits(&table(Some(&db), "m"), &[del("1")]).await.unwrap(), 1);
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn read_only_cannot_be_disabled() {
    with_database(MYSQL, |t| async move {
        let w = open(t.clone()).await.unwrap();
        ok(&w, "CREATE TABLE t (id INT PRIMARY KEY); INSERT INTO t VALUES (1);
            CREATE FUNCTION f() RETURNS INT DETERMINISTIC MODIFIES SQL DATA BEGIN INSERT INTO t VALUES (99); RETURN 1; END;
            CREATE FUNCTION g() RETURNS INT DETERMINISTIC BEGIN SET SESSION transaction_read_only = 0; RETURN 1; END").await;
        let db = t.database.clone().unwrap();
        let s = open(DbTarget { read_only: true, ..t }).await.unwrap();
        for sql in ["INSERT INTO t VALUES (2)", "SET SESSION transaction_read_only=0", "SET @@tx_read_only=0", "START TRANSACTION READ WRITE",
            "SELECT 1; DELETE FROM t WHERE id=1", "/*!80000 DELETE FROM t WHERE id=1 */", "CREATE TABLE z (a INT)", "CALL x()"] {
            assert_eq!(code(run(&s, sql).await), ErrorCode::ReadOnly, "{sql}");
        }
        // What the analysis does not see, the server refuses.
        assert_eq!(code(run(&s, "SELECT f()").await), ErrorCode::ReadOnly);
        let _ = run(&s, "SELECT g()").await;
        assert_eq!(code(run(&s, "SELECT f()").await), ErrorCode::ReadOnly);
        ok(&s, "START TRANSACTION").await;
        assert_eq!(code(run(&s, "SELECT f()").await), ErrorCode::ReadOnly);
        ok(&s, "ROLLBACK").await;
        let edit = [RowEdit::Delete { key: vec![cell("id", Some("1"))] }];
        assert_eq!(code(s.apply_edits(&table(Some(&db), "t"), &edit).await), ErrorCode::ReadOnly);
        assert_eq!(code(s.explain("SELECT f()", true, CancellationToken::new()).await), ErrorCode::ReadOnly);
        assert_eq!(one(&s, "SELECT GROUP_CONCAT(id) FROM t").await, "1");
        assert_eq!(one(&w, "SELECT GROUP_CONCAT(id) FROM t").await, "1");
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn danger_needs_confirmation() {
    with_database(MYSQL, |t| async move {
        let s = open(t).await.unwrap();
        ok(&s, "CREATE TABLE t (id INT); INSERT INTO t VALUES (1)").await;
        assert_eq!(
            code(run(&s, "DELETE FROM t WHERE 1=1").await),
            ErrorCode::ConfirmationRequired
        );
        assert_eq!(
            code(confirmed(&s, "DELETE FROM t", &["x"]).await),
            ErrorCode::ConfirmationRequired
        );
        assert_eq!(one(&s, "SELECT COUNT(*) FROM t").await, "1");
        assert_eq!(
            confirmed(&s, "DELETE FROM t", &["t"]).await.unwrap()[0].affected,
            1
        );
        assert!(s.inspect("FROB x", false).is_empty() && s.inspect("FROB x", true).len() == 1);
        let (tx, _rx) = tokio::sync::mpsc::channel(4);
        let request = ExecuteRequest {
            sql: "FROB x".into(),
            production: true,
            ..ExecuteRequest::default()
        };
        assert_eq!(
            s.execute(request, tx).await.err().unwrap().code,
            ErrorCode::ConfirmationRequired
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn introspection() {
    with_database(MYSQL, |t| async move {
        let db = t.database.clone().unwrap();
        let s = open(t).await.unwrap();
        ok(&s, "CREATE TABLE parent (id INT PRIMARY KEY); CREATE TABLE `chi``ld` (id INT NOT NULL AUTO_INCREMENT, parent INT, n VARCHAR(20) NOT NULL DEFAULT 'x', PRIMARY KEY (id), UNIQUE KEY nn (n, parent), CONSTRAINT fk FOREIGN KEY (parent) REFERENCES parent (id));
            CREATE VIEW vw AS SELECT * FROM parent; CREATE PROCEDURE p() SELECT 1").await;
        assert!(s.children(&[]).await.unwrap().iter().any(|n| n.name == db && n.kind == DbNodeKind::Database));
        let list = async |path: &[&str]| -> Vec<(String, String)> {
            let path: Vec<String> = [db.as_str()].iter().chain(path).map(|p| (*p).to_owned()).collect();
            s.children(&path).await.unwrap().into_iter().map(|n| (n.name, n.detail.unwrap_or_default())).collect()
        };
        assert_eq!(list(&[]).await.len(), 3);
        let names: Vec<_> = list(&["tables"]).await.into_iter().map(|n| n.0).collect();
        assert_eq!(names, ["chi`ld", "parent"]);
        assert_eq!(list(&["views"]).await[0].0, "vw");
        assert_eq!(list(&["routines"]).await[0].0, "p");
        let columns = list(&["tables", "chi`ld", "columns"]).await;
        assert_eq!(columns.len(), 3);
        assert!(columns[2].1.contains("varchar(20)"), "{columns:?}");
        let indexes = list(&["tables", "chi`ld", "indexes"]).await;
        assert!(indexes.iter().any(|i| i.0 == "nn" && i.1.contains("n, parent")), "{indexes:?}");
        let keys = list(&["tables", "chi`ld", "keys"]).await;
        assert!(keys.iter().any(|k| k.0 == "fk" && k.1.contains("parent")), "{keys:?}");
        assert_eq!(code(s.children(&[db.clone(), "nothing".into()]).await), ErrorCode::InvalidInput);
        let c = s.completion().await.unwrap();
        assert_eq!(c.iter().find(|t| t.name == "chi`ld").unwrap().columns, ["id", "parent", "n"]);
        assert!(s.ddl(&table(Some(&db), "chi`ld")).await.unwrap().starts_with("CREATE TABLE `chi``ld`"));
        assert!(s.ddl(&table(Some(&db), "vw")).await.unwrap().contains("VIEW"));
        assert!(s.ddl(&table(Some(&db), "nothing")).await.is_err());
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn export_import_round_trip() {
    with_database(MYSQL, |t| async move {
        let db = t.database.clone().unwrap();
        let s = open(t).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        ok(&s, "CREATE TABLE a (id BIGINT UNSIGNED PRIMARY KEY, d DECIMAL(40,20), f FLOAT, t TEXT, b BLOB, dt DATETIME(6), j JSON, bt BIT(3)); CREATE TABLE b LIKE a").await;
        ok(&s, r#"INSERT INTO a VALUES (18446744073709551615, 1.23456789012345678901, 16777217, 'comma, "quotes"
line\\ \'x\'', X'00FF', '2024-01-02 03:04:05.678901', '{"n":12345678901234567890}', b'101'), (2, NULL, NULL, '', '', NULL, NULL, NULL), (3, 0, 0.1, 'NULL', X'41', NULL, '[1]', b'0')"#).await;
        let columns = ["id", "d", "f", "t", "b", "dt", "j", "bt"];
        let csv = dir.path().join("a.csv");
        assert_eq!(export(&s, "SELECT * FROM a", ExportFormat::Csv, &csv).await.unwrap(), 3);
        let options = import_of(&csv, table(Some(&db), "b"), &columns);
        assert_eq!(import(&s, &options).await.unwrap(), 3);
        let all = |t: &str| format!("SELECT * FROM {t} ORDER BY id");
        assert_eq!(last(&s, &all("a")).await.rows, last(&s, &all("b")).await.rows);
        // Repeating the import fails on the right line and leaves nothing behind.
        ok(&s, "DELETE FROM b WHERE id <> 3").await;
        let e = import(&s, &options).await.unwrap_err();
        assert!(e.message.contains("line 3"), "{e:?}");
        assert_eq!(one(&s, "SELECT COUNT(*) FROM b").await, "1");

        let sql = dir.path().join("a.sql");
        export(&s, "SELECT * FROM a", ExportFormat::Sql, &sql).await.unwrap();
        let script = std::fs::read_to_string(&sql).unwrap().replace("INTO `a`", "INTO `c`");
        ok(&s, "CREATE TABLE c LIKE a").await;
        ok(&s, &script).await;
        assert_eq!(last(&s, &all("a")).await.rows, last(&s, &all("c")).await.rows);

        let json = dir.path().join("a.json");
        export(&s, "SELECT * FROM a ORDER BY id DESC", ExportFormat::Json, &json).await.unwrap();
        let text = std::fs::read_to_string(&json).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v[0]["id"], "18446744073709551615");
        assert_eq!(v[0]["d"], "1.23456789012345678901");
        assert_eq!(v[0]["j"], r#"{"n": 12345678901234567890}"#);
        assert_eq!(v[1]["j"], serde_json::json!([1]));
        // A failure does not touch the file that already existed.
        assert!(export(&s, "SELECT nope FROM a", ExportFormat::Json, &json).await.is_err());
        assert!(export(&s, "DELETE FROM a", ExportFormat::Json, &json).await.is_err());
        assert_eq!(std::fs::read_to_string(&json).unwrap(), text);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn explains() {
    with_database(MYSQL, |t| async move {
        let s = open(t).await.unwrap();
        ok(
            &s,
            "CREATE TABLE t (id INT PRIMARY KEY); INSERT INTO t VALUES (1),(2)",
        )
        .await;
        let none = CancellationToken::new;
        let plan = s
            .explain("SELECT * FROM t WHERE id > 1", false, none())
            .await
            .unwrap();
        assert!(plan.contains('t') && plan.len() > 20, "{plan}");
        let plan = s
            .explain("SELECT * FROM t WHERE id > 1", true, none())
            .await
            .unwrap();
        assert!(plan.contains("actual time"), "{plan}");
        s.explain("DELETE FROM t WHERE id = 1", false, none())
            .await
            .unwrap();
        let _ = s.explain("DELETE FROM t WHERE id = 1", true, none()).await;
        assert_eq!(one(&s, "SELECT COUNT(*) FROM t").await, "2");
        assert_eq!(
            code(s.explain("SELECT 1; SELECT 2", false, none()).await),
            ErrorCode::InvalidInput
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn tls_modes_and_errors() {
    let cipher = "SELECT VARIABLE_VALUE FROM performance_schema.session_status WHERE VARIABLE_NAME='Ssl_cipher'";
    for (mode, encrypted) in [
        (TlsMode::Disabled, false),
        (TlsMode::Preferred, true),
        (TlsMode::Required, true),
    ] {
        let s = open(DbTarget {
            tls: mode,
            ..target(MYSQL)
        })
        .await
        .unwrap();
        assert_eq!(!one(&s, cipher).await.is_empty(), encrypted, "{mode:?}");
        s.close().await;
    }
    let with = |tls, ca: Option<String>, name: Option<&str>| DbTarget {
        tls,
        ca_cert_path: ca,
        server_name: name.map(str::to_owned),
        ..target(MYSQL)
    };
    // The container's certificate is self-signed: strict modes must refuse it.
    assert!(
        test_connection(with(TlsMode::VerifyFull, None, None))
            .await
            .is_err()
    );
    assert_eq!(
        code(test_connection(with(TlsMode::VerifyCa, None, None)).await),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(test_connection(with(TlsMode::VerifyCa, Some("Z:/nothing.pem".into()), None)).await),
        ErrorCode::NotFound
    );
    if let Ok(ca) = std::env::var("HOSTDECK_TEST_MYSQL_CA") {
        test_connection(with(
            TlsMode::VerifyCa,
            Some(ca.clone()),
            Some("db.example"),
        ))
        .await
        .unwrap();
        assert!(
            test_connection(with(TlsMode::VerifyFull, Some(ca), Some("db.example")))
                .await
                .is_err()
        );
    }
    assert!(
        test_connection(target(MYSQL))
            .await
            .unwrap()
            .contains("MySQL")
    );
    let e = test_connection(DbTarget {
        password: Some(hostdeck_core::Secret::new("wrong-password")),
        ..target(MYSQL)
    })
    .await
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::AuthFailed, "{e:?}");
    assert!(!format!("{e:?}").contains("wrong-password"));
    assert_eq!(
        code(
            test_connection(DbTarget {
                port: 1,
                ..target(MYSQL)
            })
            .await
        ),
        ErrorCode::Network
    );
}
