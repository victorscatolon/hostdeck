//! Measurements in a dedicated process, one test at a time: the memory is that of the whole
//! process.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::*;
use portopus_core::db::*;
use portopus_core::model::DbDriver;
use portopus_db::{DbSession, open};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

const ROWS: u64 = 1_000_000;

/// Peak memory of the process in MiB.
fn peak() -> u64 {
    #[cfg(windows)]
    {
        let command = format!("(Get-Process -Id {}).PeakWorkingSet64", std::process::id());
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &command])
            .output()
            .unwrap();
        String::from_utf8(out.stdout)
            .unwrap()
            .trim()
            .parse::<u64>()
            .unwrap()
            / 1024
            / 1024
    }
    #[cfg(not(windows))]
    {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|l| l.starts_with("VmHWM")).unwrap();
        line.split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u64>()
            .unwrap()
            / 1024
    }
}

fn report(what: &str, rows: u64, since: Instant) {
    let secs = since.elapsed().as_secs_f64();
    eprintln!(
        "MEASURED {what}: {rows} rows in {secs:.2}s = {:.0} rows/s; peak {} MiB",
        rows as f64 / secs,
        peak()
    );
}

async fn stream(s: &Arc<dyn DbSession>, label: &str, sql: &str) {
    let since = Instant::now();
    let mut r = start(s, sql, 0).await.unwrap();
    let (mut rows, mut bytes, mut largest) = (0u64, 0usize, 0usize);
    while let Some(e) = r.events.recv().await {
        match e {
            QueryEvent::Rows { rows: batch, .. } => {
                largest = largest.max(batch.len());
                rows += batch.len() as u64;
                bytes += batch
                    .iter()
                    .flatten()
                    .flatten()
                    .map(String::len)
                    .sum::<usize>();
            }
            QueryEvent::Failed { error, .. } => panic!("{error:?}"),
            _ => {}
        }
    }
    assert_eq!(rows, ROWS);
    assert!(largest <= 500);
    report(
        &format!("{label} ({} MiB of text)", bytes / 1024 / 1024),
        rows,
        since,
    );
}

async fn files(s: &Arc<dyn DbSession>, label: &str, to: TableRef, columns: &[&str], dir: &Path) {
    let csv = dir.join("g.csv");
    let since = Instant::now();
    export(s, "SELECT * FROM g", ExportFormat::Csv, &csv)
        .await
        .unwrap();
    report(&format!("{label} export CSV"), ROWS, since);
    let since = Instant::now();
    assert_eq!(
        import(s, &import_of(&csv, to, columns)).await.unwrap(),
        ROWS
    );
    report(&format!("{label} import CSV"), ROWS, since);
}

async fn all(driver: DbDriver, t: DbTarget) {
    let s = open(t.clone()).await.unwrap();
    let label = format!("{driver:?}");
    let (series, schema) = match driver {
        DbDriver::Mysql => {
            ok(&s, "SET SESSION cte_max_recursion_depth = 10000000").await;
            (
                "INSERT INTO g WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 1000000) SELECT i, i * 1.5, REPEAT('x', 180), NOW() FROM n",
                t.database.clone().unwrap(),
            )
        }
        DbDriver::Postgres => (
            "INSERT INTO g SELECT i, i * 1.5, repeat('x', 180), now() FROM generate_series(1, 1000000) i",
            "public".into(),
        ),
        DbDriver::Sqlite => (
            "INSERT INTO g WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 1000000) SELECT i, i * 1.5, printf('%.180c', 'x'), '2024-01-01' FROM n",
            "main".into(),
        ),
        other => panic!("not measured: {other:?}"),
    };
    ok(&s, "CREATE TABLE g (id BIGINT PRIMARY KEY, d DECIMAL(20,2), t VARCHAR(200), q TIMESTAMP); CREATE TABLE h (id BIGINT PRIMARY KEY, d DECIMAL(20,2), t VARCHAR(200), q TIMESTAMP)").await;
    // Entirely on the server: measures the disk it is on.
    let since = Instant::now();
    ok(&s, series).await;
    report(
        &format!("{label} generate the table on the server"),
        ROWS,
        since,
    );
    let base = peak();
    stream(&s, &label, "SELECT * FROM g").await;
    let used = peak() - base;
    assert!(used < 64, "reading grew by {used} MiB");
    let dir = tempfile::tempdir().unwrap();
    files(
        &s,
        &label,
        table(Some(&schema), "h"),
        &["id", "d", "t", "q"],
        dir.path(),
    )
    .await;
    let used = peak() - base;
    assert!(used < 128, "export and import grew by {used} MiB");
    assert_eq!(one(&s, "SELECT count(*) FROM h").await, ROWS.to_string());
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires docker/compose.yml"]
async fn million_rows() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("g.db");
    std::fs::File::create_new(&file).unwrap();
    all(DbDriver::Sqlite, sqlite(&file)).await;
    for driver in [DbDriver::Postgres, DbDriver::Mysql] {
        with_database(driver, move |t| all(driver, t)).await;
    }
}
