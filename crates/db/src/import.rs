//! CSV import in one transaction, in batches of INSERT.
use crate::csv::{Reader, Record, delimiter_byte};
use crate::dialect::{Class, literal, qualified, quote_ident};
use crate::driver::{Item, rows};
use crate::edit::{Tx, at};
use crate::error::{DbResult, Fail};
use crate::export::Progress;
use crate::session::{Inner, Main};
use portopus_core::db::{CsvImport, JobProgress};
use portopus_core::model::DbDriver;
use portopus_core::{Error, ErrorCode, Result};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const BATCH_ROWS: usize = 1000;
const BATCH_BYTES: usize = 1024 * 1024;
const POINT: &str = "portopus_batch";

struct Batch {
    records: Vec<Record>,
    bytes_read: u64,
}

/// Reads the file on its own thread; the short channel bounds the memory.
fn read_file(options: &CsvImport, limit: usize) -> Result<(mpsc::Receiver<Result<Batch>>, u64)> {
    let delimiter = delimiter_byte(&options.delimiter)?;
    let file = std::fs::File::open(&options.path)?;
    let size = file.metadata()?.len();
    let header = options.has_header;
    let single = options.mapping.len() == 1;
    let (tx, rx) = mpsc::channel(2);
    tokio::task::spawn_blocking(move || {
        let mut reader = Reader::new(file, delimiter);
        reader.keep_blank = single;
        let mut skip = header;
        let mut records = Vec::new();
        let mut size = 0;
        loop {
            let next = match reader.next() {
                Ok(n) => n,
                Err(e) => {
                    let _ = tx.blocking_send(Err(e));
                    return;
                }
            };
            let end = next.is_none();
            if let Some(r) = next {
                if std::mem::take(&mut skip) {
                    continue;
                }
                size += r.fields.iter().map(|f| f.text.len() + 4).sum::<usize>();
                records.push(r);
            }
            if (end && !records.is_empty()) || records.len() >= BATCH_ROWS || size >= limit {
                size = 0;
                let batch = Batch {
                    records: std::mem::take(&mut records),
                    bytes_read: reader.bytes,
                };
                if tx.blocking_send(Ok(batch)).is_err() {
                    return;
                }
            }
            if end {
                return;
            }
        }
    });
    Ok((rx, size))
}

pub(crate) async fn run(
    inner: &Inner,
    options: &CsvImport,
    progress: &mpsc::Sender<JobProgress>,
    cancel: &CancellationToken,
) -> Result<u64> {
    inner.deny_if_read_only()?;
    let info = inner.table(&options.table).await?;
    if !info.transactional {
        return Err(Error::new(
            ErrorCode::Unsupported,
            format!(
                "table {} uses a storage engine without transactions; a failed import could not be undone",
                info.name
            ),
        ));
    }
    let flavor = inner.flavor();
    let mut targets: Vec<Option<(String, Class)>> = Vec::new();
    for column in &options.mapping {
        let Some(name) = column else {
            targets.push(None);
            continue;
        };
        let known = info
            .columns
            .iter()
            .find(|c| c.name == *name)
            .ok_or_else(|| {
                Error::invalid(format!("table {} has no column \"{name}\"", info.name))
            })?;
        if targets.iter().flatten().any(|(n, _)| n == name) {
            return Err(Error::invalid(format!("column \"{name}\" is mapped twice")));
        }
        targets.push(Some((known.name.clone(), known.class)));
    }
    let names: Vec<String> = targets
        .iter()
        .flatten()
        .map(|(n, _)| quote_ident(n, flavor.driver))
        .collect();
    if names.is_empty() {
        return Err(Error::invalid("map at least one CSV column"));
    }
    let table = qualified(info.schema.as_deref(), &info.name, flavor.driver);
    let into = format!("INTO {table} ({}) VALUES ", names.join(", "));
    let insert = format!("INSERT {into}");
    // Before version 23, Oracle has no VALUES with several rows, and INSERT ALL takes 999 columns.
    let oracle = flavor.driver == DbDriver::Oracle;
    let per_insert = if oracle {
        (999 / names.len()).max(1)
    } else {
        BATCH_ROWS
    };
    let tuple = |r: &Record| -> Result<String> {
        if r.fields.len() != targets.len() {
            return Err(Error::invalid(format!(
                "line {}: found {} fields, expected {}",
                r.line,
                r.fields.len(),
                targets.len()
            )));
        }
        let values = r
            .fields
            .iter()
            .zip(&targets)
            .filter_map(|(f, t)| t.as_ref().map(|t| (f, t)))
            .map(|(f, (n, class))| {
                // Quoted is always text, as in Postgres' COPY.
                let null = !f.quoted && options.null_text.as_deref() == Some(f.text.as_str());
                literal((!null).then_some(f.text.as_str()), *class, n, flavor)
            });
        let values = values.collect::<Result<Vec<_>>>().map_err(|mut e| {
            e.message = format!("line {}: {}", r.line, e.message);
            e
        })?;
        Ok(format!("({})", values.join(", ")))
    };

    let mut main = inner.acquire().await?;
    let mut limit = BATCH_BYTES;
    if flavor.driver == DbDriver::Mysql {
        let packet = rows(main.conn()?, "SELECT @@max_allowed_packet").await?;
        let packet = packet
            .first()
            .and_then(|r| r.first()?.as_deref()?.parse::<usize>().ok());
        limit = limit.min(packet.unwrap_or(BATCH_BYTES * 4) / 4);
    }
    let (mut batches, size) = read_file(options, limit)?;
    let mut report = Progress::new(progress, "bytes", Some(size));
    let tx = Tx::begin(flavor.driver, &mut main).await?;
    let mut total = 0u64;
    let outcome: DbResult<()> = async {
        loop {
            let batch = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(Error::cancelled().into()),
                b = batches.recv() => b,
            };
            let Some(batch) = batch else { return Ok(()) };
            let batch = batch?;
            let tuples = batch
                .records
                .iter()
                .map(&tuple)
                .collect::<Result<Vec<_>>>()?;
            // In Postgres an error aborts the transaction; the savepoint makes it possible to find
            // the offending row.
            let point = flavor.driver == DbDriver::Postgres;
            if point {
                main.exec(&format!("SAVEPOINT {POINT}")).await?;
            }
            let mut stored = Ok(());
            for part in tuples.chunks(per_insert) {
                let sql = if oracle {
                    let all: Vec<String> = part.iter().map(|t| format!("{into}{t}")).collect();
                    format!("INSERT ALL {} SELECT 1 FROM dual", all.join(" "))
                } else {
                    format!("{insert}{}", part.join(", "))
                };
                stored = insert_rows(inner, &mut main, &sql, part.len() as u64, cancel).await;
                if stored.is_err() {
                    break;
                }
            }
            if let Err(f) = stored {
                if f.lost
                    || f.interrupted
                    || f.error.code == ErrorCode::Cancelled
                    || main.conn.is_none()
                {
                    return Err(f);
                }
                if point {
                    main.exec(&format!("ROLLBACK TO SAVEPOINT {POINT}")).await?;
                }
                for (record, tuple) in batch.records.iter().zip(&tuples) {
                    insert_rows(inner, &mut main, &format!("{insert}{tuple}"), 1, cancel)
                        .await
                        .map_err(|f| at(format_args!("line {}", record.line), f))?;
                }
                // Individually all of them passed: the failure belonged to the batch.
                return Err(f);
            }
            if point {
                main.exec(&format!("RELEASE SAVEPOINT {POINT}")).await?;
            }
            total += tuples.len() as u64;
            report.update(batch.bytes_read);
        }
    }
    .await;
    match outcome {
        Ok(()) => tx.commit(&mut main).await?,
        Err(f) => {
            tx.rollback(&mut main).await;
            return Err(f.error);
        }
    }
    report.finish(size).await;
    Ok(total)
}

async fn insert_rows(
    inner: &Inner,
    main: &mut Main,
    sql: &str,
    expected: u64,
    cancel: &CancellationToken,
) -> DbResult<()> {
    let mut affected = 0;
    inner
        .run_to_end(main, sql, false, cancel, |i| {
            if let Item::Done(n) = i {
                affected += n;
            }
        })
        .await?;
    if affected != expected {
        let message =
            format!("the database stored {affected} of {expected} rows; nothing was imported");
        return Err(Fail::from(Error::new(ErrorCode::Conflict, message)));
    }
    Ok(())
}
