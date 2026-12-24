#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use hostdeck_core::ErrorCode;
use hostdeck_core::db::*;
use hostdeck_core::model::DbDriver;
use hostdeck_db::{open, test_connection};
use std::time::{Duration, Instant};

const MONGO: DbDriver = DbDriver::Mongodb;

fn own() -> DbTarget {
    DbTarget {
        database: Some(unique("hd")),
        ..target(MONGO)
    }
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn documents_and_errors() {
    let t = own();
    let db = t.database.clone().unwrap();
    let s = open(t.clone()).await.unwrap();
    assert!(
        s.server_version().contains("MongoDB 8"),
        "{}",
        s.server_version()
    );
    let sets = ok(&s, "db.a.insertMany([{_id: 1, n: NumberLong('9007199254740993'), d: NumberDecimal('1.10')}, {_id: 2, s: 'it\\'s \u{1F980}', l: [1, {b: 1, a: 2}], t: ISODate('2024-02-29')}]); db.a.updateMany({_id: 2}, {$set: {x: null}})\ndb.a.find({}).sort({_id: 1})").await;
    assert_eq!((sets.len(), sets[0].affected, sets[1].affected), (3, 2, 1));
    let names: Vec<&str> = sets[2].columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["_id", "s", "l", "t", "x", "n", "d"]);
    assert_eq!(
        sets[2].text(),
        vec![
            vec![
                "1",
                "NULL",
                "NULL",
                "NULL",
                "NULL",
                "9007199254740993",
                "1.10"
            ],
            vec![
                "2",
                "it's \u{1F980}",
                "[1,{\"b\":1,\"a\":2}]",
                "2024-02-29T00:00:00Z",
                "NULL",
                "NULL",
                "NULL"
            ],
        ]
    );
    assert_eq!(one(&s, "db.a.countDocuments({_id: {$gt: 1}})").await, "1");
    assert_eq!(
        one(
            &s,
            "db.a.aggregate([{$group: {_id: null, n: {$sum: '$_id'}}}, {$project: {_id: 0}}])"
        )
        .await,
        "3"
    );
    let e = run(&s, "db.a.find({$nope: 1})").await.unwrap_err();
    assert!(e.message.contains("$nope"), "{e:?}");
    let e = run(&s, "db.a.insertOne({_id: 1})").await.unwrap_err();
    assert!(e.message.contains("duplicate key"), "{e:?}");
    assert_eq!(
        code(run(&s, "db.a.drop()").await),
        ErrorCode::ConfirmationRequired
    );

    ok(&s, "db.a.createIndex({s: 1, n: -1}, {name: 'ix'}); db.createView('vw', 'a', [{$match: {_id: 1}}])").await;
    let list = async |path: &[&str]| -> Vec<(String, String)> {
        let path: Vec<String> = [db.as_str()]
            .iter()
            .chain(path)
            .map(|p| (*p).to_owned())
            .collect();
        s.children(&path)
            .await
            .unwrap()
            .into_iter()
            .map(|n| (n.name, n.detail.unwrap_or_default()))
            .collect()
    };
    assert!(s.children(&[]).await.unwrap().iter().any(|n| n.name == db));
    assert!(list(&["tables"]).await.iter().any(|c| c.0 == "a"));
    assert_eq!(list(&["views"]).await[0].0, "vw");
    assert_eq!(
        list(&["tables", "a", "columns"]).await[5],
        ("n".to_owned(), "long".to_owned())
    );
    assert!(
        list(&["tables", "a", "indexes"])
            .await
            .iter()
            .any(|i| i.0 == "ix")
    );
    assert!(s.completion().await.unwrap().iter().any(|t| t.name == "a"));
    let ddl = s.ddl(&table(Some(&db), "a")).await.unwrap();
    assert!(ddl.contains(r#"{"s":1,"n":-1}"#), "{ddl}");
    confirmed(&s, "db.a.drop()", &["a"]).await.unwrap();
    ok(&s, &ddl).await;
    assert_eq!(s.ddl(&table(Some(&db), "a")).await.unwrap(), ddl);

    let r = open(DbTarget {
        read_only: true,
        ..t
    })
    .await
    .unwrap();
    for src in [
        "db.a.insertOne({})",
        "db.a.drop()",
        "db.a.aggregate([{$out: 'b'}])",
        "db.dropDatabase()",
    ] {
        assert_eq!(code(run(&r, src).await), ErrorCode::ReadOnly, "{src}");
    }
    assert_eq!(one(&r, "db.a.countDocuments({})").await, "0");
    confirmed(&s, "db.dropDatabase()", &["dropDatabase"])
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn pages_and_cancel() {
    let t = own();
    let s = open(t).await.unwrap();
    let docs: Vec<String> = (0..5000).map(|i| format!("{{_id: {i}}}")).collect();
    ok(&s, &format!("db.a.insertMany([{}])", docs.join(","))).await;
    let mut r = start(&s, "db.a.find({})", 100).await.unwrap();
    let mut sets = Vec::new();
    assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
    assert_eq!(sets[0].rows.len(), 100);
    r.handle.fetch_more().unwrap();
    assert!(matches!(r.read(&mut sets).await.unwrap(), Stop::Page));
    assert_eq!(sets[0].rows.len(), 200);
    assert_eq!(one(&s, "db.a.countDocuments({})").await, "5000");
    let since = Instant::now();
    let slow = "db.a.find({$where: 'sleep(100) || true'})";
    let mut r = start(&s, slow, 0).await.unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    r.handle.cancel().await;
    assert_eq!(
        code(r.read(&mut Vec::new()).await.map(|_| ())),
        ErrorCode::Cancelled
    );
    assert!(since.elapsed() < Duration::from_secs(15));
    eventually("stopped on the server", || async {
        let left = "db.getSiblingDB('admin').aggregate([{$currentOp: {}}, {$match: {'command.filter.$where': {$exists: true}}}])";
        last(&s, left).await.rows.is_empty()
    }).await;
    confirmed(&s, "db.dropDatabase()", &["dropDatabase"])
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires docker/compose.yml"]
async fn connection_failures_are_clear() {
    let mut t = target(MONGO);
    t.password = Some(hostdeck_core::Secret::new("wrong"));
    assert_eq!(code(test_connection(t).await), ErrorCode::AuthFailed);
    let mut t = target(MONGO);
    t.address = "mongodb://127.0.0.1:47017/?directConnection=true".into();
    test_connection(t).await.unwrap();
}
