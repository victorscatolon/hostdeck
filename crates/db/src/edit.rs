//! Cell editing, helper transactions and EXPLAIN.
use crate::analyze::Parsed;
use crate::dialect::{literal, qualified, quote_ident};
use crate::driver::{Item, TableInfo, cell};
use crate::error::{DbResult, Fail};
use crate::lexer::{Flavor, Splitter};
use crate::session::{Inner, Main};
use portopus_core::db::{CellKind, CellValue, ResultColumn, Row, RowEdit, TableRef};
use portopus_core::model::DbDriver;
use portopus_core::{Error, ErrorCode, Result};
use tokio_util::sync::CancellationToken;

/// One SQL per edit, in the order received.
pub(crate) fn statements(
    info: &TableInfo,
    edits: &[RowEdit],
    flavor: Flavor,
) -> Result<Vec<String>> {
    let table = qualified(info.schema.as_deref(), &info.name, flavor.driver);
    let ident = |n: &str| quote_ident(n, flavor.driver);
    let value = |c: &CellValue| -> Result<(String, String)> {
        let known = info
            .columns
            .iter()
            .find(|k| k.name == c.column)
            .ok_or_else(|| {
                Error::invalid(format!(
                    "table {} has no column \"{}\"",
                    info.name, c.column
                ))
            })?;
        Ok((
            ident(&known.name),
            literal(c.value.as_deref(), known.class, &c.column, flavor)?,
        ))
    };
    let filter = |key: &[CellValue]| -> Result<String> {
        if info.key.is_empty() {
            return Err(Error::invalid(format!(
                "table {} has no primary or unique key",
                info.name
            )));
        }
        // The whole key, and only it: with fewer columns the WHERE would reach other rows.
        let complete = key.len() == info.key.len()
            && info.key.iter().all(|k| key.iter().any(|c| c.column == *k));
        if !complete {
            return Err(Error::invalid(format!(
                "the row must be identified by ({})",
                info.key.join(", ")
            )));
        }
        let parts = key.iter().map(|c| {
            let (name, lit) = value(c)?;
            Ok(if c.value.is_none() {
                format!("{name} IS NULL")
            } else {
                format!("{name} = {lit}")
            })
        });
        Ok(parts.collect::<Result<Vec<_>>>()?.join(" AND "))
    };
    edits
        .iter()
        .map(|e| match e {
            RowEdit::Update { key, changes } => {
                if changes.is_empty() {
                    return Err(Error::invalid("an update without changes"));
                }
                let set = changes
                    .iter()
                    .map(|c| value(c).map(|(n, l)| format!("{n} = {l}")))
                    .collect::<Result<Vec<_>>>()?;
                Ok(format!(
                    "UPDATE {table} SET {} WHERE {}",
                    set.join(", "),
                    filter(key)?
                ))
            }
            RowEdit::Insert { values } if values.is_empty() => Ok(match flavor.driver {
                DbDriver::Mysql => format!("INSERT INTO {table} () VALUES ()"),
                DbDriver::Oracle => format!(
                    "INSERT INTO {table} ({}) VALUES (DEFAULT)",
                    info.columns
                        .first()
                        .map_or(String::new(), |c| ident(&c.name))
                ),
                _ => format!("INSERT INTO {table} DEFAULT VALUES"),
            }),
            RowEdit::Insert { values } => {
                let (names, literals): (Vec<_>, Vec<_>) = values
                    .iter()
                    .map(value)
                    .collect::<Result<Vec<_>>>()?
                    .into_iter()
                    .unzip();
                Ok(format!(
                    "INSERT INTO {table} ({}) VALUES ({})",
                    names.join(", "),
                    literals.join(", ")
                ))
            }
            RowEdit::Delete { key } => Ok(format!("DELETE FROM {table} WHERE {}", filter(key)?)),
        })
        .collect()
}

const POINT: &str = "portopus_edit";

/// Helper transaction: our own or, if the user already opened one, a savepoint inside it.
pub(crate) struct Tx {
    driver: DbDriver,
    savepoint: bool,
    /// Gives back a session option changed for the transaction.
    restore: Option<String>,
}

impl Tx {
    pub async fn begin(driver: DbDriver, main: &mut Main) -> DbResult<Self> {
        let savepoint = match driver {
            // In SQLite, a SAVEPOINT outside a transaction also opens one.
            DbDriver::Sqlite => true,
            DbDriver::Postgres | DbDriver::Oracle => main.in_transaction,
            DbDriver::Sqlserver => {
                let open = crate::driver::scalar(main.conn()?, "SELECT @@TRANCOUNT").await;
                main.note(open)? != "0"
            }
            DbDriver::Clickhouse | DbDriver::Mongodb | DbDriver::Redis => {
                return Err(Error::new(
                    ErrorCode::Unsupported,
                    "this database has no transactions here",
                )
                .into());
            }
            DbDriver::Mysql => {
                // Outside a transaction the SAVEPOINT is ignored and RELEASE fails with 1305: it is
                // the only test that needs no privilege and respects autocommit=0.
                main.exec(&format!("SAVEPOINT {POINT}")).await?;
                match main.exec(&format!("RELEASE SAVEPOINT {POINT}")).await {
                    Ok(_) => true,
                    Err(f) if f.sqlstate().starts_with("1305") => false,
                    Err(f) => return Err(f),
                }
            }
        };
        if savepoint {
            main.exec(&match driver {
                DbDriver::Sqlserver => format!("SAVE TRANSACTION {POINT}"),
                _ => format!("SAVEPOINT {POINT}"),
            })
            .await?;
        } else {
            main.exec(match driver {
                DbDriver::Mysql => "START TRANSACTION",
                DbDriver::Sqlserver => "BEGIN TRANSACTION",
                DbDriver::Oracle => "SET TRANSACTION READ WRITE",
                _ => "BEGIN",
            })
            .await?;
        }
        let mut tx = Self {
            driver,
            savepoint,
            restore: None,
        };
        let setup = match driver {
            // Without strict mode, values that are too long would be truncated with a mere warning.
            DbDriver::Mysql => {
                let r = main
                    .exec("SET @portopus_sql_mode = @@SESSION.sql_mode")
                    .await;
                match r {
                    Ok(_) => {
                        tx.restore = Some("SET SESSION sql_mode = @portopus_sql_mode".to_owned());
                        main.exec("SET SESSION sql_mode = CONCAT(@@SESSION.sql_mode, ',STRICT_ALL_TABLES')").await
                    }
                    e => e,
                }
            }
            // A row held by another session must not freeze the tab forever.
            DbDriver::Postgres if !savepoint => main.exec("SET LOCAL lock_timeout = '30s'").await,
            DbDriver::Sqlserver => {
                let old = crate::driver::scalar(main.conn()?, "SELECT @@LOCK_TIMEOUT").await;
                match main.note(old) {
                    Ok(old) => {
                        tx.restore = Some(format!("SET LOCK_TIMEOUT {old}"));
                        main.exec("SET LOCK_TIMEOUT 30000").await
                    }
                    Err(f) => Err(f),
                }
            }
            _ => Ok(0),
        };
        match setup {
            Ok(_) => Ok(tx),
            Err(f) => {
                tx.rollback(main).await;
                Err(f)
            }
        }
    }

    /// SQL Server and Oracle have no `RELEASE SAVEPOINT`.
    fn releases(&self) -> bool {
        !matches!(self.driver, DbDriver::Sqlserver | DbDriver::Oracle)
    }

    async fn restore(&mut self, main: &mut Main) {
        if let Some(sql) = self.restore.take()
            && main.exec(&sql).await.is_err()
        {
            main.discard();
        }
    }

    pub async fn commit(mut self, main: &mut Main) -> DbResult<()> {
        let done = match (self.savepoint, self.releases()) {
            // The savepoint goes away with the user's transaction.
            (true, false) => Ok(0),
            (true, true) => main.exec(&format!("RELEASE SAVEPOINT {POINT}")).await,
            (false, _) => main.exec("COMMIT").await,
        };
        match done {
            Ok(_) => {
                self.restore(main).await;
                Ok(())
            }
            Err(f) => {
                self.rollback(main).await;
                Err(f)
            }
        }
    }

    /// Rolls back; if not even that is possible, discards the connection, which has the same
    /// effect.
    pub async fn rollback(mut self, main: &mut Main) {
        if main.conn.is_none() {
            return;
        }
        let undone = if self.savepoint && !self.releases() {
            let what = if self.driver == DbDriver::Oracle {
                "TO SAVEPOINT"
            } else {
                "TRANSACTION"
            };
            main.exec(&format!("ROLLBACK {what} {POINT}")).await.is_ok()
        } else if self.savepoint {
            // An interrupted write in SQLite already rolls back the whole transaction.
            match main.exec(&format!("ROLLBACK TO SAVEPOINT {POINT}")).await {
                Ok(_) => main
                    .exec(&format!("RELEASE SAVEPOINT {POINT}"))
                    .await
                    .is_ok(),
                Err(f) => !f.lost && f.error.message.contains("no such savepoint"),
            }
        } else {
            main.exec("ROLLBACK").await.is_ok()
        };
        if undone {
            self.restore(main).await;
        } else {
            main.discard();
        }
    }
}

pub(crate) fn at(position: impl std::fmt::Display, mut f: Fail) -> Fail {
    f.error.message = format!("{position}: {}", f.error.message);
    f
}

pub(crate) async fn apply(inner: &Inner, table: &TableRef, edits: &[RowEdit]) -> Result<u64> {
    inner.deny_if_read_only()?;
    if edits.is_empty() {
        return Ok(0);
    }
    let info = inner.table(table).await?;
    let sql = statements(&info, edits, inner.flavor())?;
    if !info.transactional && sql.len() > 1 {
        return Err(Error::new(
            ErrorCode::Unsupported,
            format!(
                "table {} uses a storage engine without transactions; apply one change at a time",
                info.name
            ),
        ));
    }
    let mut main = inner.acquire().await?;
    let tx = Tx::begin(inner.driver.kind(), &mut main).await?;
    for (i, statement) in sql.iter().enumerate() {
        let mut affected = 0;
        let outcome = inner
            .run_to_end(&mut main, statement, false, &inner.closed, |item| {
                if let Item::Done(n) = item {
                    affected += n;
                }
            })
            .await;
        let failure = match outcome {
            Err(f) => Some(at(format_args!("change {}", i + 1), f).error),
            Ok(()) if affected == 1 => None,
            Ok(()) => Some(Error::new(
                ErrorCode::Conflict,
                if affected == 0 {
                    format!(
                        "change {}: the row no longer exists or its key was changed; nothing was applied",
                        i + 1
                    )
                } else {
                    format!(
                        "change {}: would affect {affected} rows instead of 1; nothing was applied",
                        i + 1
                    )
                },
            )),
        };
        if let Some(e) = failure {
            tx.rollback(&mut main).await;
            return Err(e);
        }
    }
    tx.commit(&mut main).await?;
    Ok(sql.len() as u64)
}

pub(crate) async fn explain(
    inner: &Inner,
    sql: &str,
    analyze: bool,
    cancel: &CancellationToken,
) -> Result<String> {
    let flavor = inner.flavor();
    let list = Splitter::all(sql, flavor);
    let [sql] = list.as_slice() else {
        return Err(Error::invalid("EXPLAIN needs exactly one statement"));
    };
    let parsed = Parsed::new(sql, flavor);
    if !parsed.first_is(&[
        "SELECT", "WITH", "TABLE", "VALUES", "INSERT", "UPDATE", "DELETE", "REPLACE", "MERGE",
    ]) {
        return Err(Error::invalid(format!(
            "EXPLAIN does not support {}",
            parsed.first().to_uppercase()
        )));
    }
    if analyze && inner.read_only {
        parsed.check_read_only()?;
    }
    let plan = inner
        .driver
        .explain(sql, analyze, parsed.is_pure_query(), &inner.version)?;
    let mut main = inner.acquire().await?;
    inner.guard(&mut main).await?;
    let mut columns: Vec<ResultColumn> = Vec::new();
    let mut rows: Vec<Row> = Vec::new();
    // Even a SELECT can write, through a function: everything that runs is rolled back.
    let tx = if plan.executes && !inner.read_only {
        Some(Tx::begin(inner.driver.kind(), &mut main).await?)
    } else {
        None
    };
    let mut outcome = Ok(());
    for sql in &plan.before {
        if outcome.is_ok() {
            outcome = main.exec(sql).await.map(|_| ());
        }
    }
    if outcome.is_ok() {
        outcome = inner
            .run_to_end(&mut main, &plan.sql, false, cancel, |item| match item {
                Item::First(c, r) => {
                    columns = c;
                    rows.push(r);
                }
                Item::Row(r) => rows.push(r),
                Item::Done(_) => {}
            })
            .await;
    }
    for sql in &plan.after {
        // Left on, the next statements would only show their plan.
        if main.conn.is_some() && main.exec(sql).await.is_err() {
            main.discard();
        }
    }
    if let Some(tx) = tx {
        tx.rollback(&mut main).await;
    }
    outcome?;
    if inner.driver.kind() == DbDriver::Sqlite {
        return Ok(sqlite_tree(&rows));
    }
    let binary = columns.first().is_some_and(|c| c.kind == CellKind::Binary);
    let lines = rows.iter().map(|r| {
        let text = cell(r, 0);
        if binary {
            from_hex(text)
        } else {
            text.to_owned()
        }
    });
    Ok(lines.collect::<Vec<_>>().join("\n").trim_end().to_owned())
}

fn from_hex(text: &str) -> String {
    let digits = text.trim_start_matches("0x").as_bytes();
    let bytes: Option<Vec<u8>> = digits
        .chunks(2)
        .map(|p| {
            std::str::from_utf8(p)
                .ok()
                .and_then(|p| u8::from_str_radix(p, 16).ok())
        })
        .collect();
    bytes.map_or_else(
        || text.to_owned(),
        |b| String::from_utf8_lossy(&b).into_owned(),
    )
}

/// `EXPLAIN QUERY PLAN` returns (id, parent, _, detail).
fn sqlite_tree(rows: &[Row]) -> String {
    let mut depth: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for r in rows {
        let level = depth.get(cell(r, 1)).map_or(0, |d| d + 1);
        depth.insert(cell(r, 0), level);
        out.push(format!("{}{}", "  ".repeat(level), cell(r, 3)));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialect::Class;
    use crate::driver::ColumnInfo;

    fn info(key: &[&str]) -> TableInfo {
        let c = |n: &str, class| ColumnInfo {
            name: n.into(),
            class,
        };
        TableInfo {
            schema: Some("app".into()),
            name: "us`e\"rs".into(),
            columns: vec![
                c("id", Class::Integer),
                c("name", Class::Text),
                c("raw", Class::Binary),
            ],
            key: key.iter().map(|k| (*k).to_owned()).collect(),
            transactional: true,
        }
    }
    fn v(c: &str, value: Option<&str>) -> CellValue {
        CellValue {
            column: c.into(),
            value: value.map(str::to_owned),
        }
    }

    #[test]
    fn builds_escaped_sql() -> Result<()> {
        let edits = [
            RowEdit::Update {
                key: vec![v("id", Some("1"))],
                changes: vec![v("name", Some(r"a'\")), v("raw", None)],
            },
            RowEdit::Insert {
                values: vec![v("id", Some("2")), v("raw", Some("0x00FF"))],
            },
            RowEdit::Insert { values: vec![] },
            RowEdit::Delete {
                key: vec![v("id", Some("3"))],
            },
        ];
        let sql = |d| statements(&info(&["id"]), &edits, Flavor::new(d));
        assert_eq!(
            sql(DbDriver::Mysql)?,
            [
                r#"UPDATE `app`.`us``e"rs` SET `name` = 'a''\\', `raw` = NULL WHERE `id` = 1"#,
                r#"INSERT INTO `app`.`us``e"rs` (`id`, `raw`) VALUES (2, X'00FF')"#,
                r#"INSERT INTO `app`.`us``e"rs` () VALUES ()"#,
                r#"DELETE FROM `app`.`us``e"rs` WHERE `id` = 3"#,
            ]
        );
        assert_eq!(
            sql(DbDriver::Postgres)?,
            [
                r#"UPDATE "app"."us`e""rs" SET "name" = E'a''\\', "raw" = NULL WHERE "id" = '1'"#,
                r#"INSERT INTO "app"."us`e""rs" ("id", "raw") VALUES ('2', E'\\x00FF')"#,
                r#"INSERT INTO "app"."us`e""rs" DEFAULT VALUES"#,
                r#"DELETE FROM "app"."us`e""rs" WHERE "id" = '3'"#,
            ]
        );
        Ok(())
    }

    #[test]
    fn refuses_ambiguous_targets() {
        let f = Flavor::new(DbDriver::Mysql);
        let del = |k: Vec<CellValue>| [RowEdit::Delete { key: k }];
        assert!(statements(&info(&[]), &del(vec![v("id", Some("1"))]), f).is_err());
        assert!(statements(&info(&["id", "name"]), &del(vec![v("id", Some("1"))]), f).is_err());
        assert!(statements(&info(&["id"]), &del(vec![]), f).is_err());
        assert!(statements(&info(&["id"]), &del(vec![v("name", Some("x"))]), f).is_err());
        assert!(statements(&info(&["id"]), &del(vec![v("id", Some("1 OR 1=1"))]), f).is_err());
        let nothing = [RowEdit::Update {
            key: vec![v("id", Some("1"))],
            changes: vec![v("nope", None)],
        }];
        assert!(statements(&info(&["id"]), &nothing, f).is_err());
    }

    #[test]
    fn plan_tree() {
        let r =
            |a: &str, b: &str, d: &str| vec![Some(a.into()), Some(b.into()), None, Some(d.into())];
        assert_eq!(
            sqlite_tree(&[r("2", "0", "A"), r("5", "2", "B"), r("7", "0", "C")]),
            "A\n  B\nC"
        );
        assert_eq!(from_hex("0x4142"), "AB");
    }
}
