//! Minimal lexer for the SQL dialects: only what is needed to split scripts and locate words
//! outside strings and comments with the same rules as the server.
use hostdeck_core::model::DbDriver;

/// Session options that change the server's lexing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Flavor {
    pub driver: DbDriver,
    /// `\` escapes inside '...': ClickHouse, MySQL without NO_BACKSLASH_ESCAPES or old Postgres.
    pub backslash: bool,
    /// MySQL with ANSI_QUOTES: "..." is an identifier.
    pub ansi_quotes: bool,
}

impl Flavor {
    pub fn new(driver: DbDriver) -> Self {
        Self {
            driver,
            backslash: matches!(driver, DbDriver::Mysql | DbDriver::Clickhouse),
            ansi_quotes: driver != DbDriver::Mysql,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Word,
    QuotedIdent,
    Str,
    /// `$tag$...$tag$`.
    Dollar,
    Number,
    Punct,
    /// Opening/closing of `/*! ... */`, whose content MySQL executes.
    ExecOpen,
    ExecClose,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    /// String, identifier or comment that was not closed.
    pub broken: bool,
}

impl Token {
    pub fn text<'a>(&self, src: &'a str) -> &'a str {
        src.get(self.start..self.end).unwrap_or("")
    }
    pub fn is_word(&self, src: &str, word: &str) -> bool {
        self.kind == Kind::Word && self.text(src).eq_ignore_ascii_case(word)
    }
    pub fn is_punct(&self, src: &str, p: &str) -> bool {
        self.kind == Kind::Punct && self.text(src) == p
    }
    /// Content of a quoted string or identifier, without quotes or escapes.
    pub fn unquoted(&self, src: &str, flavor: Flavor) -> String {
        let raw = self.text(src);
        match self.kind {
            Kind::Dollar => {
                let tag = raw[1..].find('$').map_or(raw.len(), |i| i + 2);
                raw.get(tag..raw.len().saturating_sub(tag))
                    .unwrap_or("")
                    .to_owned()
            }
            // Oracle's q'[...]' has no escapes.
            Kind::Str
                if raw.contains("q'")
                    && flavor.driver == DbDriver::Oracle
                    && raw.find("q'") < Some(2) =>
            {
                raw.find('\'')
                    .and_then(|open| raw.get(open + 2..raw.len().saturating_sub(2)))
                    .unwrap_or("")
                    .to_owned()
            }
            Kind::Str | Kind::QuotedIdent => {
                let Some(open) = raw.find(['\'', '"', '`', '[']) else {
                    return raw.to_owned();
                };
                let q = raw.as_bytes()[open];
                let close = if q == b'[' { b']' } else { q };
                let body = raw.get(open + 1..raw.len().saturating_sub(1)).unwrap_or("");
                let escapes = self.kind == Kind::Str
                    && (flavor.backslash || raw[..open].eq_ignore_ascii_case("e"));
                let mut out = String::with_capacity(body.len());
                let mut chars = body.chars().peekable();
                while let Some(c) = chars.next() {
                    if c == '\\' && escapes {
                        match chars.next() {
                            Some('n') => out.push('\n'),
                            Some('t') => out.push('\t'),
                            Some('r') => out.push('\r'),
                            Some('0') => out.push('\0'),
                            Some(o) => out.push(o),
                            None => {}
                        }
                    } else {
                        out.push(c);
                        if c == close as char && chars.peek() == Some(&c) {
                            chars.next();
                        }
                    }
                }
                out
            }
            _ => raw.to_owned(),
        }
    }
}

fn is_word_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}
fn is_word_part(b: u8) -> bool {
    is_word_start(b) || b.is_ascii_digit() || b == b'$'
}

pub(crate) struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    flavor: Flavor,
    in_exec: bool,
    /// Delimiter of the DELIMITER command; it interrupts words (`END$$`).
    stop: Option<String>,
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str, flavor: Flavor) -> Self {
        Self {
            src,
            pos: 0,
            flavor,
            in_exec: false,
            stop: None,
        }
    }

    fn at(&self, i: usize) -> u8 {
        self.src.as_bytes().get(i).copied().unwrap_or(0)
    }

    fn find(&self, from: usize, needle: &str) -> Option<usize> {
        self.src.as_bytes().get(from..).and_then(|b| {
            b.windows(needle.len())
                .position(|w| w == needle.as_bytes())
                .map(|i| from + i)
        })
    }

    /// End of a quoted sequence opened at `open`, and whether it was closed.
    fn quoted(&self, open: usize, backslash: bool) -> (usize, bool) {
        let q = match self.at(open) {
            b'[' => b']',
            q => q,
        };
        let len = self.src.len();
        let mut i = open + 1;
        while i < len {
            let b = self.at(i);
            if b == b'\\' && backslash {
                i += 2;
            } else if b == q {
                // `]` cannot be doubled in SQLite.
                let doubles = q != b']' || self.flavor.driver == DbDriver::Sqlserver;
                if doubles && self.at(i + 1) == q {
                    i += 2;
                } else {
                    return (i + 1, true);
                }
            } else {
                i += 1;
            }
        }
        (len, false)
    }

    fn token(&mut self, kind: Kind, end: usize, broken: bool) -> Token {
        // A final `\` may point into the middle of a character: advance to the boundary.
        let mut end = end.min(self.src.len());
        while !self.src.is_char_boundary(end) {
            end += 1;
        }
        let t = Token {
            kind,
            start: self.pos,
            end,
            broken,
        };
        self.pos = end;
        t
    }

    /// Next code token; comments and spaces are skipped.
    pub fn next_token(&mut self) -> Option<Token> {
        use DbDriver::{Clickhouse, Mysql, Oracle, Postgres, Sqlite, Sqlserver};
        let driver = self.flavor.driver;
        loop {
            let i = self.pos;
            if i >= self.src.len() {
                return None;
            }
            let b = self.at(i);
            if b.is_ascii_whitespace()
                || b == 0x0b
                || (b == 0xEF && self.src[i..].starts_with('\u{feff}'))
            {
                self.pos += if b == 0xEF { 3 } else { 1 };
                continue;
            }
            if let Some(stop) = &self.stop
                && self.src.as_bytes()[i..].starts_with(stop.as_bytes())
            {
                let end = i + stop.len();
                return Some(self.token(Kind::Punct, end, false));
            }
            let line = (b == b'-'
                && self.at(i + 1) == b'-'
                && (driver != Mysql || i + 2 >= self.src.len() || self.at(i + 2) <= b' '))
                || (b == b'#' && driver == Mysql)
                || (b == b'#' && driver == Clickhouse && matches!(self.at(i + 1), b' ' | b'!'));
            if line {
                // Postgres also ends the comment at CR.
                let rest = &self.src.as_bytes()[i..];
                let end = rest
                    .iter()
                    .position(|c| *c == b'\n' || (*c == b'\r' && driver == Postgres));
                self.pos = end.map_or(self.src.len(), |n| i + n);
                continue;
            }
            if self.in_exec && b == b'*' && self.at(i + 1) == b'/' {
                self.in_exec = false;
                return Some(self.token(Kind::ExecClose, i + 2, false));
            }
            if b == b'/' && self.at(i + 1) == b'*' {
                if driver == Mysql && !self.in_exec {
                    let mut j = i + 2;
                    if self.at(j) == b'M' && self.at(j + 1) == b'!' {
                        j += 1;
                    }
                    if self.at(j) == b'!' {
                        j += 1;
                        while self.at(j).is_ascii_digit() {
                            j += 1;
                        }
                        self.in_exec = true;
                        return Some(self.token(Kind::ExecOpen, j, false));
                    }
                }
                let mut depth = 1u32;
                let mut j = i + 2;
                while depth > 0 && j < self.src.len() {
                    if self.at(j) == b'*' && self.at(j + 1) == b'/' {
                        depth -= 1;
                        j += 2;
                    } else if matches!(driver, Postgres | Sqlserver | Clickhouse)
                        && self.at(j) == b'/'
                        && self.at(j + 1) == b'*'
                    {
                        depth += 1;
                        j += 2;
                    } else {
                        j += 1;
                    }
                }
                // SQLite accepts a comment open until the end; in the others it is a server error.
                if depth > 0 && driver != Sqlite {
                    let end = self.src.len();
                    return Some(self.token(Kind::Punct, end, true));
                }
                self.pos = j;
                continue;
            }
            return Some(match b {
                b'\'' => {
                    let (end, ok) = self.quoted(i, self.flavor.backslash);
                    self.token(Kind::Str, end, !ok)
                }
                b'"' => {
                    let ident = driver != Mysql || self.flavor.ansi_quotes;
                    let (end, ok) = self.quoted(i, !ident && self.flavor.backslash);
                    self.token(if ident { Kind::QuotedIdent } else { Kind::Str }, end, !ok)
                }
                b'`' if !matches!(driver, Postgres | Sqlserver | Oracle) => {
                    let (end, ok) = self.quoted(i, false);
                    self.token(Kind::QuotedIdent, end, !ok)
                }
                b'[' if matches!(driver, Sqlite | Sqlserver) => {
                    let (end, ok) = self.quoted(i, false);
                    self.token(Kind::QuotedIdent, end, !ok)
                }
                b'$' if matches!(driver, Postgres | Clickhouse) => {
                    let mut j = i + 1;
                    while is_word_part(self.at(j)) && self.at(j) != b'$' {
                        j += 1;
                    }
                    if self.at(j) == b'$' && !self.at(i + 1).is_ascii_digit() {
                        let tag = &self.src[i..=j];
                        match self.find(j + 1, tag) {
                            Some(end) => self.token(Kind::Dollar, end + tag.len(), false),
                            None => self.token(Kind::Dollar, self.src.len(), true),
                        }
                    } else {
                        self.token(Kind::Punct, j.max(i + 1), false)
                    }
                }
                _ if is_word_start(b)
                    || (b == b'$' && driver == Mysql)
                    || (matches!(b, b'@' | b'#') && driver == Sqlserver) =>
                {
                    let extra = |c: u8| match driver {
                        Sqlserver => matches!(c, b'@' | b'#'),
                        Oracle => c == b'#',
                        _ => false,
                    };
                    let mut j = i + 1;
                    while (is_word_part(self.at(j)) || extra(self.at(j)))
                        && !self
                            .stop
                            .as_ref()
                            .is_some_and(|s| self.src.as_bytes()[j..].starts_with(s.as_bytes()))
                    {
                        j += 1;
                    }
                    // Prefixes glued to the string: E'..', X'..', B'..', N'..', U&'..', U&"..".
                    let word = &self.src.as_bytes()[i..j];
                    let one = word.len() == 1;
                    if driver == Oracle
                        && self.at(j) == b'\''
                        && (word.eq_ignore_ascii_case(b"q") || word.eq_ignore_ascii_case(b"nq"))
                        && let Some(open) = self.src[j + 1..].chars().next()
                    {
                        let close = match open {
                            '[' => ']',
                            '{' => '}',
                            '(' => ')',
                            '<' => '>',
                            c => c,
                        };
                        let from = j + 1 + open.len_utf8();
                        return Some(match self.find(from, &format!("{close}'")) {
                            Some(end) => self.token(Kind::Str, end + close.len_utf8() + 1, false),
                            None => self.token(Kind::Str, self.src.len(), true),
                        });
                    }
                    if self.at(j) == b'\''
                        && one
                        && matches!(b.to_ascii_lowercase(), b'e' | b'x' | b'b' | b'n')
                    {
                        let esc = self.flavor.backslash
                            || (driver == Postgres && b.eq_ignore_ascii_case(&b'e'));
                        let (end, ok) = self.quoted(j, esc);
                        return Some(self.token(Kind::Str, end, !ok));
                    }
                    if driver == Postgres
                        && one
                        && b.eq_ignore_ascii_case(&b'u')
                        && self.at(j) == b'&'
                        && matches!(self.at(j + 1), b'\'' | b'"')
                    {
                        let kind = if self.at(j + 1) == b'"' {
                            Kind::QuotedIdent
                        } else {
                            Kind::Str
                        };
                        let (end, ok) = self.quoted(j + 1, false);
                        return Some(self.token(kind, end, !ok));
                    }
                    self.token(Kind::Word, j, false)
                }
                _ if b.is_ascii_digit() || (b == b'.' && self.at(i + 1).is_ascii_digit()) => {
                    let mut j = i + 1;
                    loop {
                        let c = self.at(j);
                        let sign = matches!(c, b'+' | b'-')
                            && self.at(j - 1).eq_ignore_ascii_case(&b'e')
                            && !self.src.as_bytes()[i..].starts_with(b"0x");
                        if c.is_ascii_alphanumeric() || c == b'.' || c == b'_' || sign {
                            j += 1;
                        } else {
                            break;
                        }
                    }
                    self.token(Kind::Number, j, false)
                }
                _ => self.token(Kind::Punct, i + 1, false),
            });
        }
    }

    pub fn all(src: &'a str, flavor: Flavor) -> Vec<Token> {
        let mut lexer = Self::new(src, flavor);
        std::iter::from_fn(|| lexer.next_token()).collect()
    }
}

/// Splits a script into statements, one at a time: the session may change the `Flavor` in the
/// middle of it.
#[derive(Clone)]
pub(crate) struct Splitter<'a> {
    src: &'a str,
    pos: usize,
    delimiter: Option<String>,
}

/// Body with inner `;`: routines, triggers and events.
#[derive(Default)]
struct Compound {
    create: bool,
    routine: bool,
    depth: u32,
}

impl<'a> Splitter<'a> {
    pub fn new(src: &'a str) -> Self {
        Self {
            src,
            pos: 0,
            delimiter: None,
        }
    }

    fn delimiter_command(&mut self, flavor: Flavor) -> bool {
        if flavor.driver != DbDriver::Mysql {
            return false;
        }
        let rest = &self.src[self.pos..];
        let is = rest
            .get(..9)
            .is_some_and(|w| w.eq_ignore_ascii_case("delimiter"))
            && rest
                .as_bytes()
                .get(9)
                .is_some_and(|b| *b == b' ' || *b == b'\t');
        if !is {
            return false;
        }
        let line = rest.lines().next().unwrap_or(rest);
        if let Some(d) = line[9..].split_whitespace().next() {
            self.delimiter = (d != ";").then(|| d.to_owned());
        }
        self.pos += line.len();
        true
    }

    /// Next statement, without the delimiter; `None` at the end of the script.
    pub fn next(&mut self, flavor: Flavor) -> Option<&'a str> {
        match flavor.driver {
            DbDriver::Sqlserver => return self.next_batch(flavor),
            DbDriver::Oracle => return self.next_block(flavor),
            DbDriver::Mongodb | DbDriver::Redis => {
                let (range, end) = crate::command::next(self.src, self.pos, flavor.driver);
                self.pos = end;
                return range.and_then(|r| self.src.get(r));
            }
            _ => {}
        }
        'statement: loop {
            let mut lexer = Lexer::new(self.src, flavor);
            lexer.pos = self.pos;
            lexer.stop = self.delimiter.clone();
            let mut start = None;
            let mut end = self.pos;
            let mut words = 0u32;
            let mut compound = Compound::default();
            let mut previous_end = false;
            let mut pending: Option<Token> = None;
            while let Some(t) = pending.take().or_else(|| lexer.next_token()) {
                if start.is_none() {
                    self.pos = t.start;
                    if t.kind == Kind::Word && self.delimiter_command(flavor) {
                        continue 'statement;
                    }
                }
                let text = t.text(self.src);
                let is_delimiter = t.kind == Kind::Punct
                    && !lexer.in_exec
                    && match &self.delimiter {
                        Some(d) => text == d,
                        None => text == ";" && compound.depth == 0,
                    };
                if is_delimiter {
                    self.pos = t.end;
                    match start {
                        Some(s) => return self.src.get(s..end),
                        None => continue 'statement,
                    }
                }
                start.get_or_insert(t.start);
                end = t.end;
                let after_end = std::mem::take(&mut previous_end);
                if t.kind == Kind::Word && self.delimiter.is_none() {
                    words += 1;
                    let is = |w: &str| text.eq_ignore_ascii_case(w);
                    if words == 1 {
                        compound.create = is("CREATE");
                    } else if compound.create && !compound.routine {
                        // The keyword comes before the object's name (DEFINER, OR REPLACE,
                        // TEMP...).
                        compound.routine = words <= 12
                            && ["PROCEDURE", "FUNCTION", "TRIGGER", "EVENT", "PACKAGE"]
                                .iter()
                                .any(|w| is(w));
                    } else if compound.routine {
                        if is("BEGIN") {
                            let next = lexer.next_token();
                            // In Postgres only `BEGIN ATOMIC` opens a body.
                            if flavor.driver != DbDriver::Postgres
                                || next.is_some_and(|n| n.is_word(self.src, "ATOMIC"))
                            {
                                compound.depth += 1;
                            }
                            pending = next;
                        } else if is("CASE") && compound.depth > 0 {
                            // `END CASE` was already closed by the END.
                            if !after_end {
                                compound.depth += 1;
                            }
                        } else if is("END") && compound.depth > 0 {
                            let next = lexer.next_token();
                            let inner = next.is_some_and(|n| {
                                ["IF", "LOOP", "WHILE", "REPEAT", "FOR"]
                                    .iter()
                                    .any(|w| n.is_word(self.src, w))
                            });
                            if !inner {
                                compound.depth -= 1;
                                previous_end = true;
                            }
                            pending = next;
                        }
                    }
                }
            }
            self.pos = self.src.len();
            return start.and_then(|s| self.src.get(s..end));
        }
    }

    /// Whether the token is the only text of its line.
    fn alone(&self, t: &Token) -> bool {
        let line = |s: &str| s.trim().is_empty();
        self.src[..t.start].rsplit('\n').next().is_none_or(line)
            && self.src[t.end..].split('\n').next().is_none_or(line)
    }

    /// SQL Server: variables and routine bodies live as long as the batch, so a batch (up to `GO`)
    /// that has them goes to the server whole; the others are split at `;`.
    fn next_batch(&mut self, flavor: Flavor) -> Option<&'a str> {
        loop {
            let mut lexer = Lexer::new(self.src, flavor);
            lexer.pos = self.pos;
            let mut tokens = Vec::new();
            let mut after = self.src.len();
            while let Some(t) = lexer.next_token() {
                if t.is_word(self.src, "GO") {
                    let line = self.src[t.end..].split('\n').next().unwrap_or("");
                    let first = self.src[..t.start].rsplit('\n').next();
                    let count = line.split("--").next().unwrap_or("").trim();
                    if first.is_none_or(|l| l.trim().is_empty())
                        && count.bytes().all(|b| b.is_ascii_digit() || b == b';')
                    {
                        after = t.end + line.len();
                        break;
                    }
                }
                tokens.push(t);
            }
            let semicolon = |t: &Token| t.is_punct(self.src, ";");
            let lead = tokens.iter().take_while(|t| semicolon(t)).count();
            let tokens = &tokens[lead..];
            let Some(first) = tokens.first() else {
                self.pos = after;
                if after >= self.src.len() {
                    return None;
                }
                continue;
            };
            let end = if batch_only(self.src, tokens) {
                None
            } else {
                tokens.iter().position(semicolon)
            };
            let body = match end {
                Some(n) => {
                    self.pos = tokens[n].end;
                    &tokens[..n]
                }
                None => {
                    self.pos = after;
                    tokens
                }
            };
            let last = body.last().map_or(first.end, |t| t.end);
            return self.src.get(first.start..last);
        }
    }

    /// Oracle: PL/SQL goes up to a line with only `/`; everything else, up to `;`.
    fn next_block(&mut self, flavor: Flavor) -> Option<&'a str> {
        let mut lexer = Lexer::new(self.src, flavor);
        lexer.pos = self.pos;
        let mut tokens: Vec<Token> = Vec::new();
        let mut block = false;
        while let Some(t) = lexer.next_token() {
            let slash = t.is_punct(self.src, "/") && self.alone(&t);
            if slash || (!block && t.is_punct(self.src, ";")) {
                self.pos = t.end;
                if tokens.is_empty() {
                    continue;
                }
                break;
            }
            self.pos = self.src.len();
            tokens.push(t);
            block = block || plsql(self.src, &tokens);
        }
        if tokens.is_empty() {
            self.pos = self.src.len();
        }
        let (first, last) = (tokens.first()?, tokens.last()?);
        self.src.get(first.start..last.end)
    }

    pub fn all(src: &'a str, flavor: Flavor) -> Vec<&'a str> {
        let mut splitter = Self::new(src);
        std::iter::from_fn(|| splitter.next(flavor)).collect()
    }
}

/// Words that tie a T-SQL batch together: variables, control flow and routine bodies.
fn batch_only(src: &str, tokens: &[Token]) -> bool {
    let word = |i: usize, w: &str| tokens.get(i).is_some_and(|t| t.is_word(src, w));
    let any = |i: usize, ws: &[&str]| ws.iter().any(|w| word(i, w));
    let routine = any(0, &["CREATE", "ALTER"])
        && (1..5).any(|i| any(i, &["PROCEDURE", "PROC", "FUNCTION", "TRIGGER"]));
    routine
        || (0..tokens.len()).any(|i| {
            any(i, &["DECLARE", "WHILE", "GOTO"])
                || (word(i, "BEGIN") && !any(i + 1, &["TRAN", "TRANSACTION", "DISTRIBUTED"]))
                // `DROP TABLE IF EXISTS` is not control flow.
                || (word(i, "IF")
                    && !(word(i + 1, "EXISTS")
                        && !tokens.get(i + 2).is_some_and(|t| t.is_punct(src, "("))))
        })
}

/// Whether these first tokens start a PL/SQL block or the body of a stored unit.
fn plsql(src: &str, tokens: &[Token]) -> bool {
    let word = |i: usize, w: &str| tokens.get(i).is_some_and(|t| t.is_word(src, w));
    if word(0, "BEGIN") || word(0, "DECLARE") {
        return true;
    }
    let mut i = 1;
    while ["OR", "REPLACE", "EDITIONABLE", "NONEDITIONABLE"]
        .iter()
        .any(|w| word(i, w))
    {
        i += 1;
    }
    word(0, "CREATE")
        && (["PROCEDURE", "FUNCTION", "PACKAGE", "TRIGGER"]
            .iter()
            .any(|w| word(i, w))
            || (word(i, "TYPE") && word(i + 1, "BODY")))
}

/// Start and end of the statement at `offset`, or of the last one before it, in UTF-16 units: those
/// of the editor.
pub fn statement_at(driver: DbDriver, script: &str, offset: usize) -> Option<(usize, usize)> {
    let units = |s: &str| s.encode_utf16().count();
    let mut splitter = Splitter::new(script);
    let mut best = None;
    let (mut seen, mut at) = (0, 0);
    while let Some(statement) = splitter.next(Flavor::new(driver)) {
        let start = statement.as_ptr() as usize - script.as_ptr() as usize;
        at += units(script.get(seen..start)?);
        let end = at + units(statement);
        if at <= offset || best.is_none() {
            best = Some((at, end));
        }
        if end >= offset {
            break;
        }
        (seen, at) = (start + statement.len(), end);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use DbDriver::{Clickhouse, Mysql, Oracle, Postgres, Redis, Sqlite, Sqlserver};

    fn split(d: DbDriver, s: &str) -> Vec<&str> {
        Splitter::all(s, Flavor::new(d))
    }

    #[test]
    fn splits_plain_scripts() {
        for d in [Mysql, Postgres, Sqlite, Sqlserver, Oracle, Clickhouse] {
            assert_eq!(
                split(d, "select 1; select 2 ;\n;; select 3"),
                ["select 1", "select 2", "select 3"]
            );
            assert_eq!(
                split(d, "  \n-- just a comment\n/* x */;"),
                Vec::<&str>::new()
            );
            assert_eq!(
                split(d, "select 'a;b''c;' ; select 2"),
                ["select 'a;b''c;'", "select 2"]
            );
            assert_eq!(
                split(d, "select 1 /* ; */ + 2 -- ;\n; select 'é;ç'"),
                ["select 1 /* ; */ + 2", "select 'é;ç'"]
            );
            assert_eq!(split(d, "\u{feff}select 1"), ["select 1"]);
            assert_eq!(split(d, ""), Vec::<&str>::new());
        }
    }

    #[test]
    fn quoting_follows_dialect() {
        assert_eq!(
            split(Mysql, r"select 'a\';b'; select 2"),
            [r"select 'a\';b'", "select 2"]
        );
        assert_eq!(
            split(Postgres, r"select 'a\'; select 2"),
            [r"select 'a\'", "select 2"]
        );
        assert_eq!(
            split(Postgres, r"select e'a\';b'; select 2"),
            [r"select e'a\';b'", "select 2"]
        );
        assert_eq!(
            split(Sqlite, r"select 'a\'; select 2"),
            [r"select 'a\'", "select 2"]
        );
        let strict = Flavor {
            backslash: false,
            ..Flavor::new(Mysql)
        };
        assert_eq!(
            Splitter::all(r"select 'a\'; select 2", strict),
            [r"select 'a\'", "select 2"]
        );
        assert_eq!(
            split(Mysql, "select `a;``b`; select \"x;\""),
            ["select `a;``b`", "select \"x;\""]
        );
        assert_eq!(
            split(Sqlite, "select [a;b]; select \"x;\""),
            ["select [a;b]", "select \"x;\""]
        );
        assert_eq!(
            split(Postgres, "select a[1]; select 2"),
            ["select a[1]", "select 2"]
        );
        assert_eq!(
            split(Postgres, r#"select U&"a;b", u&'x;'; select 2"#).len(),
            2
        );
    }

    #[test]
    fn comments_follow_dialect() {
        // `--` without a space is double subtraction in MySQL and a comment in the others.
        assert_eq!(split(Mysql, "select 1--1; select 2").len(), 2);
        assert_eq!(split(Postgres, "select 1--1; select 2").len(), 1);
        assert_eq!(split(Mysql, "select 1 # a;b\n; select 2").len(), 2);
        assert_eq!(split(Postgres, "select 5 # 3; select 2").len(), 2);
        assert_eq!(
            split(Postgres, "select /* a /* ; */ ; */ 1; select 2").len(),
            2
        );
        assert_eq!(split(Mysql, "select /* a /* ; */ 1; select 2").len(), 2);
        assert_eq!(
            split(Mysql, "/*!40101 SET a=1; */; select 2"),
            ["/*!40101 SET a=1; */", "select 2"]
        );
    }

    #[test]
    fn dollar_quoting() {
        assert_eq!(split(Postgres, "do $$ begin; end $$; select 1").len(), 2);
        assert_eq!(split(Postgres, "do $a$ x; $$ ; $b$ $a$; select 1").len(), 2);
        assert_eq!(
            split(Postgres, "select $1; select a$b$c; select 2").len(),
            3
        );
        assert_eq!(split(Postgres, "select $$ open; select 1").len(), 1);
    }

    #[test]
    fn delimiter_command() {
        let script = "DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END$$\n\
                      create function f() returns int return 1$$\ndelimiter ;\nselect 3; select 4";
        assert_eq!(
            split(Mysql, script),
            [
                "CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END",
                "create function f() returns int return 1",
                "select 3",
                "select 4"
            ]
        );
        assert_eq!(
            split(Mysql, "delimiter //\nselect '//'; //\nselect 2//"),
            ["select '//';", "select 2"]
        );
        assert_eq!(split(Mysql, "select 1 as delimiter; select 2").len(), 2);
        assert_eq!(split(Postgres, "delimiter ; select 1").len(), 2);
    }

    #[test]
    fn compound_bodies_without_delimiter() {
        let trigger = "CREATE TEMP TRIGGER t AFTER INSERT ON a BEGIN UPDATE b SET x = CASE WHEN 1 THEN 2 END; \
                       DELETE FROM c; END";
        assert_eq!(
            split(Sqlite, &format!("{trigger}; select 1")),
            [trigger, "select 1"]
        );
        let procedure = "CREATE DEFINER=`a`@`%` PROCEDURE p() BEGIN IF x THEN SELECT 1; END IF; \
                         CASE y WHEN 1 THEN SELECT 1; END CASE; WHILE 1 DO SELECT 2; END WHILE; \
                         BEGIN SELECT 3; END; END";
        assert_eq!(
            split(Mysql, &format!("{procedure}; select 1")),
            [procedure, "select 1"]
        );
        assert_eq!(
            split(
                Mysql,
                "create trigger t before insert on a for each row set new.x = 1; select 1"
            )
            .len(),
            2
        );
        let atomic = "create function f() returns int begin atomic select 1; select 2; end";
        assert_eq!(
            split(Postgres, &format!("{atomic}; select 1")),
            [atomic, "select 1"]
        );
        assert_eq!(split(Postgres, "begin; select 1; end; select 2").len(), 4);
    }

    #[test]
    fn unquotes() {
        let first = |d, s: &str| {
            let f = Flavor::new(d);
            Lexer::all(s, f)[0].unquoted(s, f)
        };
        assert_eq!(first(Mysql, r"'a\'b''c\n'"), "a'b'c\n");
        assert_eq!(first(Postgres, r"'a\b'"), r"a\b");
        assert_eq!(first(Postgres, "$x$ab$x$"), "ab");
        assert_eq!(first(Sqlite, "[a b]"), "a b");
        assert_eq!(first(Mysql, "`a``b`"), "a`b");
    }

    #[test]
    fn sql_server_batches() {
        assert_eq!(
            split(
                Sqlserver,
                "select 1; select [a;]]b]\nGO\nselect 3\ngo 2 -- x\n"
            ),
            ["select 1", "select [a;]]b]", "select 3"]
        );
        let batch = "declare @n int = 1; select @n;";
        assert_eq!(
            split(Sqlserver, &format!("{batch}\nGO\nselect #t from #t")),
            [batch, "select #t from #t"]
        );
        let procedure = "create or alter procedure p as select 1; select 2";
        assert_eq!(split(Sqlserver, procedure), [procedure]);
        assert_eq!(
            split(Sqlserver, "drop table if exists t; begin tran; commit").len(),
            3
        );
        assert_eq!(split(Sqlserver, "if 1 = 1 select 1; select 2").len(), 1);
        assert_eq!(split(Sqlserver, "select 1 as go; select 2").len(), 2);
        assert_eq!(split(Sqlserver, ";;\nGO\nGO\n"), Vec::<&str>::new());
    }

    #[test]
    fn oracle_blocks() {
        let block = "begin\n  p(1); q(2);\nend;";
        assert_eq!(
            split(
                Oracle,
                &format!("select 4 / 2 from dual;\n{block}\n/\nselect 1 from dual\n/\n")
            ),
            ["select 4 / 2 from dual", block, "select 1 from dual"]
        );
        let package = "create or replace package body p as x int; end;";
        assert_eq!(split(Oracle, package), [package]);
        assert_eq!(
            split(Oracle, "create table t (a int); select 1 from t").len(),
            2
        );
        assert_eq!(
            split(Oracle, "select q'[it's; ok]' from dual; select 2 from dual").len(),
            2
        );
        let f = Flavor::new(Oracle);
        let s = "q'[it's]'";
        assert_eq!(Lexer::all(s, f)[0].unquoted(s, f), "it's");
    }

    #[test]
    fn clickhouse_strings() {
        assert_eq!(
            split(Clickhouse, r"select 'a\';b'; select `x;`; select $h$ ; $h$").len(),
            3
        );
    }

    #[test]
    fn never_panics_on_garbage() {
        let pieces = [
            "'", "\"", "`", "\\", "é", "q'", "GO\n", "/\n", "{", ")", "$", "$$", "/*", "*/", "--",
            ";", "/*!", "[", "e'", "u&'", "\n", "x", "1e",
        ];
        for d in [
            Mysql,
            Postgres,
            Sqlite,
            Sqlserver,
            Oracle,
            Clickhouse,
            DbDriver::Mongodb,
            DbDriver::Redis,
        ] {
            for a in pieces {
                for b in pieces {
                    for c in pieces {
                        let s = format!("{a}{b}{c}é");
                        for t in Lexer::all(&s, Flavor::new(d)) {
                            t.unquoted(&s, Flavor::new(d));
                        }
                        split(d, &s);
                    }
                }
            }
        }
    }

    #[test]
    fn statement_under_the_cursor() {
        let at = |d, s: &str, n| {
            statement_at(d, s, n).map(|(a, b)| {
                let units: Vec<u16> = s.encode_utf16().collect();
                String::from_utf16(&units[a..b]).unwrap()
            })
        };
        let script = "select '\u{1F980}'; select 2;\n\nselect 3";
        for (n, expected) in [
            (0, "select '\u{1F980}'"),
            (11, "select '\u{1F980}'"),
            (13, "select 2"),
            (23, "select 2"),
            (24, "select 3"),
            (99, "select 3"),
        ] {
            assert_eq!(at(Postgres, script, n).as_deref(), Some(expected), "{n}");
        }
        assert_eq!(at(Postgres, "-- nothing", 3), None);
        assert_eq!(
            at(Redis, "GET a\nGET b\nGET c", 8).as_deref(),
            Some("GET b")
        );
        assert_eq!(
            at(
                Oracle,
                "SELECT 1 FROM dual;\nBEGIN a; b; END;\n/\nSELECT 2 FROM dual",
                29
            )
            .as_deref(),
            Some("BEGIN a; b; END;")
        );
    }
}
