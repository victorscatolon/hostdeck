//! Streaming export: temporary file in the same folder, swapped only when finished.
use crate::analyze::Parsed;
use crate::csv::write_field;
use crate::dialect::{Class, class_of, is_integer, is_number, literal, quote_ident, speaks_sql};
use crate::driver::Item;
use crate::error::Fail;
use crate::lexer::{Flavor, Splitter};
use crate::session::{Inner, Next, next_item};
use portopus_core::db::{CellKind, ExportFormat, JobProgress, ResultColumn, Row};
use portopus_core::model::DbDriver;
use portopus_core::{Error, ErrorCode, Result};
use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const CHUNK: usize = 256 * 1024;
const INSERT_ROWS: usize = 200;
const INSERT_BYTES: usize = 512 * 1024;
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// Rate-limited progress; whoever does not keep up misses steps and does not delay the work.
pub(crate) struct Progress<'a> {
    sender: &'a mpsc::Sender<JobProgress>,
    unit: &'static str,
    total: Option<u64>,
    last: Option<Instant>,
}

impl<'a> Progress<'a> {
    pub fn new(
        sender: &'a mpsc::Sender<JobProgress>,
        unit: &'static str,
        total: Option<u64>,
    ) -> Self {
        Self {
            sender,
            unit,
            total,
            last: None,
        }
    }
    fn message(&self, done: u64) -> JobProgress {
        JobProgress {
            done,
            total: self.total,
            unit: self.unit.to_owned(),
        }
    }
    pub fn update(&mut self, done: u64) {
        if self.last.is_none_or(|t| t.elapsed() >= PROGRESS_EVERY) {
            self.last = Some(Instant::now());
            let _ = self.sender.try_send(self.message(done));
        }
    }
    pub async fn finish(&self, done: u64) {
        let _ = self.sender.send(self.message(done)).await;
    }
}

/// Temporary file next to the destination, deleted if not committed.
pub(crate) struct PendingFile {
    temp: tempfile::NamedTempFile,
    pub file: tokio::fs::File,
}

impl PendingFile {
    pub fn create(path: &Path) -> Result<Self> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let temp = tempfile::Builder::new()
            .prefix(".portopus-")
            .suffix(".part")
            .tempfile_in(dir)?;
        let file = tokio::fs::File::from_std(temp.reopen()?);
        Ok(Self { temp, file })
    }
    pub async fn commit(mut self, path: &Path) -> Result<()> {
        self.file.flush().await?;
        self.file.sync_all().await?;
        drop(self.file.into_std().await);
        self.temp.persist(path).map_err(|e| Error::from(e.error))?;
        Ok(())
    }
}

/// Numbers inside a JSON that JavaScript would round.
fn json_is_exact(text: &str) -> bool {
    if serde_json::from_str::<serde_json::Value>(text).is_err() {
        return false;
    }
    let mut in_string = false;
    let mut escaped = false;
    let mut number = String::new();
    for c in text.chars().chain([' ']) {
        if in_string {
            in_string = escaped || c != '"';
            escaped = c == '\\' && !escaped;
            continue;
        }
        if c.is_ascii_digit()
            || matches!(c, '-' | '+' | '.' | 'e' | 'E') && (!number.is_empty() || c == '-')
        {
            number.push(c);
            continue;
        }
        if number.chars().filter(char::is_ascii_digit).count() > 15 {
            return false;
        }
        number.clear();
        in_string = c == '"';
    }
    true
}

fn json_string(v: &str) -> String {
    serde_json::Value::from(v).to_string()
}

fn json_value(column: &ResultColumn, value: Option<&str>) -> String {
    let Some(v) = value else {
        return "null".into();
    };
    let wide = matches!(
        column.db_type.to_ascii_uppercase().as_str(),
        "BIGINT" | "BIGINT UNSIGNED" | "INT8"
    ) || ["Int64", "Int128", "Int256"]
        .iter()
        .any(|t| column.db_type.contains(t));
    match column.kind {
        // SQLite's INTEGER has 64 bits: it only becomes text when it does not fit in a double.
        CellKind::Integer
            if !wide
                && is_integer(v)
                && v.parse::<i64>().is_ok_and(|n| n.unsigned_abs() < 1 << 53) =>
        {
            v.to_owned()
        }
        CellKind::Float if is_number(v) && !v.starts_with(['.', '+']) => v.to_owned(),
        CellKind::Boolean => match v {
            "t" | "true" | "1" => "true".into(),
            "f" | "false" | "0" => "false".into(),
            _ => json_string(v),
        },
        CellKind::Json if json_is_exact(v) => v.to_owned(),
        _ => json_string(v),
    }
}

struct Writer {
    format: ExportFormat,
    flavor: Flavor,
    table: String,
    columns: Vec<ResultColumn>,
    classes: Vec<Class>,
    /// Names already in the output format.
    names: Vec<String>,
    out: String,
    rows: u64,
    in_insert: usize,
    insert_start: usize,
}

impl Writer {
    fn header(&mut self, columns: Vec<ResultColumn>) -> Result<()> {
        if !self.columns.is_empty() {
            return Err(Error::invalid(
                "the statement returned more than one result set",
            ));
        }
        self.classes = columns
            .iter()
            .map(|c| class_of(&c.db_type, self.flavor.driver))
            .collect();
        match self.format {
            ExportFormat::Csv => {
                for (i, c) in columns.iter().enumerate() {
                    if i > 0 {
                        self.out.push(',');
                    }
                    write_field(&mut self.out, Some(&c.name));
                }
                self.out.push_str("\r\n");
            }
            ExportFormat::Json => {
                // Repeated keys would overwrite each other when the object is read.
                let mut used: Vec<String> = Vec::new();
                for c in &columns {
                    let mut name = c.name.clone();
                    let mut n = 2;
                    while used.contains(&name) {
                        name = format!("{}_{n}", c.name);
                        n += 1;
                    }
                    used.push(name);
                }
                self.names = used.iter().map(|n| json_string(n)).collect();
            }
            ExportFormat::Sql => {
                let mut names: Vec<_> = columns.iter().map(|c| c.name.to_lowercase()).collect();
                names.sort_unstable();
                names.dedup();
                if names.len() != columns.len() {
                    return Err(Error::invalid(
                        "SQL export needs distinct column names; add aliases to the query",
                    ));
                }
                self.names = columns
                    .iter()
                    .map(|c| quote_ident(&c.name, self.flavor.driver))
                    .collect();
                if self.flavor.driver == DbDriver::Mysql {
                    self.out.push_str("SET NAMES utf8mb4;\n");
                }
                if self.flavor.driver == DbDriver::Oracle {
                    self.out.push_str(crate::driver::oracle::SESSION);
                    self.out.push_str(";\n");
                }
            }
        }
        self.columns = columns;
        Ok(())
    }

    fn row(&mut self, row: &Row) -> Result<()> {
        match self.format {
            ExportFormat::Csv => {
                for (i, v) in row.iter().enumerate() {
                    if i > 0 {
                        self.out.push(',');
                    }
                    write_field(&mut self.out, v.as_deref());
                }
                self.out.push_str("\r\n");
            }
            ExportFormat::Json => {
                self.out
                    .push_str(if self.rows == 0 { "[\n{" } else { ",\n{" });
                for (i, v) in row.iter().enumerate() {
                    let comma = if i > 0 { "," } else { "" };
                    let (Some(name), Some(column)) = (self.names.get(i), self.columns.get(i))
                    else {
                        continue;
                    };
                    let _ = write!(
                        self.out,
                        "{comma}{name}:{}",
                        json_value(column, v.as_deref())
                    );
                }
                self.out.push('}');
            }
            ExportFormat::Sql => {
                let limit = if self.flavor.driver == DbDriver::Oracle {
                    1
                } else {
                    INSERT_ROWS
                };
                if self.in_insert == limit
                    || self.out.len().saturating_sub(self.insert_start) > INSERT_BYTES
                {
                    self.out.push_str(";\n");
                    self.in_insert = 0;
                }
                if self.in_insert == 0 {
                    self.insert_start = self.out.len();
                    let _ = write!(
                        self.out,
                        "INSERT INTO {} ({}) VALUES\n(",
                        self.table,
                        self.names.join(", ")
                    );
                } else {
                    self.out.push_str(",\n(");
                }
                self.in_insert += 1;
                for (i, v) in row.iter().enumerate() {
                    if i > 0 {
                        self.out.push_str(", ");
                    }
                    let (Some(class), Some(column)) = (self.classes.get(i), self.columns.get(i))
                    else {
                        continue;
                    };
                    self.out
                        .push_str(&literal(v.as_deref(), *class, &column.name, self.flavor)?);
                }
                self.out.push(')');
            }
        }
        self.rows += 1;
        Ok(())
    }

    fn footer(&mut self) {
        match self.format {
            ExportFormat::Csv => {}
            ExportFormat::Json => self
                .out
                .push_str(if self.rows == 0 { "[]\n" } else { "\n]\n" }),
            ExportFormat::Sql if self.in_insert > 0 => self.out.push_str(";\n"),
            ExportFormat::Sql => {}
        }
    }
}

pub(crate) async fn run(
    inner: &Inner,
    sql: &str,
    format: ExportFormat,
    path: &Path,
    progress: &mpsc::Sender<JobProgress>,
    cancel: &CancellationToken,
) -> Result<u64> {
    let flavor = inner.flavor();
    let list = Splitter::all(sql, flavor);
    let [sql] = list.as_slice() else {
        return Err(Error::invalid("export needs exactly one query"));
    };
    let parsed = Parsed::new(sql, flavor);
    if format == ExportFormat::Sql && !speaks_sql(flavor.driver) {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "this database does not speak SQL; export to CSV or JSON",
        ));
    }
    // Exporting does not ask for confirmation; that is why it only accepts reads.
    if !parsed.may_return_rows() || parsed.check_read_only().is_err() {
        return Err(Error::invalid(
            "only queries that read data can be exported",
        ));
    }
    let table = parsed
        .simple_select()
        .map_or_else(|| vec!["export".to_owned()], |s| s.table);
    let mut pending = PendingFile::create(path)?;
    let mut writer = Writer {
        format,
        // The file will be read by another session, with the default options.
        flavor: Flavor::new(flavor.driver),
        table: table
            .iter()
            .map(|p| quote_ident(p, flavor.driver))
            .collect::<Vec<_>>()
            .join("."),
        columns: Vec::new(),
        classes: Vec::new(),
        names: Vec::new(),
        out: String::with_capacity(CHUNK * 2),
        rows: 0,
        in_insert: 0,
        insert_start: 0,
    };
    let mut report = Progress::new(progress, "rows", None);
    let mut main = inner.acquire().await?;
    inner.guard(&mut main).await?;
    let how = main.interrupt.clone();
    let mut stream = main.conn()?.stream(sql, parsed.is_pure_query());
    let mut failure: Option<Fail> = None;
    let abort = loop {
        let step = match next_item(&mut stream, cancel).await {
            Next::Item(Item::First(columns, row)) => {
                writer.header(columns).and_then(|()| writer.row(&row))
            }
            Next::Item(Item::Row(row)) => writer.row(&row),
            Next::Item(Item::Done(_)) => Ok(()),
            Next::End => break None,
            Next::Fail(f) => {
                failure = Some(f);
                Ok(())
            }
            Next::Cancelled => Err(Error::cancelled()),
        };
        if let Err(e) = step {
            break Some(e);
        }
        if writer.out.len() >= CHUNK {
            // With data always ready, only this point observes the cancellation.
            if cancel.is_cancelled() {
                break Some(Error::cancelled());
            }
            if let Err(e) = pending.file.write_all(writer.out.as_bytes()).await {
                break Some(e.into());
            }
            writer.out.clear();
            writer.insert_start = 0;
            report.update(writer.rows);
        }
    };
    if let Some(e) = abort {
        let stopped = inner.stop(&how, &mut stream).await;
        drop(stream);
        inner.settle(&mut main, stopped).await;
        return Err(e);
    }
    drop(stream);
    main.note(failure.map_or(Ok(()), Err))?;
    if writer.columns.is_empty() {
        // Empty result: the CSV still gets the header.
        let described = main.conn()?.describe(sql).await;
        if let Ok(columns) = main.note(described) {
            writer.header(columns)?;
        }
    }
    drop(main);
    writer.footer();
    pending.file.write_all(writer.out.as_bytes()).await?;
    if cancel.is_cancelled() {
        return Err(Error::new(ErrorCode::Cancelled, "operation cancelled"));
    }
    pending.commit(path).await?;
    report.finish(writer.rows).await;
    Ok(writer.rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(kind: CellKind, ty: &str) -> ResultColumn {
        ResultColumn {
            name: "c".into(),
            db_type: ty.into(),
            kind,
        }
    }

    #[test]
    fn json_never_loses_digits() {
        let j = |k, t: &str, v: &str| json_value(&col(k, t), Some(v));
        assert_eq!(j(CellKind::Integer, "INT", "42"), "42");
        assert_eq!(j(CellKind::Integer, "BIGINT", "42"), "\"42\"");
        assert_eq!(
            j(CellKind::Integer, "int8", "9007199254740993"),
            "\"9007199254740993\""
        );
        assert_eq!(
            j(CellKind::Integer, "INTEGER", "9007199254740993"),
            "\"9007199254740993\""
        );
        assert_eq!(j(CellKind::Decimal, "DECIMAL", "1.10"), "\"1.10\"");
        assert_eq!(j(CellKind::Float, "float8", "0.1"), "0.1");
        assert_eq!(j(CellKind::Float, "float8", "NaN"), "\"NaN\"");
        assert_eq!(j(CellKind::Boolean, "bool", "t"), "true");
        assert_eq!(
            j(CellKind::Json, "jsonb", "{\"a\": [1, 2.5]}"),
            "{\"a\": [1, 2.5]}"
        );
        assert_eq!(
            j(CellKind::Json, "jsonb", "{\"a\": 12345678901234567890}"),
            "\"{\\\"a\\\": 12345678901234567890}\""
        );
        assert_eq!(
            j(CellKind::Json, "json", "{\"12345678901234567890\": 1}"),
            "{\"12345678901234567890\": 1}"
        );
        assert_eq!(
            j(CellKind::Text, "text", "a\"\n\u{1}"),
            "\"a\\\"\\n\\u0001\""
        );
        assert_eq!(json_value(&col(CellKind::Text, "text"), None), "null");
    }
}
