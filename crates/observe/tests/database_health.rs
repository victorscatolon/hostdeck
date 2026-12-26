//! The health queries in the read-only session of `portopus-db`.
#![allow(clippy::unwrap_used, clippy::panic)]
use portopus_core::db::{DbTarget, QueryEvent};
use portopus_core::model::{DbDriver, TlsMode};
use portopus_core::{Error, ErrorCode, Secret};
use portopus_db::{DbSession, ExecuteRequest, open};
use portopus_observe::database::health_queries;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

type Table = (Vec<String>, Vec<Vec<Option<String>>>);

fn target(driver: DbDriver, user: &str, password: &str, database: &str) -> DbTarget {
    DbTarget {
        connection_id: "test".into(),
        driver,
        address: "127.0.0.1".into(),
        port: match driver {
            DbDriver::Mysql => 43306,
            DbDriver::Sqlserver => 41433,
            DbDriver::Clickhouse => 48123,
            _ => 45432,
        },
        server_name: None,
        username: user.into(),
        password: Some(Secret::new(password)),
        database: Some(database.into()),
        file_path: None,
        tls: TlsMode::Preferred,
        ca_cert_path: None,
        read_only: true,
    }
}

async fn run(session: &Arc<dyn DbSession>, sql: &str) -> Result<Table, Error> {
    let (tx, mut events) = mpsc::channel(8);
    let request = ExecuteRequest {
        sql: sql.into(),
        page_size: 100,
        ..ExecuteRequest::default()
    };
    let _running = session.execute(request, tx).await?;
    let (mut names, mut all) = (Vec::new(), Vec::new());
    while let Some(event) = tokio::time::timeout(Duration::from_secs(60), events.recv())
        .await
        .unwrap()
    {
        match event {
            QueryEvent::Columns { columns, .. } => {
                names = columns.into_iter().map(|c| c.name).collect();
            }
            QueryEvent::Rows { rows, .. } => all.extend(rows),
            QueryEvent::Failed { error, .. } => return Err(error),
            QueryEvent::Finished => break,
            _ => {}
        }
    }
    Ok((names, all))
}

fn sql(driver: DbDriver, id: &str) -> &'static str {
    health_queries(driver)
        .iter()
        .find(|q| q.id == id)
        .unwrap()
        .sql
}

/// Runs them all and checks that the numbers are numbers.
async fn all_answer(target: DbTarget) {
    let driver = target.driver;
    let session = open(target).await.unwrap();
    for q in health_queries(driver) {
        let (columns, rows) = run(&session, q.sql)
            .await
            .unwrap_or_else(|e| panic!("{}: {e:?}", q.id));
        println!("{} {columns:?} {:?}", q.id, rows.first());
        let number = [
            "connections",
            "activeQueries",
            "databaseSize",
            "cacheHitRatio",
        ];
        if number.contains(&q.id) {
            assert_eq!(rows.len(), 1, "{}", q.id);
            let value = rows[0][0].as_deref().unwrap_or_else(|| panic!("{}", q.id));
            assert!(value.parse::<f64>().unwrap() >= 0.0, "{}: {value}", q.id);
        }
    }
    session.close().await;
}

/// A long query in one session is seen by the other.
async fn sees_a_slow_query(target: DbTarget, sleep: &'static str) {
    let driver = target.driver;
    let (watcher, busy) = (
        open(target.clone()).await.unwrap(),
        open(target).await.unwrap(),
    );
    let running = tokio::spawn(async move {
        let _ = run(&busy, sleep).await;
        busy.close().await;
    });
    tokio::time::sleep(Duration::from_millis(6500)).await;
    let (_, rows) = run(&watcher, sql(driver, "slowQueries")).await.unwrap();
    assert!(
        rows.iter()
            .any(|r| r.last().unwrap().as_deref().unwrap().contains(sleep)),
        "{rows:?}"
    );
    let (_, rows) = run(&watcher, sql(driver, "activeQueries")).await.unwrap();
    assert_ne!(rows[0][0].as_deref(), Some("0"));
    running.await.unwrap();
    watcher.close().await;
}

#[tokio::test]
async fn sqlite_size_in_a_read_only_session() {
    let path = std::env::temp_dir().join(format!("portopus-health-{}.db", std::process::id()));
    let of = |path: &Path, read_only| DbTarget {
        file_path: Some(path.to_str().unwrap().into()),
        password: None,
        database: None,
        read_only,
        ..target(DbDriver::Sqlite, "", "", "")
    };
    std::fs::write(&path, "").unwrap();
    let writer = open(of(&path, false)).await.unwrap();
    run(&writer, "CREATE TABLE t (a)").await.unwrap();
    writer.close().await;
    all_answer(of(&path, true)).await;
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn mysql() {
    let root = target(DbDriver::Mysql, "root", "portopus-test", "portopus");
    all_answer(root.clone()).await;
    sees_a_slow_query(root, "SELECT SLEEP(9)").await;
}

/// `deck` only has privileges on its database.
#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn mysql_without_privileges_fails_instead_of_showing_a_part() {
    let of = |database| target(DbDriver::Mysql, "deck", "deck-test", database);
    let session = open(of("portopus")).await.unwrap();
    for id in [
        "connections",
        "activeQueries",
        "slowQueries",
        "locks",
        "replicationLag",
        "cacheHitRatio",
    ] {
        let e = run(&session, sql(DbDriver::Mysql, id)).await.unwrap_err();
        println!("{id}: {}", e.message);
        assert!(
            matches!(e.code, ErrorCode::Database | ErrorCode::PermissionDenied),
            "{id}: {e:?}"
        );
        assert!(e.message.contains("privilege"), "{id}: {e:?}");
    }
    for id in ["databaseSize", "largestTables"] {
        run(&session, sql(DbDriver::Mysql, id)).await.unwrap();
    }
    session.close().await;
    let session = open(of("information_schema")).await.unwrap();
    for id in ["databaseSize", "largestTables"] {
        let e = run(&session, sql(DbDriver::Mysql, id)).await.unwrap_err();
        println!("{id}: {}", e.message);
        assert_eq!(e.code, ErrorCode::Database, "{id}: {e:?}");
        assert!(e.message.contains("needs_select"), "{id}: {e:?}");
    }
    session.close().await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn postgres() {
    let deck = target(DbDriver::Postgres, "deck", "deck-test", "portopus");
    all_answer(deck.clone()).await;
    sees_a_slow_query(deck, "SELECT pg_sleep(9)").await;
}

/// `pg_database_owner` is a role without `pg_read_all_stats`, and here it stands for a user like that.
#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn postgres_without_privileges_fails_instead_of_showing_a_part() {
    let deck = target(DbDriver::Postgres, "deck", "deck-test", "portopus");
    let session = open(deck).await.unwrap();
    for id in ["activeQueries", "slowQueries", "locks", "replicationLag"] {
        let sql = sql(DbDriver::Postgres, id).replace("current_user", "'pg_database_owner'::name");
        let e = run(&session, &sql).await.unwrap_err();
        println!("{id}: {}", e.message);
        assert_eq!(e.code, ErrorCode::Database, "{id}: {e:?}");
        assert!(
            e.message.contains("needs the role pg_read_all_stats"),
            "{id}: {e:?}"
        );
    }
    session.close().await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn sqlserver() {
    all_answer(target(
        DbDriver::Sqlserver,
        "sa",
        "Deck-test-2026",
        "master",
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn clickhouse() {
    all_answer(target(
        DbDriver::Clickhouse,
        "deck",
        "deck-test",
        "portopus",
    ))
    .await;
}
