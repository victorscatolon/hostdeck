//! Analysis of SQL before running it: dangers, read-only and what the statement does. A statement
//! `sqlparser` does not understand falls back to a conservative token-based reading.
use crate::dialect::speaks_sql;
use crate::lexer::{Flavor, Kind, Lexer, Splitter, Token};
use hostdeck_core::db::{Danger, DangerKind};
use hostdeck_core::model::DbDriver;
use hostdeck_core::{Error, ErrorCode, Result};
use sqlparser::ast::{
    self, AlterTableOperation, BinaryOperator, Expr, FromTable, GroupByExpr, InTarget, MergeAction,
    ObjectName, SelectItem, SetExpr, Statement, TableFactor, UnaryOperator, Value, Visit, Visitor,
};
use sqlparser::dialect::{
    ClickHouseDialect, Dialect, GenericDialect, MsSqlDialect, MySqlDialect, OracleDialect,
    PostgreSqlDialect, SQLiteDialect,
};
use sqlparser::parser::Parser;
use std::ops::ControlFlow;

fn dialect(driver: DbDriver) -> &'static dyn Dialect {
    match driver {
        DbDriver::Mysql => &MySqlDialect {},
        DbDriver::Postgres => &PostgreSqlDialect {},
        DbDriver::Sqlite => &SQLiteDialect {},
        DbDriver::Sqlserver => &MsSqlDialect {},
        DbDriver::Oracle => &OracleDialect {},
        DbDriver::Clickhouse => &ClickHouseDialect {},
        DbDriver::Mongodb | DbDriver::Redis => &GenericDialect {},
    }
}

/// Statement already read, for the various questions the rest of the crate asks about it.
pub(crate) struct Parsed<'a> {
    pub src: &'a str,
    pub flavor: Flavor,
    tokens: Vec<Token>,
    ast: Option<Vec<Statement>>,
}

/// Rewrites it without comments and with neutralised strings, so that `sqlparser` cannot diverge
/// from the server on escapes, nested comments and `/*! ... */`.
fn normalize(src: &str, tokens: &[Token], flavor: Flavor, keep_exec: bool) -> String {
    let mut out = String::with_capacity(src.len());
    let mut skipping = false;
    let mut last_end = None;
    for t in tokens {
        match t.kind {
            Kind::ExecOpen => {
                skipping = !keep_exec;
                last_end = None;
                continue;
            }
            Kind::ExecClose => {
                skipping = false;
                last_end = None;
                continue;
            }
            _ if skipping => continue,
            _ => {}
        }
        // Operators such as `||` and `->>` must stay glued.
        if last_end != Some(t.start) && !out.is_empty() {
            out.push(' ');
        }
        last_end = Some(t.end);
        let text = t.text(src);
        match t.kind {
            Kind::Str | Kind::Dollar => {
                let hex = text.starts_with(['x', 'X']);
                if hex {
                    out.push('X');
                }
                out.push('\'');
                let body = t.unquoted(src, flavor);
                out.extend(body.chars().map(|c| {
                    if c.is_alphanumeric() || " .,:%+-_".contains(c) {
                        c
                    } else {
                        '~'
                    }
                }));
                out.push('\'');
            }
            Kind::QuotedIdent if flavor.driver == DbDriver::Mysql => {
                out.push('`');
                out.push_str(&t.unquoted(src, flavor).replace('`', "``"));
                out.push('`');
            }
            _ => out.push_str(text),
        }
    }
    out
}

fn parse_sql(sql: &str, driver: DbDriver) -> Option<Vec<Statement>> {
    Parser::parse_sql(dialect(driver), sql)
        .ok()
        .filter(|s| !s.is_empty())
}

/// Words that, alone at the start, do not change data even when the parser does not understand
/// them.
const HARMLESS: &[&str] = &[
    "SELECT",
    "WITH",
    "VALUES",
    "TABLE",
    "SHOW",
    "DESCRIBE",
    "DESC",
    "EXPLAIN",
    "HELP",
    "USE",
    "SET",
    "BEGIN",
    "START",
    "COMMIT",
    "END",
    "ROLLBACK",
    "ABORT",
    "SAVEPOINT",
    "RELEASE",
    "PRAGMA",
    "ANALYZE",
    "VACUUM",
    "REINDEX",
    "GRANT",
    "REVOKE",
    "CREATE",
    "COMMENT",
    "LOCK",
    "UNLOCK",
    "FLUSH",
    "CHECK",
    "CHECKSUM",
    "OPTIMIZE",
    "REPAIR",
    "CHECKPOINT",
    "LISTEN",
    "UNLISTEN",
    "NOTIFY",
    "FETCH",
    "MOVE",
    "CLOSE",
    "DECLARE",
    "COPY",
    "CLUSTER",
    "REFRESH",
    "HANDLER",
    "KILL",
    "RESET",
    "INSERT",
    "REPLACE",
    "ATTACH",
    "DETACH",
    "RENAME",
    "DEALLOCATE",
    "EXECUTE",
    "CALL",
    "SECURITY",
    "INSTALL",
    "UNINSTALL",
    "CHANGE",
    "STOP",
    "PURGE",
    "SIGNAL",
    "LOAD",
    "XA",
    "IMPORT",
    "REASSIGN",
];

/// Reserved words of T-SQL that change something. A batch needs no `;` between statements, so
/// `SELECT 1 DELETE FROM t` is two of them, and only the words tell.
const TSQL_WRITES: &[&str] = &[
    "ALTER",
    "BACKUP",
    "BULK",
    "CREATE",
    "DBCC",
    "DELETE",
    "DENY",
    "DROP",
    "EXEC",
    "EXECUTE",
    "GRANT",
    "INSERT",
    "INTO",
    "KILL",
    "MERGE",
    "OPENDATASOURCE",
    "OPENQUERY",
    "OPENROWSET",
    "RECONFIGURE",
    "RESTORE",
    "REVERT",
    "REVOKE",
    "SHUTDOWN",
    "TRUNCATE",
    "UPDATE",
    "UPDATETEXT",
    "WRITETEXT",
];

/// Definitions store the body for later; nothing in it runs now.
fn defines_routine(p: &Parsed) -> bool {
    p.first_is(&["CREATE"])
        && p.words().take(12).any(|w| {
            [
                "PROCEDURE",
                "FUNCTION",
                "TRIGGER",
                "EVENT",
                "RULE",
                "PACKAGE",
            ]
            .iter()
            .any(|k| w.eq_ignore_ascii_case(k))
        })
}

impl<'a> Parsed<'a> {
    pub fn new(src: &'a str, flavor: Flavor) -> Self {
        if !speaks_sql(flavor.driver) {
            return Self {
                src,
                flavor,
                tokens: Vec::new(),
                ast: None,
            };
        }
        let tokens = Lexer::all(src, flavor);
        let ast = if tokens.iter().any(|t| t.broken) {
            None
        } else {
            parse_sql(&normalize(src, &tokens, flavor, true), flavor.driver)
        };
        Self {
            src,
            flavor,
            tokens,
            ast,
        }
    }

    fn code(&self) -> impl Iterator<Item = &Token> {
        self.tokens
            .iter()
            .filter(|t| !matches!(t.kind, Kind::ExecOpen | Kind::ExecClose))
    }

    fn words(&self) -> impl Iterator<Item = &'a str> + '_ {
        let src = self.src;
        self.code()
            .filter(|t| t.kind == Kind::Word)
            .map(move |t| t.text(src))
    }

    pub fn has_word(&self, word: &str) -> bool {
        self.words().any(|w| w.eq_ignore_ascii_case(word))
    }

    /// First word, ignoring the parentheses of `(SELECT ...)`.
    pub fn first(&self) -> &'a str {
        self.code()
            .find(|t| t.kind != Kind::Punct)
            .map_or("", |t| t.text(self.src))
    }

    pub fn first_is(&self, words: &[&str]) -> bool {
        let first = self.first();
        words.iter().any(|w| first.eq_ignore_ascii_case(w))
    }

    /// Mention of a variable in a word, identifier or string.
    pub fn mentions(&self, name: &str) -> bool {
        self.code().any(|t| match t.kind {
            Kind::Word | Kind::QuotedIdent | Kind::Str | Kind::Dollar => t
                .unquoted(self.src, self.flavor)
                .to_ascii_lowercase()
                .contains(&name.to_ascii_lowercase()),
            _ => false,
        })
    }

    fn sequence(&self, words: &[&str]) -> bool {
        let all: Vec<_> = self.words().collect();
        all.windows(words.len())
            .any(|w| w.iter().zip(words).all(|(a, b)| a.eq_ignore_ascii_case(b)))
    }

    fn single(&self) -> Option<&Statement> {
        match self.ast.as_deref() {
            Some([one]) => Some(one),
            _ => None,
        }
    }

    /// Pure SELECT/VALUES/TABLE: no DML in a CTE and no INTO.
    pub fn is_pure_query(&self) -> bool {
        match self.single() {
            Some(s @ Statement::Query(_)) => {
                let mut v = Writes(false);
                let _ = s.visit(&mut v);
                !v.0
            }
            // `TABLE x` alone is not accepted by the parser.
            None => self.first_is(&["TABLE"]) && !self.has_word("INTO") && !self.has_dml(),
            _ => false,
        }
    }

    /// May return rows: used to fetch the header of an empty result.
    pub fn may_return_rows(&self) -> bool {
        !speaks_sql(self.flavor.driver)
            || self.first_is(&[
                "SELECT", "WITH", "VALUES", "TABLE", "SHOW", "DESCRIBE", "DESC", "EXPLAIN",
                "PRAGMA", "FETCH", "EXISTS",
            ])
            || self.has_word("RETURNING")
    }

    /// Effect on the open transaction: `Some(true)` opens, `Some(false)` ends.
    pub fn transaction_effect(&self) -> Option<bool> {
        match self.flavor.driver {
            // Outside `SET TRANSACTION` and `SAVEPOINT`, each statement is committed; DDL always is.
            DbDriver::Oracle => {
                let ddl = [
                    "CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME", "GRANT", "REVOKE", "COMMENT",
                    "ANALYZE", "AUDIT", "PURGE", "COMMIT",
                ];
                return if self.sequence(&["SET", "TRANSACTION"]) || self.first_is(&["SAVEPOINT"]) {
                    Some(true)
                } else if self.first_is(&ddl)
                    || (self.first_is(&["ROLLBACK"]) && !self.has_word("TO"))
                {
                    Some(false)
                } else {
                    None
                };
            }
            // `BEGIN` alone opens a block.
            DbDriver::Sqlserver
                if self.first_is(&["BEGIN", "END"])
                    && !(self.has_word("TRAN") || self.has_word("TRANSACTION")) =>
            {
                return None;
            }
            _ => {}
        }
        if self.first_is(&["BEGIN"]) || (self.first_is(&["START"]) && self.has_word("TRANSACTION"))
        {
            return Some(true);
        }
        let ends = self.first_is(&["COMMIT", "END", "ABORT"])
            || (self.first_is(&["ROLLBACK"]) && !self.has_word("TO"))
            || (self.first_is(&["PREPARE"]) && self.sequence(&["PREPARE", "TRANSACTION"]));
        ends.then(|| self.has_word("CHAIN") && !self.sequence(&["NO", "CHAIN"]))
    }

    /// Creates state that is lost with the connection.
    pub fn changes_session(&self) -> bool {
        self.transaction_effect().is_some()
            || self.first_is(&[
                "SET", "USE", "PREPARE", "DECLARE", "LISTEN", "LOCK", "ATTACH", "PRAGMA",
            ])
            || self.has_word("TEMP")
            || self.has_word("TEMPORARY")
            || self.has_word("set_config")
            || match self.flavor.driver {
                DbDriver::Sqlserver => self.src.contains('#'),
                // The database chosen by `SELECT 3` and `use x`.
                DbDriver::Redis | DbDriver::Mongodb => {
                    let word = self.src.split_whitespace().next().unwrap_or("");
                    word.eq_ignore_ascii_case("SELECT") || word == "use"
                }
                _ => false,
            }
    }

    /// `COPY ... FROM STDIN` uses a subprotocol the driver does not speak on this path.
    pub fn is_copy_stream(&self) -> bool {
        self.flavor.driver == DbDriver::Postgres
            && self.first_is(&["COPY"])
            && (self.has_word("STDIN") || self.has_word("STDOUT"))
    }

    pub fn dangers(&self) -> Vec<Danger> {
        let mut found = Vec::new();
        // The parser joins statements that T-SQL separates, and does not see inside PL/SQL.
        let words_only = match self.flavor.driver {
            DbDriver::Sqlserver => true,
            DbDriver::Oracle => self.first_is(&["BEGIN", "DECLARE"]),
            _ => false,
        };
        if !speaks_sql(self.flavor.driver) {
            found = crate::command::dangers(self.src, self.flavor.driver);
        } else if let Some(sql) = self.mutation() {
            found = inspect(&sql, self.flavor)
                .into_iter()
                .map(|d| (d.kind, d.confirm))
                .collect();
        } else if defines_routine(self) {
            // `CREATE ... ; DROP ...` in the same text only passes if the parser sees one
            // statement.
            if self.tokens.iter().any(|t| t.broken) {
                found.push((DangerKind::Unparsed, self.first().to_uppercase()));
            }
        } else {
            match &self.ast {
                Some(list) if !words_only => list
                    .iter()
                    .for_each(|s| statement_dangers(s, self, &mut found)),
                _ => self.scan(&mut found),
            }
            // A versioned comment may or may not run, depending on the server version.
            if self.tokens.iter().any(|t| t.kind == Kind::ExecOpen) {
                let bare = normalize(self.src, &self.tokens, self.flavor, false);
                if !bare.trim().is_empty() {
                    match parse_sql(&bare, self.flavor.driver) {
                        Some(list) => list
                            .iter()
                            .for_each(|s| statement_dangers(s, self, &mut found)),
                        None => found.push((DangerKind::Unparsed, self.first().to_uppercase())),
                    }
                }
            }
        }
        let mut out: Vec<Danger> = Vec::new();
        for (kind, confirm) in found {
            if !out.iter().any(|d| d.kind == kind && d.confirm == confirm) {
                out.push(Danger {
                    kind,
                    statement: self.src.to_owned(),
                    confirm,
                });
            }
        }
        // There is already something concrete to confirm: the generic warning would only repeat it.
        if out.iter().any(|d| d.kind != DangerKind::Unparsed) {
            out.retain(|d| d.kind != DangerKind::Unparsed);
        }
        out
    }

    /// ClickHouse's `ALTER TABLE t DELETE WHERE ...` written as an ordinary DELETE or UPDATE.
    fn mutation(&self) -> Option<String> {
        if self.flavor.driver != DbDriver::Clickhouse || !self.first_is(&["ALTER"]) {
            return None;
        }
        let toks: Vec<&Token> = self.code().collect();
        let word = |i: usize, w: &str| toks.get(i).is_some_and(|t| t.is_word(self.src, w));
        let verb = (3..toks.len()).find(|i| word(*i, "DELETE") || word(*i, "UPDATE"))?;
        // The name, up to an optional ON CLUSTER.
        let start = if word(2, "IF") { 4 } else { 2 };
        let end = (start..verb).find(|i| word(*i, "ON")).unwrap_or(verb);
        let name = self
            .src
            .get(toks.get(start)?.start..toks.get(end - 1)?.end)?;
        let rest = self.src.get(toks[verb].end..)?;
        Some(if word(verb, "DELETE") {
            format!("DELETE FROM {name} {rest}")
        } else {
            format!("UPDATE {name} SET {rest}")
        })
    }

    /// Token-based reading for what the parser does not understand.
    fn scan(&self, found: &mut Vec<(DangerKind, String)>) {
        let src = self.src;
        let toks: Vec<Token> = self.code().copied().collect();
        let word = |i: usize, w: &str| toks.get(i).is_some_and(|t| t.is_word(src, w));
        let any = |i: usize, ws: &[&str]| ws.iter().any(|w| word(i, w));
        let unparsed = || (DangerKind::Unparsed, self.first().to_uppercase());
        if toks.iter().any(|t| t.broken) {
            found.push(unparsed());
        }
        // Body executed now, inside a string: DO $$...$$ and PREPARE s FROM '...'.
        let runs_text = (self.first_is(&["DO"]) && self.flavor.driver == DbDriver::Postgres)
            || (self.first_is(&["PREPARE"]) && self.flavor.driver == DbDriver::Mysql)
            || (self.first_is(&["EXECUTE"]) && word(1, "IMMEDIATE"));
        if runs_text {
            match toks
                .iter()
                .find(|t| matches!(t.kind, Kind::Str | Kind::Dollar))
            {
                Some(body) => {
                    let text = body.unquoted(src, self.flavor);
                    if self.first_is(&["DO"]) {
                        let inner = Parsed {
                            src: &text,
                            flavor: self.flavor,
                            tokens: Lexer::all(&text, self.flavor),
                            ast: None,
                        };
                        inner.scan_words(found);
                        if inner.has_word("EXECUTE") {
                            found.push(unparsed());
                        }
                    } else {
                        found.extend(
                            inspect(&text, self.flavor)
                                .into_iter()
                                .map(|d| (d.kind, d.confirm)),
                        );
                    }
                }
                None => found.push(unparsed()),
            }
            return;
        }
        let explains = self.first_is(&["EXPLAIN", "DESCRIBE", "DESC"]) && !self.has_word("ANALYZE");
        if explains {
            return;
        }
        let before = found.len();
        self.scan_words(found);
        let known = self.ast.is_some()
            || (self.first_is(HARMLESS) || any(0, &["DO", "PRINT"])) && !self.has_dml();
        // Text run as SQL can do anything.
        let dynamic = match self.flavor.driver {
            DbDriver::Sqlserver => {
                self.has_word("sp_executesql")
                    || (0..toks.len()).any(|i| {
                        any(i, &["EXEC", "EXECUTE"])
                            && toks.get(i + 1).is_some_and(|t| t.is_punct(src, "("))
                    })
            }
            DbDriver::Oracle => {
                self.sequence(&["EXECUTE", "IMMEDIATE"]) || self.has_word("DBMS_SQL")
            }
            _ => false,
        };
        if found.len() == before && (!known || dynamic) {
            found.push(unparsed());
        }
    }

    fn has_dml(&self) -> bool {
        let toks: Vec<&Token> = self.code().collect();
        toks.iter().enumerate().any(|(i, t)| {
            (t.is_word(self.src, "DELETE")
                || t.is_word(self.src, "UPDATE")
                || t.is_word(self.src, "MERGE"))
                && !(i > 0
                    && ["FOR", "ON", "KEY", "NO"]
                        .iter()
                        .any(|w| toks[i - 1].is_word(self.src, w)))
        })
    }

    fn scan_words(&self, found: &mut Vec<(DangerKind, String)>) {
        let src = self.src;
        let toks: Vec<Token> = self.code().copied().collect();
        let word = |i: usize, w: &str| toks.get(i).is_some_and(|t| t.is_word(src, w));
        // Name after the keyword, skipping noise such as FROM, ONLY and IF EXISTS.
        let name_after = |mut i: usize, noise: &[&str]| -> String {
            while noise.iter().any(|w| word(i, w)) {
                i += 1;
            }
            let mut name = String::new();
            while let Some(t) = toks.get(i) {
                match t.kind {
                    Kind::Word | Kind::QuotedIdent | Kind::Str => {
                        name = t.unquoted(src, self.flavor)
                    }
                    _ => break,
                }
                if toks.get(i + 1).is_some_and(|t| t.is_punct(src, ".")) {
                    i += 2;
                } else {
                    break;
                }
            }
            if name.is_empty() {
                toks.first()
                    .map_or(String::new(), |t| t.text(src).to_uppercase())
            } else {
                name
            }
        };
        let mut depth = 0i32;
        let depths: Vec<i32> = toks
            .iter()
            .map(|t| {
                if t.is_punct(src, "(") {
                    depth += 1;
                } else if t.is_punct(src, ")") {
                    depth -= 1;
                }
                depth
            })
            .collect();
        for (i, t) in toks.iter().enumerate() {
            if t.kind != Kind::Word {
                continue;
            }
            let previous = |ws: &[&str]| i > 0 && ws.iter().any(|w| word(i - 1, w));
            let call = toks.get(i + 1).is_some_and(|n| n.is_punct(src, "("));
            // `t.update` and `AS drop` are names.
            if previous(&["AS"]) || (i > 0 && toks[i - 1].is_punct(src, ".")) {
                continue;
            }
            let update = t.is_word(src, "UPDATE");
            let delete = t.is_word(src, "DELETE");
            if (update || delete)
                && !previous(&[
                    "FOR", "ON", "KEY", "NO", "BEFORE", "AFTER", "OR", "GRANT", "REVOKE",
                ])
                && !call
            {
                let tsql = self.flavor.driver == DbDriver::Sqlserver;
                let next = |j: usize| {
                    let starts = [
                        "SELECT", "INSERT", "UPDATE", "DELETE", "MERGE", "EXEC", "DECLARE", "SET",
                        "GO", "WITH", "IF", "DROP", "TRUNCATE", "CREATE", "ALTER", "PRINT",
                        "COMMIT", "ROLLBACK", "END",
                    ];
                    // `UPDATE t SET` has one SET of its own, and `WITH (` is a hint.
                    let own = |j: usize| {
                        word(j, "SET")
                            && !(i + 1..j).any(|k| depths[k] == depths[i] && word(k, "SET"))
                            || word(j, "WITH")
                                && toks.get(j + 1).is_some_and(|t| t.is_punct(src, "("))
                    };
                    tsql && depths[j] == depths[i]
                        && starts.iter().any(|w| word(j, w))
                        && !toks[j - 1].is_punct(src, ".")
                        && !own(j)
                };
                let end = (i + 1..toks.len())
                    .find(|j| depths[*j] < depths[i] || toks[*j].is_punct(src, ";") || next(*j))
                    .unwrap_or(toks.len());
                let clause = (i + 1..end).find(|j| depths[*j] == depths[i] && word(*j, "WHERE"));
                let trivial = clause.is_none_or(|w| {
                    let stop = (w + 1..end)
                        .find(|j| {
                            depths[*j] == depths[i]
                                && ["RETURNING", "ORDER", "LIMIT"].iter().any(|k| word(*j, k))
                        })
                        .unwrap_or(end);
                    let (Some(a), Some(b)) = (toks.get(w + 1), toks.get(stop.saturating_sub(1)))
                    else {
                        return true;
                    };
                    if stop <= w + 1 {
                        return true;
                    }
                    let text = src.get(a.start..b.end).unwrap_or("");
                    let inner = normalize(text, &Lexer::all(text, self.flavor), self.flavor, true);
                    Parser::new(dialect(self.flavor.driver))
                        .try_with_sql(&inner)
                        .and_then(|mut p| p.parse_expr())
                        .is_ok_and(|e| always_true(&e))
                });
                if trivial {
                    let kind = if update {
                        DangerKind::UpdateWithoutWhere
                    } else {
                        DangerKind::DeleteWithoutWhere
                    };
                    let mut at = i + 1;
                    if word(at, "TOP") {
                        // `DELETE TOP (10) PERCENT FROM t`.
                        at = (at..toks.len())
                            .find(|j| toks[*j].is_punct(src, ")"))
                            .map_or(at + 2, |j| j + 1);
                    }
                    found.push((
                        kind,
                        name_after(
                            at,
                            &["FROM", "ONLY", "LOW_PRIORITY", "QUICK", "IGNORE", "PERCENT"],
                        ),
                    ));
                }
            } else if t.is_word(src, "TRUNCATE") && !call {
                found.push((
                    DangerKind::Truncate,
                    name_after(i + 1, &["TABLE", "ONLY", "PARTITION", "IF", "EXISTS"]),
                ));
            } else if t.is_word(src, "DROP") {
                let soft = [
                    "NOT",
                    "DEFAULT",
                    "IDENTITY",
                    "EXPRESSION",
                    "INDEX",
                    "KEY",
                    "CONSTRAINT",
                    "FOREIGN",
                    "PRIMARY",
                    "CHECK",
                ];
                let altering = self.first_is(&["ALTER"]);
                if !(altering && soft.iter().any(|w| word(i + 1, w))) {
                    let name = name_after(
                        i + if altering { 1 } else { 2 },
                        &[
                            "COLUMN",
                            "PARTITION",
                            "TABLE",
                            "IF",
                            "EXISTS",
                            "CONCURRENTLY",
                            "VIEW",
                            "WRAPPER",
                            "DATA",
                        ],
                    );
                    found.push((DangerKind::Drop, name));
                }
            } else if t.is_word(src, "REPLACE") && word(i + 1, "TABLE") {
                found.push((DangerKind::Drop, name_after(i + 2, &[])));
            }
        }
    }

    /// Refuses what is not a read. The database session enforces the same; this gives the clear
    /// error and closes what it does not cover (turning the mode off, writing files, DDL with
    /// implicit commit).
    pub fn check_read_only(&self) -> Result<()> {
        let deny = |why: &str| {
            Err(Error::new(
                ErrorCode::ReadOnly,
                format!(
                    "read-only connection: {why} is not allowed ({})",
                    self.first().to_uppercase()
                ),
            ))
        };
        if !speaks_sql(self.flavor.driver) {
            return crate::command::check_read_only(self.src, self.flavor.driver);
        }
        if self.tokens.iter().any(|t| t.broken) {
            return deny("a statement with an unterminated string or comment");
        }
        if self.tokens.iter().any(|t| t.kind == Kind::ExecOpen) {
            // Holds both with and without the content.
            let bare = normalize(self.src, &self.tokens, self.flavor, false);
            if !bare.trim().is_empty() {
                Parsed::new(&bare, self.flavor).check_read_only()?;
            }
        }
        let batch = self.flavor.driver == DbDriver::Sqlserver;
        if batch && TSQL_WRITES.iter().any(|w| self.has_word(w)) {
            return deny("a statement that can write");
        }
        if !batch && self.ast.as_ref().is_some_and(|a| a.len() > 1) {
            return deny("more than one statement at once");
        }
        for name in [
            "set_config",
            "transaction_read_only",
            "tx_read_only",
            "query_only",
            "writable_schema",
        ] {
            if self.mentions(name) && !self.first_is(&["SHOW"]) {
                return deny("changing the read-only mode");
            }
        }
        let first = self.first().to_ascii_uppercase();
        match first.as_str() {
            "SELECT" | "VALUES" | "TABLE" | "WITH" => {
                let writes = match self.single() {
                    Some(_) => !self.is_pure_query(),
                    None => {
                        self.has_dml()
                            || self.has_word("INTO")
                            || self.sequence(&["INSERT", "INTO"])
                    }
                };
                if writes { deny("writing") } else { Ok(()) }
            }
            "EXPLAIN" | "DESCRIBE" | "DESC" => {
                if self.has_word("ANALYZE")
                    && (self.has_dml()
                        || self.has_word("INSERT")
                        || self.has_word("INTO")
                        || self.has_word("REPLACE")
                        || self.has_word("EXECUTE")
                        || self.has_word("CREATE"))
                {
                    return deny("running a write under EXPLAIN ANALYZE");
                }
                Ok(())
            }
            "DECLARE" | "PRINT" if batch => Ok(()),
            "BEGIN" | "SET" if self.flavor.driver == DbDriver::Oracle => deny("this statement"),
            "EXISTS" if self.flavor.driver == DbDriver::Clickhouse => Ok(()),
            "SHOW" | "HELP" | "USE" | "COMMIT" | "ROLLBACK" | "END" | "ABORT" | "SAVEPOINT"
            | "RELEASE" | "FETCH" | "MOVE" | "CLOSE" => Ok(()),
            "BEGIN" | "START" => {
                if self.sequence(&["READ", "WRITE"])
                    || (first == "START" && !self.has_word("TRANSACTION"))
                {
                    return deny("a read-write transaction");
                }
                Ok(())
            }
            "DECLARE" if self.flavor.driver == DbDriver::Postgres => {
                if self.has_dml() || self.has_word("INSERT") {
                    deny("writing")
                } else {
                    Ok(())
                }
            }
            "SET" => {
                let blocked = [
                    "GLOBAL",
                    "PERSIST",
                    "PERSIST_ONLY",
                    "PASSWORD",
                    "ROLE",
                    "AUTHORIZATION",
                ];
                if self.sequence(&["READ", "WRITE"]) || blocked.iter().any(|w| self.has_word(w)) {
                    return deny("this SET");
                }
                Ok(())
            }
            "RESET" => {
                if self.has_word("ALL") || self.has_word("ROLE") || self.has_word("AUTHORIZATION") {
                    return deny("this RESET");
                }
                Ok(())
            }
            "PRAGMA" => {
                const READ: &[&str] = &[
                    "table_info",
                    "table_xinfo",
                    "table_list",
                    "index_list",
                    "index_info",
                    "index_xinfo",
                    "foreign_key_list",
                    "foreign_key_check",
                    "database_list",
                    "collation_list",
                    "function_list",
                    "module_list",
                    "pragma_list",
                    "compile_options",
                    "integrity_check",
                    "quick_check",
                ];
                const VALUES: &[&str] = &[
                    "application_id",
                    "user_version",
                    "schema_version",
                    "encoding",
                    "journal_mode",
                    "page_count",
                    "page_size",
                    "freelist_count",
                    "cache_size",
                    "foreign_keys",
                    "synchronous",
                    "auto_vacuum",
                    "busy_timeout",
                    "data_version",
                    "locking_mode",
                    "temp_store",
                    "mmap_size",
                ];
                let argument = self
                    .code()
                    .any(|t| t.is_punct(self.src, "=") || t.is_punct(self.src, "("));
                let has = |list: &[&str]| list.iter().any(|w| self.has_word(w));
                if has(READ) || (has(VALUES) && !argument) {
                    Ok(())
                } else {
                    deny("this PRAGMA")
                }
            }
            _ => deny("this statement"),
        }
    }

    /// Simple SELECT from a single table, candidate for editing.
    pub fn simple_select(&self) -> Option<SimpleSelect> {
        let Some(Statement::Query(q)) = self.single() else {
            return None;
        };
        let SetExpr::Select(s) = q.body.as_ref() else {
            return None;
        };
        let grouped =
            !matches!(&s.group_by, GroupByExpr::Expressions(e, m) if e.is_empty() && m.is_empty());
        if q.with.is_some()
            || !q.pipe_operators.is_empty()
            || s.distinct.is_some()
            || s.into.is_some()
            || s.having.is_some()
            || s.qualify.is_some()
            || !s.lateral_views.is_empty()
            || !s.connect_by.is_empty()
            || grouped
        {
            return None;
        }
        let [from] = s.from.as_slice() else {
            return None;
        };
        let TableFactor::Table {
            name,
            args: None,
            sample: None,
            with_ordinality: false,
            ..
        } = &from.relation
        else {
            return None;
        };
        if !from.joins.is_empty() {
            return None;
        }
        let items = s
            .projection
            .iter()
            .map(|item| match item {
                SelectItem::Wildcard(o) | SelectItem::QualifiedWildcard(_, o)
                    if *o == ast::WildcardAdditionalOptions::default()
                        || o.to_string().is_empty() =>
                {
                    Some(Projected::All)
                }
                SelectItem::UnnamedExpr(Expr::Identifier(_)) => Some(Projected::Column),
                SelectItem::UnnamedExpr(Expr::CompoundIdentifier(p)) if p.len() <= 3 => {
                    Some(Projected::Column)
                }
                SelectItem::ExprWithAlias { expr, alias } => {
                    let source = match expr {
                        Expr::Identifier(i) => Some(i),
                        Expr::CompoundIdentifier(p) => p.last(),
                        _ => None,
                    };
                    Some(match source {
                        Some(i) if i.value.eq_ignore_ascii_case(&alias.value) => Projected::Column,
                        _ => Projected::Computed,
                    })
                }
                SelectItem::UnnamedExpr(_) => Some(Projected::Computed),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let table = name
            .0
            .iter()
            .map(|p| p.as_ident().map(|i| self.fold(i)))
            .collect::<Option<Vec<_>>>()?;
        (table.len() <= 2).then_some(SimpleSelect { table, items })
    }

    /// Postgres folds unquoted identifiers to lowercase, and Oracle to uppercase.
    fn fold(&self, i: &ast::Ident) -> String {
        match self.flavor.driver {
            DbDriver::Postgres if i.quote_style.is_none() => i.value.to_lowercase(),
            DbDriver::Oracle if i.quote_style.is_none() => i.value.to_uppercase(),
            _ => i.value.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Projected {
    All,
    Column,
    Computed,
}

#[derive(Debug, Clone)]
pub(crate) struct SimpleSelect {
    /// `[table]` or `[schema, table]`.
    pub table: Vec<String>,
    pub items: Vec<Projected>,
}

struct Writes(bool);
impl Visitor for Writes {
    type Break = ();
    fn pre_visit_statement(&mut self, s: &Statement) -> ControlFlow<()> {
        self.0 |= !matches!(s, Statement::Query(_));
        ControlFlow::Continue(())
    }
    fn pre_visit_query(&mut self, q: &ast::Query) -> ControlFlow<()> {
        self.0 |= matches!(
            *q.body,
            SetExpr::Insert(_) | SetExpr::Update(_) | SetExpr::Delete(_) | SetExpr::Merge(_)
        );
        ControlFlow::Continue(())
    }
    fn pre_visit_select(&mut self, s: &ast::Select) -> ControlFlow<()> {
        self.0 |= s.into.is_some();
        ControlFlow::Continue(())
    }
}

fn last_name(n: &ObjectName) -> String {
    n.0.last()
        .and_then(|p| p.as_ident())
        .map_or_else(|| n.to_string(), |i| i.value.clone())
}

fn factor_name(f: &TableFactor) -> String {
    match f {
        TableFactor::Table { name, .. } => last_name(name),
        other => other.to_string(),
    }
}

fn statement_dangers(top: &Statement, p: &Parsed, found: &mut Vec<(DangerKind, String)>) {
    struct V<'a, 'b> {
        found: &'a mut Vec<(DangerKind, String)>,
        parsed: &'a Parsed<'b>,
    }
    impl Visitor for V<'_, '_> {
        type Break = ();
        fn pre_visit_statement(&mut self, s: &Statement) -> ControlFlow<()> {
            let mut add = |k, n: String| {
                let n = if n.is_empty() {
                    self.parsed.first().to_uppercase()
                } else {
                    n
                };
                self.found.push((k, n));
            };
            let open = |w: &Option<Expr>| w.as_ref().is_none_or(always_true);
            match s {
                Statement::Update(u) if open(&u.selection) => {
                    add(
                        DangerKind::UpdateWithoutWhere,
                        factor_name(&u.table.relation),
                    );
                }
                Statement::Delete(d) if open(&d.selection) => {
                    let (FromTable::WithFromKeyword(t) | FromTable::WithoutKeyword(t)) = &d.from;
                    let name = match d.tables.first() {
                        Some(n) => last_name(n),
                        None => t
                            .first()
                            .map_or(String::new(), |t| factor_name(&t.relation)),
                    };
                    add(DangerKind::DeleteWithoutWhere, name);
                }
                Statement::Merge(m) if always_true(&m.on) => {
                    for c in &m.clauses {
                        match c.action {
                            MergeAction::Update(_) => {
                                add(DangerKind::UpdateWithoutWhere, factor_name(&m.table))
                            }
                            MergeAction::Delete { .. } => {
                                add(DangerKind::DeleteWithoutWhere, factor_name(&m.table))
                            }
                            MergeAction::Insert(_) | MergeAction::DoNothing { .. } => {}
                        }
                    }
                }
                Statement::Truncate(t) => {
                    for n in &t.table_names {
                        add(DangerKind::Truncate, last_name(&n.name));
                    }
                }
                Statement::Drop { names, .. } => {
                    for n in names {
                        add(DangerKind::Drop, last_name(n));
                    }
                }
                Statement::CreateTable(t) if t.or_replace => {
                    add(DangerKind::Drop, last_name(&t.name))
                }
                Statement::AlterTable(a) => {
                    for op in &a.operations {
                        match op {
                            AlterTableOperation::DropColumn { column_names, .. } => {
                                for c in column_names {
                                    add(DangerKind::Drop, c.value.clone());
                                }
                            }
                            AlterTableOperation::DropPartitions { .. } => {
                                add(DangerKind::Drop, last_name(&a.name))
                            }
                            other => {
                                let text = other.to_string().to_uppercase();
                                if text.starts_with("TRUNCATE") {
                                    add(DangerKind::Truncate, last_name(&a.name));
                                } else if text.starts_with("DROP PART") {
                                    add(DangerKind::Drop, last_name(&a.name));
                                }
                            }
                        }
                    }
                }
                // The other DROPs (function, trigger, extension...) each have their own variant.
                other => {
                    let text = other.to_string();
                    let mut words = text.split_whitespace();
                    if words.next() == Some("DROP") {
                        let skip = |w: &&str| {
                            w.chars().all(|c| c.is_ascii_uppercase())
                                && !matches!(*w, "CASCADE" | "RESTRICT")
                        };
                        let name = words.find(|w| !skip(w)).unwrap_or("");
                        let name = name
                            .split('(')
                            .next()
                            .unwrap_or("")
                            .rsplit('.')
                            .next()
                            .unwrap_or("");
                        add(
                            DangerKind::Drop,
                            name.trim_matches(['"', '`', ',', ';']).to_owned(),
                        );
                    }
                }
            }
            ControlFlow::Continue(())
        }
    }
    // EXPLAIN without ANALYZE runs nothing.
    if matches!(top, Statement::Explain { .. }) && !p.has_word("ANALYZE") {
        return;
    }
    let _ = top.visit(&mut V { found, parsed: p });
}

/// Value of an expression when it does not depend on rows.
#[derive(Debug, Clone, PartialEq)]
enum Const {
    Bool(bool),
    Num(f64),
    Str(String),
    Null,
    /// Constant for all rows, but of a value unknown here (`now() > '2020-01-01'`).
    Opaque,
    /// Depends on the row.
    Row,
}

impl Const {
    fn truth(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Num(n) => Some(*n != 0.0),
            // MySQL converts the numeric prefix; non-numeric text is false.
            Self::Str(s) => s.trim().parse::<f64>().map(|n| n != 0.0).ok(),
            Self::Null => Some(false),
            Self::Opaque => Some(true),
            Self::Row => None,
        }
    }
    fn number(&self) -> Option<f64> {
        match self {
            Self::Num(n) => Some(*n),
            Self::Bool(b) => Some(f64::from(u8::from(*b))),
            Self::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
}

/// `true` when the condition holds for every row, or is a constant that cannot be ruled out.
fn always_true(e: &Expr) -> bool {
    eval(e).truth() == Some(true)
}

fn depends_on_row(e: &Expr) -> bool {
    struct V(bool);
    impl Visitor for V {
        type Break = ();
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
            let row = match e {
                // `@var` is constant during the statement.
                Expr::Identifier(i) => !i.value.starts_with('@'),
                Expr::CompoundIdentifier(p) => !p.first().is_some_and(|i| i.value.starts_with('@')),
                Expr::Subquery(_) | Expr::Exists { .. } | Expr::MatchAgainst { .. } => true,
                Expr::In { target, .. } => !matches!(target, InTarget::List(_)),
                Expr::Function(f) => ["rand", "random", "uuid", "gen_random_uuid"]
                    .iter()
                    .any(|n| last_name(&f.name).eq_ignore_ascii_case(n)),
                _ => false,
            };
            if row {
                self.0 = true;
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        }
    }
    let mut v = V(false);
    let _ = e.visit(&mut v);
    v.0
}

fn strip(e: &Expr) -> &Expr {
    match e {
        Expr::Nested(i) => strip(i),
        _ => e,
    }
}

fn same(a: &Expr, b: &Expr) -> bool {
    let (a, b) = (strip(a), strip(b));
    let tail = |e: &Expr| match e {
        Expr::Identifier(i) => Some(i.value.to_lowercase()),
        Expr::CompoundIdentifier(p) => p.last().map(|i| i.value.to_lowercase()),
        _ => None,
    };
    // `t.id = id`, but not `a.id = b.id`.
    let bare = matches!(a, Expr::Identifier(_)) || matches!(b, Expr::Identifier(_));
    a == b || (bare && tail(a).is_some() && tail(a) == tail(b))
}

fn compare(a: &Const, b: &Const) -> Option<std::cmp::Ordering> {
    if let (Const::Str(a), Const::Str(b)) = (a, b) {
        return Some(a.cmp(b));
    }
    a.number()?.partial_cmp(&b.number()?)
}

fn eval(e: &Expr) -> Const {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let not = |c: Const| match c {
        Const::Null | Const::Opaque | Const::Row => c,
        other => other.truth().map_or(Const::Opaque, |b| Const::Bool(!b)),
    };
    let flip = |c: Const, negated: bool| if negated { not(c) } else { c };
    let fallback = || {
        if depends_on_row(e) {
            Const::Row
        } else {
            Const::Opaque
        }
    };
    match e {
        Expr::Nested(i) | Expr::Collate { expr: i, .. } | Expr::IsTrue(i) => eval(i),
        Expr::Cast { expr, .. } | Expr::Convert { expr, .. } => eval(expr),
        Expr::Tuple(items) if items.len() == 1 => eval(&items[0]),
        Expr::Value(v) => match &v.value {
            Value::Number(n, _) => n.parse().map_or(Const::Opaque, Const::Num),
            Value::Boolean(b) => Const::Bool(*b),
            Value::Null => Const::Null,
            Value::SingleQuotedString(s)
            | Value::DoubleQuotedString(s)
            | Value::NationalStringLiteral(s) => Const::Str(s.clone()),
            Value::Placeholder(_) => Const::Row,
            _ => Const::Opaque,
        },
        Expr::IsNotTrue(i) | Expr::IsFalse(i) => match eval(i) {
            Const::Row => Const::Row,
            Const::Null => Const::Bool(matches!(e, Expr::IsNotTrue(_))),
            c => not(c),
        },
        Expr::IsNotFalse(i) => match eval(i) {
            Const::Null => Const::Bool(true),
            c => c,
        },
        Expr::IsNull(i) | Expr::IsUnknown(i) => match eval(i) {
            Const::Null => Const::Bool(true),
            c @ (Const::Row | Const::Opaque) => c,
            _ => Const::Bool(false),
        },
        Expr::IsNotNull(i) | Expr::IsNotUnknown(i) => match eval(i) {
            Const::Null => Const::Bool(false),
            c @ (Const::Row | Const::Opaque) => c,
            _ => Const::Bool(true),
        },
        Expr::IsNotDistinctFrom(a, b) if same(a, b) => Const::Bool(true),
        Expr::IsDistinctFrom(a, b) if same(a, b) => Const::Bool(false),
        Expr::UnaryOp { op, expr } => {
            let v = eval(expr);
            match (op, &v) {
                (UnaryOperator::Not | UnaryOperator::BangNot, _) => not(v),
                (UnaryOperator::Minus, Const::Num(n)) => Const::Num(-n),
                (UnaryOperator::Plus, Const::Num(_)) => v,
                _ => fallback(),
            }
        }
        Expr::Between {
            expr,
            negated,
            low,
            high,
        } => {
            let (v, l, h) = (eval(expr), eval(low), eval(high));
            if same(expr, low) && same(expr, high) {
                return flip(Const::Bool(true), *negated);
            }
            match (compare(&v, &l), compare(&v, &h)) {
                (Some(a), Some(b)) => flip(Const::Bool(a != Less && b != Greater), *negated),
                _ => fallback(),
            }
        }
        Expr::In {
            expr,
            target: InTarget::List(list),
            negated,
            ..
        } => {
            if list.iter().any(|i| same(i, expr)) {
                return flip(Const::Bool(true), *negated);
            }
            let v = eval(expr);
            let hits: Option<Vec<bool>> = list
                .iter()
                .map(|i| compare(&v, &eval(i)).map(|o| o == Equal))
                .collect();
            match hits {
                Some(h) => flip(Const::Bool(h.contains(&true)), *negated),
                None => fallback(),
            }
        }
        Expr::Like {
            negated,
            expr,
            pattern,
            ..
        }
        | Expr::ILike {
            negated,
            expr,
            pattern,
            ..
        } => {
            match eval(pattern) {
                // `column LIKE '%'` only excludes nulls.
                Const::Str(p) if !p.is_empty() && p.chars().all(|c| c == '%') => {
                    flip(Const::Bool(true), *negated)
                }
                Const::Str(p) if !p.contains(['%', '_']) => match eval(expr) {
                    Const::Str(s) => flip(Const::Bool(s.eq_ignore_ascii_case(&p)), *negated),
                    _ => fallback(),
                },
                _ if same(expr, pattern) => flip(Const::Bool(true), *negated),
                _ => fallback(),
            }
        }
        Expr::Exists { subquery, negated } => {
            // EXISTS (SELECT 1): without FROM or WHERE there is always a row.
            let always = matches!(subquery.body.as_ref(), SetExpr::Select(s)
                if s.from.is_empty() && s.selection.as_ref().is_none_or(always_true) && s.having.is_none())
                && subquery.limit_clause.is_none();
            if always {
                Const::Bool(!negated)
            } else {
                Const::Row
            }
        }
        Expr::Subquery(q) => match q.body.as_ref() {
            SetExpr::Select(s) if s.from.is_empty() && s.selection.is_none() => match s
                .projection
                .as_slice()
            {
                [SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. }] => eval(e),
                _ => Const::Row,
            },
            _ => Const::Row,
        },
        Expr::BinaryOp { left, op, right } => {
            let (l, r) = (eval(left), eval(right));
            match op {
                BinaryOperator::And => match (l.truth(), r.truth()) {
                    (Some(false), _) | (_, Some(false)) => Const::Bool(false),
                    (Some(true), Some(true)) => Const::Bool(true),
                    _ => fallback(),
                },
                BinaryOperator::Or => {
                    if l.truth() == Some(true)
                        || r.truth() == Some(true)
                        || complementary(left, right)
                    {
                        return Const::Bool(true);
                    }
                    match (l.truth(), r.truth()) {
                        (Some(false), Some(false)) => Const::Bool(false),
                        _ => fallback(),
                    }
                }
                BinaryOperator::Xor => match (l.truth(), r.truth()) {
                    (Some(a), Some(b)) => Const::Bool(a != b),
                    _ => fallback(),
                },
                BinaryOperator::Eq
                | BinaryOperator::Spaceship
                | BinaryOperator::NotEq
                | BinaryOperator::Lt
                | BinaryOperator::LtEq
                | BinaryOperator::Gt
                | BinaryOperator::GtEq => {
                    let test = |o| match op {
                        BinaryOperator::Eq | BinaryOperator::Spaceship => o == Equal,
                        BinaryOperator::NotEq => o != Equal,
                        BinaryOperator::Lt => o == Less,
                        BinaryOperator::LtEq => o != Greater,
                        BinaryOperator::Gt => o == Greater,
                        _ => o != Less,
                    };
                    if same(left, right) {
                        return Const::Bool(test(Equal));
                    }
                    if matches!((&l, &r), (Const::Null, _) | (_, Const::Null)) {
                        return Const::Null;
                    }
                    compare(&l, &r).map_or_else(fallback, |o| Const::Bool(test(o)))
                }
                _ => {
                    let math = l.number().zip(r.number()).and_then(|(a, b)| match op {
                        BinaryOperator::Plus => Some(a + b),
                        BinaryOperator::Minus => Some(a - b),
                        BinaryOperator::Multiply => Some(a * b),
                        BinaryOperator::Divide if b != 0.0 => Some(a / b),
                        BinaryOperator::Modulo if b != 0.0 => Some(a % b),
                        _ => None,
                    });
                    math.map_or_else(fallback, Const::Num)
                }
            }
        }
        _ => fallback(),
    }
}

/// `x IS NULL OR x IS NOT NULL`, `a OR NOT a`, `x = 1 OR x <> 1`.
fn complementary(a: &Expr, b: &Expr) -> bool {
    let pair = |a: &Expr, b: &Expr| match (strip(a), strip(b)) {
        (Expr::IsNull(x), Expr::IsNotNull(y)) => same(x, y),
        (
            x,
            Expr::UnaryOp {
                op: UnaryOperator::Not,
                expr,
            },
        ) => same(x, expr),
        (
            Expr::BinaryOp {
                left: l1,
                op: o1,
                right: r1,
            },
            Expr::BinaryOp {
                left: l2,
                op: o2,
                right: r2,
            },
        ) => {
            use BinaryOperator::{Eq, Gt, GtEq, Lt, LtEq, NotEq};
            same(l1, l2)
                && same(r1, r2)
                && matches!(
                    (o1, o2),
                    (Eq, NotEq)
                        | (Lt, GtEq)
                        | (LtEq, Gt)
                        | (LtEq, GtEq)
                        | (LtEq, NotEq)
                        | (GtEq, NotEq)
                )
        }
        _ => false,
    };
    pair(a, b) || pair(b, a)
}

/// Statements of the script that require typed confirmation, in the order they appear.
pub(crate) fn inspect(script: &str, flavor: Flavor) -> Vec<Danger> {
    let mut out: Vec<Danger> = Vec::new();
    let mut splitter = Splitter::new(script);
    while let Some(sql) = splitter.next(flavor) {
        let parsed = Parsed::new(sql, flavor);
        out.extend(parsed.dangers());
        // Changes the lexing of the rest of the script: what follows may not be what it seems.
        let relexes = parsed.first_is(&["SET"])
            && ((parsed.mentions("sql_mode")
                && (parsed.mentions("NO_BACKSLASH_ESCAPES") || parsed.mentions("ANSI")))
                || parsed.mentions("standard_conforming_strings"));
        if relexes {
            out.push(Danger {
                kind: DangerKind::Unparsed,
                statement: sql.to_owned(),
                confirm: parsed.first().to_uppercase(),
            });
        }
    }
    out
}

/// Checks the typed texts. `Unparsed` only requires confirmation in production.
pub(crate) fn check_confirmations(
    dangers: &[Danger],
    typed: &[String],
    production: bool,
) -> Result<()> {
    for (i, d) in dangers.iter().enumerate() {
        let needed = production || d.kind != DangerKind::Unparsed;
        if needed && typed.get(i).is_none_or(|t| t.trim() != d.confirm) {
            return Err(Error::new(
                ErrorCode::ConfirmationRequired,
                format!("statement requires typing \"{}\" to confirm", d.confirm),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use DangerKind::{
        DeleteWithoutWhere as Del, Drop, Truncate, Unparsed, UpdateWithoutWhere as Upd,
    };
    use DbDriver::{Mysql, Postgres, Sqlite};

    const ALL: [DbDriver; 3] = [Mysql, Postgres, Sqlite];

    fn kinds(d: DbDriver, sql: &str) -> Vec<(DangerKind, String)> {
        inspect(sql, Flavor::new(d))
            .into_iter()
            .map(|d| (d.kind, d.confirm))
            .collect()
    }
    #[track_caller]
    fn check(d: DbDriver, sql: &str, expected: &[(DangerKind, &str)]) {
        let expected: Vec<_> = expected
            .iter()
            .map(|(k, n)| (*k, (*n).to_owned()))
            .collect();
        assert_eq!(kinds(d, sql), expected, "{d:?}: {sql}");
    }

    #[test]
    fn missing_where() {
        for d in ALL {
            check(d, "DELETE FROM users", &[(Del, "users")]);
            check(d, "delete from users;", &[(Del, "users")]);
            check(d, "UPDATE users SET a = 1", &[(Upd, "users")]);
            check(d, "UPDATE app.users SET a = 1", &[(Upd, "users")]);
            check(
                d,
                "UPDATE users SET a = (SELECT b FROM c WHERE c.id = 1)",
                &[(Upd, "users")],
            );
            check(d, "DELETE FROM users WHERE id = 1", &[]);
            check(d, "UPDATE users SET a = 1 WHERE id = 1", &[]);
            check(d, "DELETE FROM users WHERE id IN (SELECT id FROM x)", &[]);
            check(
                d,
                "SELECT 1; DELETE FROM a; UPDATE b SET c=1; SELECT 2",
                &[(Del, "a"), (Upd, "b")],
            );
        }
        check(
            Mysql,
            "DELETE a FROM a JOIN b ON a.id = b.id",
            &[(Del, "a")],
        );
        check(
            Mysql,
            "UPDATE a JOIN b ON a.id = b.id SET a.x = 1",
            &[(Upd, "a")],
        );
        check(Mysql, "DELETE FROM users LIMIT 10", &[(Del, "users")]);
        check(
            Mysql,
            "DELETE FROM users ORDER BY id LIMIT 10",
            &[(Del, "users")],
        );
        check(Postgres, "DELETE FROM users RETURNING *", &[(Del, "users")]);
        check(Postgres, "DELETE FROM a USING b", &[(Del, "a")]);
        check(Postgres, "UPDATE ONLY users SET a = 1", &[(Upd, "users")]);
        check(Postgres, "DELETE FROM ONLY users", &[(Del, "users")]);
    }

    #[test]
    fn comments_and_strings_do_not_hide_or_fake() {
        for d in ALL {
            check(d, "DELETE FROM users -- WHERE id = 1", &[(Del, "users")]);
            check(d, "DELETE FROM users /* WHERE id = 1 */", &[(Del, "users")]);
            check(
                d,
                "/* oi */ DELETE /* x */ FROM /* y */ users",
                &[(Del, "users")],
            );
            check(d, "-- DELETE FROM users\nSELECT 1", &[]);
            check(d, "SELECT 'DELETE FROM users; DROP TABLE x'", &[]);
            check(
                d,
                "INSERT INTO log VALUES ('DROP TABLE x; TRUNCATE y')",
                &[],
            );
            check(
                d,
                "UPDATE users SET a = 'x WHERE id = 1'",
                &[(Upd, "users")],
            );
        }
        check(Mysql, "DELETE FROM users # WHERE id = 1", &[(Del, "users")]);
        check(
            Postgres,
            "DELETE FROM users /* /* */ WHERE id = 1 */",
            &[(Del, "users")],
        );
        check(
            Mysql,
            "UPDATE t SET a = 'x\\' WHERE id = 1 -- '",
            &[(Upd, "t")],
        );
        check(Postgres, "UPDATE t SET a = 'x\\' WHERE id = 1 -- '", &[]);
        check(Postgres, "SELECT $$ DROP TABLE x $$", &[]);
    }

    #[test]
    fn executable_comments() {
        check(Mysql, "/*! DELETE FROM users */", &[(Del, "users")]);
        check(Mysql, "/*!50000 DROP TABLE users */", &[(Drop, "users")]);
        check(Mysql, "/*M!100000 DROP TABLE users */", &[(Drop, "users")]);
        // An older server ignores the WHERE.
        check(
            Mysql,
            "DELETE FROM users /*!99999 WHERE id = 1 */",
            &[(Del, "users")],
        );
        check(Mysql, "/*!40101 SET NAMES utf8 */", &[]);
        check(Mysql, "SELECT /*+ MAX_EXECUTION_TIME(1000) */ 1", &[]);
    }

    #[test]
    fn always_true_conditions() {
        for d in ALL {
            for w in [
                "1=1",
                "1",
                "TRUE",
                "'a'='a'",
                "(1=1)",
                "((1))",
                "NOT 0",
                "NOT FALSE",
                "1=1 OR id=5",
                "id=5 OR 1=1",
                "1<2",
                "2>=2",
                "1<>2",
                "1+1=2",
                "id=id",
                "users.id = id",
                "id>=id",
                "1 IN (1,2)",
                "id IN (id)",
                "1 BETWEEN 0 AND 2",
                "id IS NULL OR id IS NOT NULL",
                "id = 1 OR id <> 1",
                "id = 1 OR NOT id = 1",
                "name LIKE '%'",
                "EXISTS (SELECT 1)",
                "NULL IS NULL",
                "1 IS NOT NULL",
                "1=1 AND 2=2",
                "NOT (1=2)",
                "-1 < 0",
                "'1'",
                "abs(1) = 1",
                "(SELECT 1)",
                "(SELECT 1) = 1",
                "id < 5 OR id >= 5",
            ] {
                check(
                    d,
                    &format!("DELETE FROM users WHERE {w}"),
                    &[(Del, "users")],
                );
                check(
                    d,
                    &format!("UPDATE users SET a=1 WHERE {w}"),
                    &[(Upd, "users")],
                );
            }
            for w in [
                "id=1",
                "1=1 AND id=5",
                "1=2",
                "0",
                "FALSE",
                "NULL",
                "id",
                "id=other",
                "a.id=b.id",
                "id IS NOT NULL",
                "id IN (1,2)",
                "id BETWEEN 1 AND 2",
                "name LIKE 'a%'",
                "EXISTS (SELECT 1 FROM x WHERE x.id=users.id)",
                "id = (SELECT max(id) FROM x)",
                "1=2 OR id=3",
                "id <> id",
                "lower(name) = 'a'",
                "'a'='b'",
                "id > 0",
                "created_at < now()",
            ] {
                check(d, &format!("DELETE FROM users WHERE {w}"), &[]);
            }
        }
        check(Mysql, "DELETE FROM users WHERE 1 <=> 1", &[(Del, "users")]);
        check(
            Mysql,
            "DELETE FROM users WHERE \"1\"=\"1\"",
            &[(Del, "users")],
        );
        check(Mysql, "DELETE FROM users WHERE @a = @a", &[(Del, "users")]);
        check(Mysql, "DELETE FROM users WHERE 1 || 0", &[(Del, "users")]);
        check(
            Postgres,
            "DELETE FROM users WHERE id IS NOT DISTINCT FROM id",
            &[(Del, "users")],
        );
        check(
            Postgres,
            "DELETE FROM users WHERE now() > '2020-01-01'",
            &[(Del, "users")],
        );
        check(
            Postgres,
            "DELETE FROM users WHERE 1::bool",
            &[(Del, "users")],
        );
    }

    #[test]
    fn dml_inside_cte_and_wrappers() {
        check(
            Postgres,
            "WITH d AS (DELETE FROM users RETURNING *) SELECT * FROM d",
            &[(Del, "users")],
        );
        check(
            Postgres,
            "WITH d AS (DELETE FROM users WHERE id=1 RETURNING *) SELECT * FROM d",
            &[],
        );
        check(
            Postgres,
            "WITH u AS (UPDATE a SET x=1 RETURNING *), d AS (DELETE FROM b) SELECT 1",
            &[(Upd, "a"), (Del, "b")],
        );
        for d in [Mysql, Postgres, Sqlite] {
            check(
                d,
                "WITH x AS (SELECT 1) DELETE FROM users",
                &[(Del, "users")],
            );
            check(
                d,
                "WITH x AS (SELECT 1 WHERE 1=2) UPDATE users SET a=1",
                &[(Upd, "users")],
            );
        }
        check(
            Postgres,
            "EXPLAIN ANALYZE DELETE FROM users",
            &[(Del, "users")],
        );
        check(
            Postgres,
            "EXPLAIN (ANALYZE, BUFFERS) DELETE FROM users",
            &[(Del, "users")],
        );
        check(Postgres, "EXPLAIN DELETE FROM users", &[]);
        check(
            Postgres,
            "PREPARE p AS DELETE FROM users",
            &[(Del, "users")],
        );
        check(
            Mysql,
            "PREPARE p FROM 'DELETE FROM users'",
            &[(Del, "users")],
        );
        check(Mysql, "PREPARE p FROM @sql", &[(Unparsed, "PREPARE")]);
        check(
            Postgres,
            "DO $$ BEGIN DELETE FROM users; END $$",
            &[(Del, "users")],
        );
        check(
            Postgres,
            "DO $$ BEGIN DELETE FROM users WHERE id = 1; END $$",
            &[],
        );
        check(
            Postgres,
            "DO $$ BEGIN EXECUTE 'x' || 'y'; END $$",
            &[(Unparsed, "DO")],
        );
        check(
            Postgres,
            "MERGE INTO a USING b ON 1=1 WHEN MATCHED THEN DELETE",
            &[(Del, "a")],
        );
        check(
            Postgres,
            "MERGE INTO a USING b ON a.id=b.id WHEN MATCHED THEN DELETE",
            &[],
        );
    }

    #[test]
    fn drops_and_truncates() {
        for d in ALL {
            check(d, "DROP TABLE users", &[(Drop, "users")]);
            check(d, "DROP TABLE IF EXISTS app.users", &[(Drop, "users")]);
            check(d, "drop view v", &[(Drop, "v")]);
            check(d, "DROP INDEX i", &[(Drop, "i")]);
            check(d, "ALTER TABLE users DROP COLUMN email", &[(Drop, "email")]);
            check(d, "ALTER TABLE users ADD COLUMN email text", &[]);
            check(d, "DROP TRIGGER t", &[(Drop, "t")]);
        }
        check(Mysql, "DROP TABLE a, b", &[(Drop, "a"), (Drop, "b")]);
        check(Mysql, "DROP DATABASE prod", &[(Drop, "prod")]);
        check(Mysql, "DROP SCHEMA `prod`", &[(Drop, "prod")]);
        check(Mysql, "DROP PROCEDURE p", &[(Drop, "p")]);
        check(Mysql, "DROP USER 'x'@'%'", &[(Drop, "x")]);
        check(Mysql, "TRUNCATE users", &[(Truncate, "users")]);
        check(Mysql, "TRUNCATE TABLE users", &[(Truncate, "users")]);
        check(Mysql, "SELECT TRUNCATE(1.5, 1)", &[]);
        check(Mysql, "ALTER TABLE t DROP PARTITION p0", &[(Drop, "p0")]);
        check(
            Mysql,
            "ALTER TABLE t TRUNCATE PARTITION p0",
            &[(Truncate, "p0")],
        );
        check(
            Mysql,
            "CREATE OR REPLACE TABLE users (id int)",
            &[(Drop, "users")],
        );
        check(Mysql, "ALTER TABLE t DROP INDEX i", &[]);
        check(
            Postgres,
            "TRUNCATE a, b CASCADE",
            &[(Truncate, "a"), (Truncate, "b")],
        );
        check(Postgres, "DROP FUNCTION app.f(int)", &[(Drop, "f")]);
        check(Postgres, "DROP EXTENSION citext", &[(Drop, "citext")]);
        check(Postgres, "DROP SCHEMA app CASCADE", &[(Drop, "app")]);
        check(Postgres, "DROP MATERIALIZED VIEW mv", &[(Drop, "mv")]);
        check(Postgres, "DROP OWNED BY bob", &[(Drop, "BY")]);
        check(Postgres, "ALTER TABLE t ALTER COLUMN c DROP NOT NULL", &[]);
    }

    #[test]
    fn ordinary_statements_are_quiet() {
        for d in ALL {
            for s in [
                "SELECT * FROM t",
                "SELECT 1",
                "INSERT INTO t VALUES (1)",
                "CREATE TABLE x (id int)",
                "BEGIN",
                "COMMIT",
                "ROLLBACK",
                "CREATE INDEX i ON t (a)",
                "SELECT \"update\" FROM t",
                "SELECT t.delete FROM t",
            ] {
                check(d, s, &[]);
            }
        }
        for s in [
            "SHOW TABLES",
            "SHOW CREATE TABLE t",
            "SELECT * FROM t FOR UPDATE",
            "SET @a = 1",
            "USE x",
            "DESCRIBE t",
            "INSERT INTO t VALUES (1) ON DUPLICATE KEY UPDATE a = 1",
            "REPLACE INTO t VALUES (1)",
            "OPTIMIZE TABLE t",
            "SHOW ENGINE INNODB STATUS",
            "CALL p()",
            "SHOW VARIABLES LIKE 'a%'",
            "FLUSH TABLES",
            "CREATE TABLE a (id int, FOREIGN KEY (id) REFERENCES b (id) ON DELETE CASCADE ON UPDATE CASCADE)",
            "CREATE TRIGGER t BEFORE INSERT ON a FOR EACH ROW BEGIN DELETE FROM b; END",
        ] {
            check(Mysql, s, &[]);
        }
        for s in [
            "SELECT * FROM t FOR NO KEY UPDATE",
            "INSERT INTO t VALUES (1) ON CONFLICT DO UPDATE SET a = 1",
            "CREATE FUNCTION f() RETURNS void AS $$ DELETE FROM t $$ LANGUAGE sql",
            "VACUUM FULL t",
            "LISTEN x",
            "COPY t TO STDOUT",
            "GRANT UPDATE, DELETE ON t TO bob",
            "SHOW ALL",
            "REFRESH MATERIALIZED VIEW v",
        ] {
            check(Postgres, s, &[]);
        }
        check(Sqlite, "PRAGMA table_info(t)", &[]);
        check(Sqlite, "INSERT OR REPLACE INTO t VALUES (1)", &[]);
        check(Sqlite, "VACUUM", &[]);
    }

    #[test]
    fn unparsable_is_conservative() {
        for d in ALL {
            check(d, "FROBNICATE the database", &[(Unparsed, "FROBNICATE")]);
            check(
                d,
                "DELETE FROM users WHERE id = 1 FROB GRR",
                &[(Unparsed, "DELETE")],
            );
            check(d, "DELETE FROM users FROB GRR ZZ", &[(Del, "users")]);
            check(d, "SELECT 'open", &[(Unparsed, "SELECT")]);
        }
        check(
            Mysql,
            "SET sql_mode='NO_BACKSLASH_ESCAPES'",
            &[(Unparsed, "SET")],
        );
        check(Mysql, "SET sql_mode='STRICT_ALL_TABLES'", &[]);
        // Absurd nesting must neither overflow the stack nor pass unnoticed.
        let deep = format!(
            "DELETE FROM users WHERE {}1{}",
            "(".repeat(5000),
            ")".repeat(5000)
        );
        assert!(!kinds(Postgres, &deep).is_empty());
    }

    #[test]
    fn mode_changes_the_reading() {
        let sql = r"SELECT '\'; DELETE FROM t; -- '";
        assert!(kinds(Mysql, sql).is_empty());
        let strict = Flavor {
            backslash: false,
            ..Flavor::new(Mysql)
        };
        assert_eq!(inspect(sql, strict).len(), 1);
    }

    #[test]
    fn confirmations() {
        let d = inspect("DELETE FROM a; DROP TABLE b", Flavor::new(Mysql));
        let ok = |t: &[&str]| {
            check_confirmations(
                &d,
                &t.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
                false,
            )
            .is_ok()
        };
        assert!(ok(&["a", "b"]));
        assert!(ok(&[" a ", "b"]));
        assert!(!ok(&["a"]) && !ok(&["b", "a"]) && !ok(&[]) && !ok(&["A", "b"]));
        let u = inspect("FROB x", Flavor::new(Mysql));
        assert!(check_confirmations(&u, &[], false).is_ok());
        assert!(check_confirmations(&u, &[], true).is_err());
    }

    #[test]
    fn read_only_rules() {
        let ro = |d, s: &str| Parsed::new(s, Flavor::new(d)).check_read_only().is_ok();
        for d in ALL {
            for s in [
                "SELECT 1",
                "(SELECT 1)",
                "WITH a AS (SELECT 1) SELECT * FROM a",
                "BEGIN",
                "COMMIT",
                "EXPLAIN SELECT 1",
            ] {
                assert!(ro(d, s), "{d:?} {s}");
            }
            for s in [
                "INSERT INTO t VALUES (1)",
                "UPDATE t SET a=1 WHERE id=1",
                "DELETE FROM t WHERE id=1",
                "DROP TABLE t",
                "CREATE TABLE t (id int)",
                "ALTER TABLE t ADD c int",
                "TRUNCATE t",
                "CALL p()",
                "GRANT ALL ON t TO x",
                "WITH a AS (SELECT 1) DELETE FROM t WHERE id=1",
                "FROB",
                "",
                "SELECT 'x",
            ] {
                assert!(!ro(d, s), "{d:?} {s}");
            }
        }
        for s in [
            "SET SESSION TRANSACTION READ WRITE",
            "SET transaction_read_only = 0",
            "SET SESSION `transaction_read_only`=OFF",
            "SET @@session.transaction_read_only=0",
            "START TRANSACTION READ WRITE",
            "SET GLOBAL read_only=0",
            "SELECT 1 INTO OUTFILE '/tmp/x'",
            "PREPARE s FROM 'DROP TABLE t'",
            "EXECUTE s",
            "/*! DROP TABLE t */",
            "SELECT 1 /*! INTO OUTFILE 'x' */",
            "SET PERSIST x=1",
            "ANALYZE TABLE t",
            "LOCK TABLES t WRITE",
            "SELECT 1 /*!50000 ; DROP TABLE t */",
            "START SLAVE",
            "SET tx_read_only=0",
        ] {
            assert!(!ro(Mysql, s), "{s}");
        }
        for s in [
            "SHOW TABLES",
            "SET NAMES utf8mb4",
            "SET @a=1",
            "USE x",
            "START TRANSACTION",
            "DESC t",
            "SELECT * FROM t FOR UPDATE",
            "SET SESSION TRANSACTION READ ONLY",
        ] {
            assert!(ro(Mysql, s), "{s}");
        }
        for s in [
            "SET default_transaction_read_only = off",
            "SET \"default_transaction_read_only\" = off",
            "RESET ALL",
            "SELECT set_config('default_transaction_read_only','off',false)",
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
            "BEGIN READ WRITE",
            "BEGIN ISOLATION LEVEL SERIALIZABLE, READ WRITE",
            "DISCARD ALL",
            "DO $$ BEGIN END $$",
            "COPY t TO PROGRAM 'x'",
            "SELECT * INTO x FROM t",
            "EXPLAIN ANALYZE DELETE FROM t",
            "EXPLAIN (ANALYZE) INSERT INTO t VALUES (1)",
            "SET ROLE x",
            "PREPARE TRANSACTION 'x'",
            "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
            "RESET default_transaction_read_only",
        ] {
            assert!(!ro(Postgres, s), "{s}");
        }
        for s in [
            "SHOW ALL",
            "SET search_path = a",
            "EXPLAIN ANALYZE SELECT 1",
            "TABLE t",
            "VALUES (1)",
            "RESET search_path",
            "DECLARE c CURSOR FOR SELECT 1",
        ] {
            assert!(ro(Postgres, s), "{s}");
        }
        for s in [
            "PRAGMA query_only = 0",
            "PRAGMA journal_mode = WAL",
            "PRAGMA user_version(3)",
            "ATTACH 'x' AS y",
            "VACUUM",
            "PRAGMA wal_checkpoint",
        ] {
            assert!(!ro(Sqlite, s), "{s}");
        }
        assert!(ro(Sqlite, "PRAGMA table_info(t)") && ro(Sqlite, "PRAGMA user_version"));
    }

    #[test]
    fn simple_selects() {
        let table = |d, s: &str| {
            Parsed::new(s, Flavor::new(d))
                .simple_select()
                .map(|s| s.table.join("."))
        };
        for d in ALL {
            assert_eq!(table(d, "SELECT * FROM t").as_deref(), Some("t"));
            assert_eq!(
                table(
                    d,
                    "SELECT x.*, id FROM a.t AS x WHERE id > 1 ORDER BY id LIMIT 5"
                )
                .as_deref(),
                Some("a.t")
            );
            for s in [
                "SELECT * FROM a, b",
                "SELECT * FROM a JOIN b ON 1=1",
                "SELECT DISTINCT * FROM t",
                "SELECT a, count(*) FROM t GROUP BY a",
                "SELECT * FROM (SELECT * FROM t) x",
                "SELECT 1",
                "SELECT * FROM t UNION SELECT * FROM t",
                "WITH t AS (SELECT 1) SELECT * FROM t",
            ] {
                assert_eq!(table(d, s), None, "{s}");
            }
        }
        assert_eq!(table(Postgres, "SELECT * FROM Foo").as_deref(), Some("foo"));
        assert_eq!(
            table(Postgres, "SELECT * FROM \"Foo\"").as_deref(),
            Some("Foo")
        );
        assert_eq!(table(Postgres, "SELECT * FROM generate_series(1,2)"), None);
        let items = Parsed::new(
            "SELECT id, a+1 AS b, c AS d, e AS E FROM t",
            Flavor::new(Mysql),
        )
        .simple_select();
        use Projected::{Column, Computed};
        assert_eq!(
            items.map(|s| s.items),
            Some(vec![Column, Computed, Computed, Column])
        );
    }

    #[test]
    fn classification() {
        let p = |s| Parsed::new(s, Flavor::new(Postgres));
        assert_eq!(p("BEGIN").transaction_effect(), Some(true));
        assert_eq!(
            p("start transaction read only").transaction_effect(),
            Some(true)
        );
        assert_eq!(p("COMMIT").transaction_effect(), Some(false));
        assert_eq!(p("COMMIT AND CHAIN").transaction_effect(), Some(true));
        assert_eq!(p("ROLLBACK TO x").transaction_effect(), None);
        assert_eq!(p("ROLLBACK").transaction_effect(), Some(false));
        assert_eq!(p("SELECT 1").transaction_effect(), None);
        assert!(p("SELECT 1").is_pure_query() && p("TABLE x").is_pure_query());
        assert!(!p("SELECT 1 INTO x").is_pure_query());
        assert!(p("COPY t FROM STDIN").is_copy_stream());
    }

    #[test]
    fn other_sql_dialects() {
        use DbDriver::{Clickhouse, Oracle, Sqlserver};
        for d in [Sqlserver, Oracle, Clickhouse] {
            check(d, "DROP TABLE users", &[(Drop, "users")]);
            check(d, "TRUNCATE TABLE users", &[(Truncate, "users")]);
            check(d, "DELETE FROM users WHERE id = 1", &[]);
            check(d, "SELECT 'DROP TABLE x'", &[]);
            check(d, "DELETE FROM users", &[(Del, "users")]);
        }
        for d in [Sqlserver, Oracle] {
            check(d, "UPDATE app.users SET a = 1", &[(Upd, "users")]);
            check(d, "UPDATE users SET a = 1 WHERE 1 = 1", &[(Upd, "users")]);
        }
        check(Sqlserver, "DELETE [us]]ers]", &[(Del, "us]ers")]);
        check(Sqlserver, "SELECT 1\nGO\nDROP TABLE a", &[(Drop, "a")]);
        check(Sqlserver, "IF 1 = 1 DELETE FROM users", &[(Del, "users")]);
        check(Oracle, "BEGIN DELETE FROM users; END;", &[(Del, "users")]);
        check(Oracle, "SELECT q'[; DROP TABLE x]' FROM dual", &[]);
        check(Clickhouse, "ALTER TABLE t DELETE WHERE 1", &[(Del, "t")]);
        check(
            Clickhouse,
            "ALTER TABLE app.t ON CLUSTER c DELETE WHERE id = 1",
            &[],
        );
        check(Clickhouse, "ALTER TABLE t DROP COLUMN a", &[(Drop, "a")]);
        check(
            Clickhouse,
            "ALTER TABLE t UPDATE a = 1 WHERE 1",
            &[(Upd, "t")],
        );
    }

    #[test]
    fn read_only_in_other_dialects() {
        use DbDriver::{Clickhouse, Oracle, Sqlserver};
        let allowed = |d, sql: &str| Parsed::new(sql, Flavor::new(d)).check_read_only().is_ok();
        for d in [Sqlserver, Oracle, Clickhouse] {
            assert!(allowed(d, "SELECT * FROM t WHERE a = 'delete'"), "{d:?}");
            assert!(
                allowed(d, "WITH x AS (SELECT 1 AS a FROM t) SELECT * FROM x"),
                "{d:?}"
            );
            for sql in [
                "INSERT INTO t VALUES (1)",
                "DROP TABLE t",
                "GRANT SELECT ON t TO u",
            ] {
                assert!(!allowed(d, sql), "{d:?}: {sql}");
            }
        }
        for sql in [
            "SELECT * INTO b FROM a",
            "EXEC p",
            "WITH x AS (SELECT 1 AS a) DELETE FROM x",
            "SELECT * FROM OPENROWSET('a', 'b', 'DELETE FROM c')",
        ] {
            assert!(!allowed(Sqlserver, sql), "{sql}");
        }
        for sql in ["BEGIN NULL; END;", "CALL p()", "SET TRANSACTION READ WRITE"] {
            assert!(!allowed(Oracle, sql), "{sql}");
        }
        for sql in ["SYSTEM SHUTDOWN", "KILL QUERY WHERE 1"] {
            assert!(!allowed(Clickhouse, sql), "{sql}");
        }
    }
}
