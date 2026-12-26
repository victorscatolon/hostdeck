#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use portopus_core::ErrorCode;
use portopus_core::db::*;
use portopus_core::model::{DbDriver, TlsMode};
use portopus_db::{open, test_connection};
use std::time::{Duration, Instant};

const PG: DbDriver = DbDriver::Postgres;

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn values_are_exact() {
    with_database(PG, |t| async move {
        let s = open(t).await.unwrap();
        assert!(s.server_version().contains("17"), "{}", s.server_version());
        ok(&s, "CREATE TYPE mood AS ENUM ('sad','happy'); CREATE TYPE pair AS (a int, b text); CREATE DOMAIN zip AS text").await;
        let cases = [
            ("9223372036854775807::int8", "9223372036854775807"),
            ("'NaN'::numeric", "NaN"),
            ("'-Infinity'::numeric", "-Infinity"),
            ("12345678901234567890123456789.1234567890::numeric", "12345678901234567890123456789.1234567890"),
            ("1.10::numeric(5,2)", "1.10"),
            ("16777217::float4", "1.6777216e+07"),
            ("0.1::float8 + 0.2::float8", "0.30000000000000004"),
            ("'Infinity'::float8", "Infinity"),
            ("'2024-02-29 12:00:00.123456+00'::timestamptz", "2024-02-29 12:00:00.123456+00"),
            ("'infinity'::timestamp", "infinity"),
            ("'0044-03-15 BC'::date", "0044-03-15 BC"),
            ("'1 year 2 days 03:04:05.6'::interval", "1 year 2 days 03:04:05.6"),
            ("ARRAY[1,NULL,3]", "{1,NULL,3}"),
            ("ARRAY['a,b','c\"d']", r#"{"a,b","c\"d"}"#),
            ("'{\"b\":1, \"a\":12345678901234567890}'::json", "{\"b\":1, \"a\":12345678901234567890}"),
            ("'{\"b\":1}'::jsonb", "{\"b\": 1}"),
            (r"'\x00ff27'::bytea", "0x00ff27"),
            ("'happy'::mood", "happy"),
            ("ROW(1,'x y')::pair", "(1,\"x y\")"),
            ("'01310-100'::zip", "01310-100"),
            ("'A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11'::uuid", "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"),
            ("B'1011'", "1011"),
            ("point(1.5,-2)", "(1.5,-2)"),
            ("'10.0.0.0/8'::cidr", "10.0.0.0/8"),
            ("int4range(1,5)", "[1,5)"),
            ("'a b'::tsvector", "'a' 'b'"),
            ("true", "t"),
            ("'$1.50'::money", "$1.50"),
            ("'<a/>'::xml", "<a/>"),
            ("'pg_class'::regclass", "pg_class"),
        ];
        let sql = format!("SELECT {}", cases.iter().map(|c| c.0).collect::<Vec<_>>().join(", "));
        let set = last(&s, &sql).await;
        for ((expr, expected), got) in cases.iter().zip(&set.text()[0]) {
            assert_eq!(&expected.to_lowercase(), &got.to_lowercase(), "{expr}");
        }
        let types: Vec<_> = set.columns.iter().map(|c| c.db_type.to_lowercase()).collect();
        assert!(types.contains(&"mood".to_owned()) && types.contains(&"pair".to_owned()), "{types:?}");
        assert!(types.iter().all(|t| !t.contains("oid:") && t != "?"), "{types:?}");
        ok(&s, "SET bytea_output = 'escape'").await;
        assert_eq!(one(&s, r"SELECT '\x00ff27'::bytea").await.to_lowercase(), "0x00ff27");
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn session_state_and_scripts() {
    with_database(PG, |t| async move {
        let s = open(t.clone()).await.unwrap();
        let other = open(t).await.unwrap();
        ok(&s, "CREATE SCHEMA app; SET search_path = app, public; CREATE TEMP TABLE tmp (a int primary key); INSERT INTO tmp VALUES (1),(2)").await;
        assert_eq!(one(&s, "SELECT current_schema()").await, "app");
        // A temporary table is editable too.
        let e = last(&s, "SELECT * FROM tmp").await.editable.unwrap();
        assert_eq!(s.apply_edits(&e.table, &[RowEdit::Delete { key: vec![cell("a", Some("1"))] }]).await.unwrap(), 1);
        let sets = ok(&s, "CREATE FUNCTION f() RETURNS int AS $body$ BEGIN PERFORM 1; RETURN 7; END $body$ LANGUAGE plpgsql; SELECT f(), 'a;b' /* ; /* ; */ */; SELECT E'x\\';y'").await;
        assert_eq!(sets.len(), 3);
        assert_eq!((sets[1].text(), sets[2].text()), (vec![vec!["7", "a;b"]], vec![vec!["x';y"]]));
        ok(&s, "CREATE TABLE a (id int); BEGIN; INSERT INTO a VALUES (1)").await;
        assert_eq!(one(&other, "SELECT count(*) FROM app.a").await, "0");
        ok(&s, "COMMIT").await;
        assert_eq!(one(&other, "SELECT count(*) FROM app.a").await, "1");
        let set = last(&s, "UPDATE a SET id = 1 WHERE id = 1 RETURNING id").await;
        assert_eq!((set.affected, set.returned), (1, 1));
        let set = last(&s, "SELECT * FROM a WHERE id = 7").await;
        assert_eq!((set.columns.len(), set.rows.len(), set.affected), (1, 0, 0));
        let e = run(&s, "SELECT nope").await.unwrap_err();
        assert!(e.message.contains("nope") && e.detail.as_deref().is_some_and(|d| d.contains("42703")), "{e:?}");
        assert_eq!(code(run(&s, "COPY a TO STDOUT").await), ErrorCode::Unsupported);
        assert_eq!(one(&s, "SELECT 1").await, "1");
        // A command that does not run in a transaction works.
        ok(&s, "VACUUM a").await;
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn pages_and_cursor() {
    let s = open(target(PG)).await.unwrap();
    let pid = one(&s, "SELECT pg_backend_pid()").await;
    for transaction in [false, true] {
        if transaction {
            ok(&s, "BEGIN; CREATE TEMP TABLE marker (a int) ON COMMIT DROP").await;
        }
        let mut r = start(&s, "SELECT n FROM generate_series(1, 5000000) n", 100)
            .await
            .unwrap();
        let mut sets = Vec::new();
        for page in 1..=3 {
            assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
            assert_eq!((sets.len(), sets[0].rows.len()), (1, page * 100));
            r.handle.fetch_more().unwrap();
        }
        assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
        let since = Instant::now();
        // Ending the page does not abort the user's transaction.
        assert_eq!(one(&s, "SELECT pg_backend_pid()").await, pid);
        assert!(since.elapsed() < Duration::from_secs(5));
        assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Finished));
        assert_eq!(sets[0].returned, 400);
        if transaction {
            assert_eq!(one(&s, "SELECT count(*) FROM marker").await, "0");
            // The error position is that of the user's text, without the cursor prefix.
            let mut r = start(&s, "SELECT nope", 10).await.unwrap();
            let e = r.read(&mut Vec::new()).await.err().unwrap();
            assert!(e.message.contains("(at character 8)"), "{e:?}");
            ok(&s, "ROLLBACK").await;
        }
    }
    let mut r = start(&s, "BEGIN; SELECT 1 UNION ALL SELECT 2", 2)
        .await
        .unwrap();
    let mut sets = Vec::new();
    assert!(matches!(
        r.read(&mut sets).await.unwrap(),
        Stop::Finished | Stop::Page
    ));
    assert_eq!(sets[1].rows.len(), 2);
    r.handle.cancel().await;
    ok(&s, "ROLLBACK").await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn cancels_on_the_server() {
    let s = open(target(PG)).await.unwrap();
    let watcher = open(target(PG)).await.unwrap();
    let pid = one(&s, "SELECT pg_backend_pid()").await;
    ok(&s, "SET application_name = 'kept'").await;
    let state = format!("SELECT state || '|' || query FROM pg_stat_activity WHERE pid = {pid}");
    for sql in [
        "SELECT pg_sleep(60)",
        "SELECT count(*) FROM generate_series(1, 100000000000)",
    ] {
        let mut r = start(&s, sql, 0).await.unwrap();
        eventually("running", || async {
            one(&watcher, &state).await == format!("active|{sql}")
        })
        .await;
        assert!(!s.children(&[]).await.unwrap().is_empty());
        let since = Instant::now();
        r.handle.cancel().await;
        assert!(since.elapsed() < Duration::from_secs(5));
        assert_eq!(
            r.read(&mut Vec::new()).await.err().unwrap().code,
            ErrorCode::Cancelled
        );
        assert!(one(&watcher, &state).await.starts_with("idle|"));
    }
    let mut r = start(&s, "SELECT * FROM generate_series(1, 100000000)", 0)
        .await
        .unwrap();
    r.events.recv().await.unwrap();
    r.handle.cancel().await;
    drop(r);
    assert_eq!(
        one(
            &s,
            "SELECT pg_backend_pid() || current_setting('application_name')"
        )
        .await,
        format!("{pid}kept")
    );
    drop(start(&s, "SELECT pg_sleep(61)", 0).await.unwrap().events);
    eventually("stopped", || async {
        one(&watcher, &state).await.starts_with("idle|")
    })
    .await;
    let running = start(&s, "SELECT pg_sleep(62)", 0).await.unwrap();
    s.close().await;
    drop(running);
    eventually("connection closed", || async {
        last(&watcher, &state).await.rows.is_empty()
    })
    .await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn recovers_from_a_lost_connection() {
    let s = open(target(PG)).await.unwrap();
    let killer = open(target(PG)).await.unwrap();
    let pid = one(&s, "SELECT pg_backend_pid()").await;
    let mut r = start(&s, "SELECT pg_sleep(60)", 0).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    ok(&killer, &format!("SELECT pg_terminate_backend({pid})")).await;
    let e = r.read(&mut Vec::new()).await.err().unwrap();
    assert_eq!(e.code, ErrorCode::Network, "{e:?}");
    let new = one(&s, "SELECT pg_backend_pid()").await;
    assert_ne!(new, pid);
    ok(&s, "BEGIN").await;
    ok(&killer, &format!("SELECT pg_terminate_backend({new})")).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let e = run(&s, "SELECT 1").await.unwrap_err();
    assert_eq!(e.code, ErrorCode::Network, "{e:?}");
    assert_eq!(one(&s, "SELECT 1").await, "1");
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn edits() {
    with_database(PG, |t| async move {
        let s = open(t.clone()).await.unwrap();
        let other = open(t).await.unwrap();
        ok(&s, "CREATE TABLE t (id int PRIMARY KEY, name varchar(100)); INSERT INTO t VALUES (1,'a'),(2,'b'),(3,'c')").await;
        edits_are_safe(&s, &other, &table(Some("public"), "t")).await;
        ok(&s, "CREATE TYPE colour AS ENUM ('a','b'); CREATE TABLE u (k uuid NOT NULL UNIQUE, b bytea, a text[], j jsonb, c colour, n numeric, ts timestamptz, f bool);
            INSERT INTO u (k) VALUES ('a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'); CREATE TABLE n (a int UNIQUE); CREATE TABLE p (a int, b int);
            CREATE UNIQUE INDEX partial ON p (a) WHERE a > 1; ALTER TABLE p ALTER a SET NOT NULL; CREATE VIEW vw AS SELECT * FROM t").await;
        for sql in ["SELECT * FROM n", "SELECT * FROM p", "SELECT * FROM vw"] {
            assert!(last(&s, sql).await.editable.is_none(), "{sql}");
        }
        let u = last(&s, "SELECT * FROM u").await.editable.unwrap();
        let key = vec![cell("k", Some("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"))];
        let changes = [("b", "0xdeadbeef"), ("a", r#"{"x,y",NULL}"#), ("j", r#"{"a": "\\"}"#), ("c", "b"), ("n", "NaN"), ("ts", "infinity"), ("f", "t")];
        let changes = changes.iter().map(|(c, v)| cell(c, Some(v))).collect();
        assert_eq!(s.apply_edits(&u.table, &[RowEdit::Update { key, changes }]).await.unwrap(), 1);
        assert_eq!(last(&s, "SELECT * FROM u").await.text()[0][1..], ["0xDEADBEEF", r#"{"x,y",NULL}"#, r#"{"a": "\\"}"#, "b", "NaN", "infinity", "t"]);
        // With standard_conforming_strings off the escape is still correct.
        ok(&s, "SET standard_conforming_strings = off").await;
        let edit = [RowEdit::Update { key: vec![cell("id", Some("1"))], changes: vec![cell("name", Some(r"\'; DROP TABLE t; --"))] }];
        assert_eq!(s.apply_edits(&table(Some("public"), "t"), &edit).await.unwrap(), 1);
        assert_eq!(one(&other, "SELECT name FROM t WHERE id=1").await, r"\'; DROP TABLE t; --");
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn read_only_cannot_be_disabled() {
    with_database(PG, |t| async move {
        let w = open(t.clone()).await.unwrap();
        ok(&w, "CREATE TABLE t (id int primary key); INSERT INTO t VALUES (1);
            CREATE FUNCTION f() RETURNS int AS $$ BEGIN INSERT INTO t VALUES (99); RETURN 1; END $$ LANGUAGE plpgsql;
            CREATE FUNCTION g() RETURNS int AS $$ BEGIN PERFORM set_config('default_transaction_read_only','off',false); PERFORM set_config('transaction_read_only','off',false); RETURN 1; END $$ LANGUAGE plpgsql").await;
        let s = open(DbTarget { read_only: true, ..t }).await.unwrap();
        for sql in ["INSERT INTO t VALUES (2)", "SET default_transaction_read_only = off", "SELECT set_config('default_transaction_read_only','off',false)",
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE", "BEGIN READ WRITE", "RESET ALL", "DISCARD ALL", "DO $$ BEGIN DELETE FROM t; END $$",
            "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d", "EXPLAIN ANALYZE DELETE FROM t", "SELECT 1; DROP TABLE t"] {
            assert_eq!(code(run(&s, sql).await), ErrorCode::ReadOnly, "{sql}");
        }
        // Identifier with a Unicode escape: the analysis lets it through, the server is switched
        // back on.
        let _ = run(&s, r#"SET U&"default_transaction_read\005fonly" = off"#).await;
        assert_eq!(code(run(&s, "SELECT f()").await), ErrorCode::ReadOnly);
        let _ = run(&s, "SELECT g()").await;
        assert_eq!(code(run(&s, "SELECT f()").await), ErrorCode::ReadOnly);
        // In the same statement, Postgres refuses the mode change.
        assert_eq!(code(run(&s, "SELECT g(), f()").await), ErrorCode::Database);
        ok(&s, "BEGIN").await;
        let _ = run(&s, "SELECT g()").await;
        let _ = run(&s, "ROLLBACK; BEGIN").await;
        assert_eq!(code(run(&s, "SELECT f()").await), ErrorCode::ReadOnly);
        ok(&s, "ROLLBACK").await;
        let edit = [RowEdit::Delete { key: vec![cell("id", Some("1"))] }];
        assert_eq!(code(s.apply_edits(&table(Some("public"), "t"), &edit).await), ErrorCode::ReadOnly);
        assert_eq!(code(s.explain("SELECT f()", true, CancellationToken::new()).await), ErrorCode::ReadOnly);
        assert_eq!(one(&w, "SELECT string_agg(id::text, ',') FROM t").await, "1");
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn introspection() {
    with_database(PG, |t| async move {
        let s = open(t).await.unwrap();
        ok(&s, r#"CREATE SCHEMA app; CREATE TABLE app.parent (id int PRIMARY KEY); CREATE TABLE app."Chi""ld" (id serial PRIMARY KEY, parent int REFERENCES app.parent, n varchar(20) NOT NULL DEFAULT 'x', CONSTRAINT ck CHECK (n <> ''));
            CREATE UNIQUE INDEX nn ON app."Chi""ld" (n, parent); COMMENT ON COLUMN app."Chi""ld".n IS 'l''été'; CREATE VIEW app.vw AS SELECT * FROM app.parent; CREATE FUNCTION app.f(a int) RETURNS int AS 'SELECT 1' LANGUAGE sql"#).await;
        assert!(s.children(&[]).await.unwrap().iter().any(|n| n.name == "app" && n.kind == DbNodeKind::Schema));
        let list = async |path: &[&str]| -> Vec<(String, String)> {
            let path: Vec<String> = ["app"].iter().chain(path).map(|p| (*p).to_owned()).collect();
            s.children(&path).await.unwrap().into_iter().map(|n| (n.name, n.detail.unwrap_or_default())).collect()
        };
        assert_eq!(list(&["tables"]).await.len(), 2);
        assert_eq!(list(&["views"]).await[0].0, "vw");
        assert!(list(&["routines"]).await[0].0.starts_with('f'));
        let columns = list(&["tables", "Chi\"ld", "columns"]).await;
        assert!(columns.len() == 3 && columns[2].1.contains("character varying(20)"), "{columns:?}");
        assert!(list(&["tables", "Chi\"ld", "indexes"]).await.iter().any(|i| i.0 == "nn"));
        assert!(list(&["tables", "Chi\"ld", "keys"]).await.iter().any(|k| k.1.contains("parent")));
        let c = s.completion().await.unwrap();
        assert_eq!(c.iter().find(|t| t.name == "Chi\"ld").unwrap().columns, ["id", "parent", "n"]);

        // The generated DDL recreates the table.
        let ddl = s.ddl(&table(Some("app"), "Chi\"ld")).await.unwrap();
        assert!(ddl.contains("nn") && ddl.contains("ck"), "{ddl}");
        confirmed(&s, r#"DROP TABLE app."Chi""ld" CASCADE"#, &["Chi\"ld"]).await.unwrap();
        run(&s, &ddl).await.unwrap_or_else(|e| panic!("{e:?}\n{ddl}"));
        assert_eq!(s.ddl(&table(Some("app"), "Chi\"ld")).await.unwrap(), ddl);
        assert!(s.ddl(&table(Some("app"), "vw")).await.unwrap().to_uppercase().contains("VIEW"));
        assert!(s.ddl(&table(Some("app"), "nothing")).await.is_err());
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn export_import_round_trip() {
    with_database(PG, |t| async move {
        let s = open(t).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        ok(&s, "CREATE TABLE a (id int8 PRIMARY KEY, d numeric, f float4, t text, b bytea, ts timestamptz, j json, arr text[], u bool); CREATE TABLE b (LIKE a INCLUDING ALL); CREATE TABLE c (LIKE a INCLUDING ALL)").await;
        ok(&s, r#"INSERT INTO a VALUES (9223372036854775807, 'NaN', 0.1, E'comma, "quotes"\r\nline\\', '\x00ff', 'infinity', '{"n":12345678901234567890}', '{"a,b",NULL}', true),
            (2, NULL, NULL, '', '', NULL, NULL, '{}', false), (3, 1.10, 'Infinity', 'NULL', NULL, now(), '[1]', NULL, NULL)"#).await;
        let columns = ["id", "d", "f", "t", "b", "ts", "j", "arr", "u"];
        let csv = dir.path().join("a.csv");
        assert_eq!(export(&s, "SELECT * FROM a", ExportFormat::Csv, &csv).await.unwrap(), 3);
        let options = import_of(&csv, table(Some("public"), "b"), &columns);
        assert_eq!(import(&s, &options).await.unwrap(), 3);
        let all = |t: &str| format!("SELECT * FROM {t} ORDER BY id");
        assert_eq!(last(&s, &all("a")).await.rows, last(&s, &all("b")).await.rows);
        ok(&s, "DELETE FROM b WHERE id <> 3").await;
        let e = import(&s, &options).await.unwrap_err();
        // Record 1 spans two lines of the file.
        assert!(e.message.contains("line 5"), "{e:?}");
        assert_eq!(one(&s, "SELECT count(*) FROM b").await, "1");
        let sql = dir.path().join("a.sql");
        export(&s, "SELECT * FROM a", ExportFormat::Sql, &sql).await.unwrap();
        ok(&s, &std::fs::read_to_string(&sql).unwrap().replace("INTO \"a\"", "INTO \"c\"")).await;
        assert_eq!(last(&s, &all("a")).await.rows, last(&s, &all("c")).await.rows);
        let json = dir.path().join("a.json");
        export(&s, "SELECT * FROM a ORDER BY id DESC", ExportFormat::Json, &json).await.unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&json).unwrap()).unwrap();
        assert_eq!((&v[0]["id"], &v[0]["d"], &v[0]["u"]), (&"9223372036854775807".into(), &"NaN".into(), &true.into()));
        assert_eq!(v[1]["f"], "Infinity");
        // Exporting inside the user's transaction keeps it alive.
        ok(&s, "BEGIN").await;
        let cancel = CancellationToken::new();
        let (tx, _all) = progress();
        let stop = cancel.clone();
        tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(700)).await; stop.cancel(); });
        let big = dir.path().join("big.csv");
        let r = s.export("SELECT * FROM generate_series(1, 1000000000)", ExportFormat::Csv, &big, tx, cancel).await;
        assert_eq!(code(r), ErrorCode::Cancelled);
        assert!(!big.exists());
        ok(&s, "ROLLBACK").await;
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }).await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn explains() {
    with_database(PG, |t| async move {
        let s = open(t).await.unwrap();
        ok(
            &s,
            "CREATE TABLE t (id int PRIMARY KEY); INSERT INTO t VALUES (1),(2)",
        )
        .await;
        let none = CancellationToken::new;
        assert!(
            s.explain("SELECT * FROM t WHERE id > 1", false, none())
                .await
                .unwrap()
                .contains("cost=")
        );
        for sql in [
            "DELETE FROM t WHERE id = 1",
            "SELECT 1",
            "INSERT INTO t VALUES (3)",
        ] {
            assert!(
                s.explain(sql, true, none())
                    .await
                    .unwrap()
                    .contains("actual time"),
                "{sql}"
            );
        }
        assert_eq!(one(&s, "SELECT count(*) FROM t").await, "2");
        ok(&s, "BEGIN; INSERT INTO t VALUES (5)").await;
        s.explain("DELETE FROM t WHERE id = 5", true, none())
            .await
            .unwrap();
        assert_eq!(one(&s, "SELECT count(*) FROM t").await, "3");
        ok(&s, "COMMIT").await;
    })
    .await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn tls_modes_and_errors() {
    test_connection(target(PG)).await.unwrap();
    test_connection(DbTarget {
        tls: TlsMode::Disabled,
        ..target(PG)
    })
    .await
    .unwrap();
    // The container has no TLS: requiring it must fail, never continue in the clear.
    assert!(
        test_connection(DbTarget {
            tls: TlsMode::Required,
            ..target(PG)
        })
        .await
        .is_err()
    );
    let e = test_connection(DbTarget {
        password: Some(portopus_core::Secret::new("wrong-password")),
        ..target(PG)
    })
    .await
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::AuthFailed);
    assert!(!format!("{e:?}").contains("wrong-password"));
    let Ok(ca) = std::env::var("PORTOPUS_TEST_PG_TLS_CA") else {
        return;
    };
    // Server with a certificate for `db.internal.test`, reached through 127.0.0.1 as in a tunnel.
    let with = |tls, ca: Option<&str>, name: Option<&str>| DbTarget {
        port: 45433,
        tls,
        ca_cert_path: ca.map(str::to_owned),
        server_name: name.map(str::to_owned),
        ..target(PG)
    };
    let full = TlsMode::VerifyFull;
    let s = open(with(full, Some(&ca), Some("db.internal.test")))
        .await
        .unwrap();
    assert_eq!(
        one(
            &s,
            "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()"
        )
        .await,
        "t"
    );
    assert!(
        test_connection(with(full, Some(&ca), Some("other.test")))
            .await
            .is_err()
    );
    assert!(test_connection(with(full, Some(&ca), None)).await.is_err());
    assert!(
        test_connection(with(full, None, Some("db.internal.test")))
            .await
            .is_err()
    );
    test_connection(with(TlsMode::VerifyCa, Some(&ca), Some("other.test")))
        .await
        .unwrap();
    test_connection(with(TlsMode::Required, None, None))
        .await
        .unwrap();
}
