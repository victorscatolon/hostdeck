#![allow(dead_code)]
pub mod ssh;

use hostdeck_core::db::*;
use hostdeck_core::model::{DbDriver, TlsMode};
use hostdeck_core::{Error, ErrorCode, Secret, new_id};
use hostdeck_db::{DbSession, ExecuteRequest, QueryHandle, open};
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
pub use tokio_util::sync::CancellationToken;

pub fn unique(prefix: &str) -> String {
    format!("{prefix}_{}", new_id().replace('-', ""))
}

pub fn target(driver: DbDriver) -> DbTarget {
    let (port, user, password, database) = match driver {
        DbDriver::Mysql => (43306, "root", "hostdeck-test", "hostdeck"),
        DbDriver::Sqlserver => (41433, "sa", "Deck-test-2026", "master"),
        DbDriver::Oracle => (41521, "system", "deck-test", "FREEPDB1"),
        DbDriver::Clickhouse => (48123, "deck", "deck-test", "hostdeck"),
        DbDriver::Mongodb => (47017, "deck", "deck-test", "hostdeck"),
        DbDriver::Redis => (46379, "", "deck-test", "0"),
        DbDriver::Postgres | DbDriver::Sqlite => (45432, "deck", "deck-test", "hostdeck"),
    };
    DbTarget {
        connection_id: "test".into(),
        driver,
        address: "127.0.0.1".into(),
        port,
        server_name: None,
        username: user.into(),
        password: Some(Secret::new(password)),
        database: Some(database.into()),
        file_path: None,
        tls: match driver {
            DbDriver::Oracle => TlsMode::Disabled,
            _ => TlsMode::Preferred,
        },
        ca_cert_path: None,
        read_only: false,
    }
}

pub fn sqlite(path: &Path) -> DbTarget {
    DbTarget {
        file_path: Some(path.to_str().unwrap().into()),
        password: None,
        database: None,
        ..target(DbDriver::Sqlite)
    }
}

/// The test's own database, removed even when the test fails.
pub async fn with_database<F: Future<Output = ()> + Send + 'static>(
    driver: DbDriver,
    test: impl FnOnce(DbTarget) -> F,
) {
    let name = unique("hd");
    let admin = open(target(driver)).await.unwrap();
    let mut t = target(driver);
    if driver == DbDriver::Oracle {
        // There, a schema is a user.
        ok(
            &admin,
            &format!("CREATE USER {name} IDENTIFIED BY \"deck-test\" QUOTA UNLIMITED ON users"),
        )
        .await;
        ok(
            &admin,
            &format!("GRANT DB_DEVELOPER_ROLE, ALTER SYSTEM TO {name}"),
        )
        .await;
        t.username = name.clone();
    } else {
        ok(&admin, &format!("CREATE DATABASE {name}")).await;
        t.database = Some(name.clone());
    }
    let outcome = tokio::spawn(test(t)).await;
    let drop = match driver {
        DbDriver::Postgres => format!("DROP DATABASE {name} WITH (FORCE)"),
        DbDriver::Oracle => format!("DROP USER {name} CASCADE"),
        _ => format!("DROP DATABASE {name}"),
    };
    if driver == DbDriver::Sqlserver {
        ok(
            &admin,
            &format!("ALTER DATABASE {name} SET SINGLE_USER WITH ROLLBACK IMMEDIATE"),
        )
        .await;
    }
    let mut dropped = confirmed(&admin, &drop, &[&name]).await;
    for _ in 0..50 {
        if dropped.is_ok() {
            break;
        }
        // The sessions of the test may still be closing.
        tokio::time::sleep(Duration::from_millis(200)).await;
        dropped = confirmed(&admin, &drop, &[&name]).await;
    }
    dropped.unwrap();
    admin.close().await;
    if let Err(e) = outcome {
        std::panic::resume_unwind(e.into_panic());
    }
}

#[derive(Debug, Default, Clone)]
pub struct Set {
    pub sql: String,
    pub columns: Vec<ResultColumn>,
    pub editable: Option<EditableTable>,
    pub rows: Vec<Row>,
    pub affected: u64,
    pub returned: u64,
    pub done: bool,
    pub truncated: bool,
}

impl Set {
    pub fn text(&self) -> Vec<Vec<&str>> {
        self.rows
            .iter()
            .map(|r| r.iter().map(|c| c.as_deref().unwrap_or("NULL")).collect())
            .collect()
    }
}

pub struct Running {
    pub handle: Arc<QueryHandle>,
    pub events: mpsc::Receiver<QueryEvent>,
}

pub enum Stop {
    Page,
    Finished,
}

impl Running {
    /// Reads until the page fills up or the execution ends.
    pub async fn read(&mut self, sets: &mut Vec<Set>) -> Result<Stop, Error> {
        let mut failure = None;
        while let Some(e) = tokio::time::timeout(Duration::from_secs(600), self.events.recv())
            .await
            .expect("no events")
        {
            match e {
                QueryEvent::Statement { index, sql } => {
                    assert_eq!(index as usize, sets.len());
                    sets.push(Set {
                        sql,
                        ..Set::default()
                    });
                }
                QueryEvent::Columns {
                    index,
                    columns,
                    editable,
                } => {
                    sets[index as usize].columns = columns;
                    sets[index as usize].editable = editable;
                }
                QueryEvent::Rows { index, rows } => sets[index as usize].rows.extend(rows),
                QueryEvent::PageEnd { index } => {
                    if index as usize == sets.len() - 1 {
                        sets[index as usize].truncated = true;
                        return Ok(Stop::Page);
                    }
                }
                QueryEvent::StatementDone {
                    index,
                    rows_affected,
                    rows_returned,
                    ..
                } => {
                    let s = &mut sets[index as usize];
                    (s.affected, s.returned, s.done) = (rows_affected, rows_returned, true);
                }
                QueryEvent::Failed { error, .. } => failure = Some(error),
                QueryEvent::Finished => return failure.map_or(Ok(Stop::Finished), Err),
            }
        }
        panic!("channel closed without Finished");
    }
}

pub async fn start(s: &Arc<dyn DbSession>, sql: &str, page_size: u32) -> Result<Running, Error> {
    let (tx, events) = mpsc::channel(8);
    let request = ExecuteRequest {
        sql: sql.into(),
        page_size,
        ..ExecuteRequest::default()
    };
    Ok(Running {
        handle: s.execute(request, tx).await?,
        events,
    })
}

pub async fn confirmed(
    s: &Arc<dyn DbSession>,
    sql: &str,
    typed: &[&str],
) -> Result<Vec<Set>, Error> {
    let (tx, events) = mpsc::channel(8);
    let request = ExecuteRequest {
        sql: sql.into(),
        confirmations: typed.iter().map(|t| (*t).to_owned()).collect(),
        ..ExecuteRequest::default()
    };
    let mut running = Running {
        handle: s.execute(request, tx).await?,
        events,
    };
    let mut sets = Vec::new();
    running.read(&mut sets).await?;
    Ok(sets)
}

pub async fn run(s: &Arc<dyn DbSession>, sql: &str) -> Result<Vec<Set>, Error> {
    confirmed(s, sql, &[]).await
}

pub async fn ok(s: &Arc<dyn DbSession>, sql: &str) -> Vec<Set> {
    run(s, sql).await.unwrap_or_else(|e| panic!("{e:?}\n{sql}"))
}

/// Last statement of the script.
pub async fn last(s: &Arc<dyn DbSession>, sql: &str) -> Set {
    ok(s, sql).await.pop().unwrap()
}

pub async fn one(s: &Arc<dyn DbSession>, sql: &str) -> String {
    last(s, sql).await.rows[0][0]
        .clone()
        .unwrap_or_else(|| "NULL".into())
}

pub fn cell(column: &str, value: Option<&str>) -> CellValue {
    CellValue {
        column: column.into(),
        value: value.map(str::to_owned),
    }
}

pub fn table(schema: Option<&str>, name: &str) -> TableRef {
    TableRef {
        schema: schema.map(str::to_owned),
        name: name.into(),
    }
}

/// Progress channel that keeps everything.
pub fn progress() -> (
    mpsc::Sender<JobProgress>,
    tokio::task::JoinHandle<Vec<JobProgress>>,
) {
    let (tx, mut rx) = mpsc::channel(64);
    let all = tokio::spawn(async move {
        let mut v = Vec::new();
        while let Some(p) = rx.recv().await {
            v.push(p);
        }
        v
    });
    (tx, all)
}

pub async fn export(
    s: &Arc<dyn DbSession>,
    sql: &str,
    format: ExportFormat,
    path: &Path,
) -> Result<u64, Error> {
    let (tx, all) = progress();
    let n = s
        .export(sql, format, path, tx, CancellationToken::new())
        .await?;
    assert_eq!(all.await.unwrap().last().unwrap().done, n);
    Ok(n)
}

pub fn import_of(path: &Path, table: TableRef, columns: &[&str]) -> CsvImport {
    CsvImport {
        path: path.to_str().unwrap().into(),
        table,
        delimiter: ",".into(),
        has_header: true,
        mapping: columns.iter().map(|c| Some((*c).to_owned())).collect(),
        null_text: Some(String::new()),
    }
}

pub async fn import(s: &Arc<dyn DbSession>, options: &CsvImport) -> Result<u64, Error> {
    let (tx, _all) = progress();
    s.import_csv(options, tx, CancellationToken::new()).await
}

pub fn code<T: std::fmt::Debug>(r: Result<T, Error>) -> ErrorCode {
    r.expect_err("should fail").code
}

pub async fn eventually<F: Future<Output = bool>>(what: &str, check: impl Fn() -> F) {
    for _ in 0..100 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("did not happen: {what}");
}

/// Edits common to the databases over `t (id key, name text)` with (1,'a'), (2,'b'), (3,'c').
pub async fn edits_are_safe(s: &Arc<dyn DbSession>, other: &Arc<dyn DbSession>, t: &TableRef) {
    let select = "SELECT * FROM t ORDER BY id";
    let set = last(s, select).await;
    let editable = set.editable.expect("editable");
    assert_eq!(
        (&editable.table, editable.key_columns.as_slice()),
        (t, &["id".to_owned()][..])
    );
    let update = |id: &str, v: Option<&str>| RowEdit::Update {
        key: vec![cell("id", Some(id))],
        changes: vec![cell("name", v)],
    };

    let nasty = "l'été \\ \"x\" ; -- `é` \u{1F980}\n%_";
    let all = [
        update("1", Some(nasty)),
        update("2", Some("b")),
        RowEdit::Insert {
            values: vec![cell("id", Some("4")), cell("name", None)],
        },
        RowEdit::Delete {
            key: vec![cell("id", Some("3"))],
        },
    ];
    let preview = s.preview_edits(t, &all).await.unwrap();
    assert_eq!(s.apply_edits(t, &all).await.unwrap(), 4);
    let expected = vec![vec!["1", nasty], vec!["2", "b"], vec!["4", "NULL"]];
    assert_eq!(last(other, select).await.text(), expected);

    // The preview can be run as is and gives the same result.
    ok(
        s,
        "DELETE FROM t WHERE id > 0; INSERT INTO t VALUES (1,'a'),(2,'b'),(3,'c')",
    )
    .await;
    ok(s, &preview.join(";\n")).await;
    assert_eq!(last(other, select).await.text(), expected);

    // Another session deletes row 2: nothing of the batch may remain.
    ok(other, "DELETE FROM t WHERE id = 2").await;
    let e = s
        .apply_edits(t, &[update("1", Some("new")), update("2", Some("x"))])
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Conflict, "{e:?}");
    assert_eq!(
        last(other, select).await.text(),
        vec![vec!["1", nasty], vec!["4", "NULL"]]
    );
    // A database error also rolls back.
    let duplicate = RowEdit::Insert {
        values: vec![cell("id", Some("4"))],
    };
    let e = s
        .apply_edits(t, &[update("1", Some("new")), duplicate])
        .await
        .unwrap_err();
    assert!(e.message.starts_with("change 2"), "{e:?}");
    assert_eq!(last(other, select).await.text()[0][1], nasty);

    // Inside the user's transaction, it only takes effect after their COMMIT.
    let begin = if s.server_version().contains("SQL Server") {
        "BEGIN TRANSACTION"
    } else {
        "BEGIN"
    };
    ok(s, begin).await;
    assert_eq!(
        s.apply_edits(t, &[update("1", Some("in transaction"))])
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        code(s.apply_edits(t, &[update("99", None)]).await),
        ErrorCode::Conflict
    );
    assert_eq!(
        one(s, "SELECT name FROM t WHERE id = 1").await,
        "in transaction"
    );
    assert_eq!(one(other, "SELECT name FROM t WHERE id = 1").await, nasty);
    ok(s, "ROLLBACK").await;
    assert_eq!(one(s, "SELECT name FROM t WHERE id = 1").await, nasty);

    for sql in [
        "SELECT name FROM t",
        "SELECT id, name AS id2 FROM t",
        "SELECT a.* FROM t a JOIN t b ON a.id = b.id",
        "SELECT id, count(*) AS n FROM t GROUP BY id",
        "SELECT DISTINCT id, name FROM t",
    ] {
        let set = last(s, sql).await;
        let fine = sql.contains("id2");
        assert_eq!(set.editable.is_some(), fine, "{sql}");
    }
    assert!(
        last(s, "SELECT x.name, x.id FROM t AS x WHERE x.id = 1")
            .await
            .editable
            .is_some()
    );
}
