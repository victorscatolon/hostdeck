#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use portopus_core::ErrorCode;
use portopus_core::db::*;
use portopus_core::model::DbDriver;
use portopus_db::{open, test_connection};
use std::time::{Duration, Instant};

const REDIS: DbDriver = DbDriver::Redis;

/// Each test has a database of its own.
fn own(n: u32) -> DbTarget {
    DbTarget {
        database: Some(n.to_string()),
        ..target(REDIS)
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn commands_and_tree() {
    let s = open(own(7)).await.unwrap();
    confirmed(&s, "FLUSHDB", &["FLUSHDB"]).await.unwrap();
    assert!(
        s.server_version().contains("Redis 8"),
        "{}",
        s.server_version()
    );
    let sets = ok(&s, "SET a \"it's \\xf0\\x9f\\xa6\\x80\"\nGET a\nHSET h x 1 y 2\nHGETALL h\nRPUSH l 1 2 3\nLRANGE l 0 -1\nZADD z 1.5 m\nZRANGE z 0 -1 WITHSCORES\nXADD s 1-1 f v\nXRANGE s - +\nGET nothing").await;
    assert_eq!(sets[1].text(), vec![vec!["it's \u{1F980}"]]);
    assert_eq!(sets[3].text(), vec![vec!["x", "1"], vec!["y", "2"]]);
    assert_eq!(sets[5].rows.len(), 3);
    assert_eq!(sets[7].text(), vec![vec!["m", "1.5"]]);
    assert_eq!(sets[9].text(), vec![vec!["1-1", "{\"f\":\"v\"}"]]);
    assert_eq!(sets[10].text(), vec![vec!["NULL"]]);
    let e = run(&s, "LPUSH a 1").await.unwrap_err();
    assert!(
        e.message.contains("WRONGTYPE") || e.detail.as_deref() == Some("WRONGTYPE"),
        "{e:?}"
    );
    assert_eq!(
        code(run(&s, "FLUSHALL").await),
        ErrorCode::ConfirmationRequired
    );
    assert_eq!(code(run(&s, "MONITOR").await), ErrorCode::Unsupported);
    assert!(
        s.children(&[])
            .await
            .unwrap()
            .iter()
            .any(|n| n.name == "db7")
    );
    let keys = s.children(&["db7".into(), "tables".into()]).await.unwrap();
    let found: Vec<_> = keys
        .iter()
        .map(|k| {
            (
                k.name.as_str(),
                k.detail.as_deref().unwrap(),
                k.has_children,
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("a", "string", false),
            ("h", "hash", false),
            ("l", "list", false),
            ("s", "stream", false),
            ("z", "zset", false)
        ]
    );
    let r = open(DbTarget {
        read_only: true,
        ..own(7)
    })
    .await
    .unwrap();
    for c in ["SET a 1", "FLUSHDB", "EVAL \"return 1\" 0"] {
        assert_eq!(code(run(&r, c).await), ErrorCode::ReadOnly, "{c}");
    }
    assert_eq!(one(&r, "EXISTS a").await, "1");
    confirmed(&s, "FLUSHDB", &["FLUSHDB"]).await.unwrap();
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn pages_and_cancel() {
    let s = open(own(8)).await.unwrap();
    confirmed(&s, "FLUSHDB", &["FLUSHDB"]).await.unwrap();
    let values: Vec<String> = (0..1000).map(|i| i.to_string()).collect();
    ok(&s, &format!("RPUSH l {}", values.join(" "))).await;
    let mut r = start(&s, "LRANGE l 0 -1", 100).await.unwrap();
    let mut sets = Vec::new();
    assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
    assert_eq!(sets[0].rows.len(), 100);
    // Leaving a page does not lose the state of the connection.
    ok(&s, "SELECT 9").await;
    let mut r = start(&s, "CONFIG GET *", 5).await.unwrap();
    assert!(matches!(r.read(&mut Vec::new()).await.unwrap(), Stop::Page));
    assert_eq!(one(&s, "LLEN l").await, "0");
    assert_eq!(one(&s, "SELECT 8").await, "OK");
    assert_eq!(one(&s, "LLEN l").await, "1000");
    let since = Instant::now();
    let mut r = start(&s, "BLPOP nothing 60", 0).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    r.handle.cancel().await;
    assert_eq!(
        code(r.read(&mut Vec::new()).await.map(|_| ())),
        ErrorCode::Cancelled
    );
    assert!(since.elapsed() < Duration::from_secs(5));
    // Still in the same database after connecting again.
    assert_eq!(one(&s, "LLEN l").await, "1000");
    confirmed(&s, "FLUSHDB", &["FLUSHDB"]).await.unwrap();
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn connection_failures_are_clear() {
    let mut t = target(REDIS);
    t.password = Some(portopus_core::Secret::new("wrong"));
    assert_eq!(code(test_connection(t).await), ErrorCode::AuthFailed);
    let mut t = target(REDIS);
    t.password = None;
    assert_eq!(code(test_connection(t).await), ErrorCode::AuthFailed);
    let mut t = target(REDIS);
    t.database = Some("999".into());
    assert!(test_connection(t).await.is_err());
}
