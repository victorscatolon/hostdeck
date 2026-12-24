//! Obsidian's search syntax, evaluated by scanning the texts in memory.
use crate::frontmatter::Value;
use crate::index::NoteData;
use crate::parse::Heading;
use hostdeck_core::{Error, Result};
use regex::{Regex, RegexBuilder};
use std::collections::BTreeMap;
use std::ops::Range;

const MAX_QUERY: usize = 4096;
const MAX_DEPTH: u32 = 40;
/// Of each compiled expression, which comes from the user or from a synced base.
const REGEX_SIZE: usize = 2 << 20;

pub struct Query {
    expr: Expr,
}

enum Expr {
    All(Vec<Expr>),
    Any(Vec<Expr>),
    Not(Box<Expr>),
    Text(Term),
    File(Box<Expr>),
    Path(Box<Expr>),
    Content(Box<Expr>),
    Tag(String),
    In(Scope, Box<Expr>),
    Property(String, Option<Test>),
}

#[derive(Clone, Copy)]
enum Scope {
    Line,
    Block,
    Section,
    /// `None` is any; otherwise whether it is done.
    Task(Option<bool>),
}

struct Term {
    regex: Regex,
    /// Written by the user: `^` and the like depend on what is being searched.
    raw: bool,
}

/// What is in the brackets after `[property:`.
enum Test {
    All(Vec<Test>),
    Any(Vec<Test>),
    Not(Box<Test>),
    Null,
    Text(Regex, String),
    Compare(Comparison, String),
}

#[derive(Clone, Copy)]
enum Comparison {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
}

// Parser

fn invalid(what: &str) -> Error {
    Error::invalid(format!("invalid search: {what}"))
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: u32,
}

fn compile(pattern: &str, case: bool) -> Result<Regex> {
    RegexBuilder::new(pattern)
        .case_insensitive(!case)
        .multi_line(true)
        .size_limit(REGEX_SIZE)
        .dfa_size_limit(REGEX_SIZE)
        .build()
        // The message of the crate quotes the expression.
        .map_err(|_| invalid("regular expression"))
}

fn literal(text: &str, case: bool) -> Result<Regex> {
    compile(&regex::escape(text), case)
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        self.text.get(self.at..).unwrap_or("")
    }
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    fn space(&mut self) {
        let rest = self.rest();
        self.at += rest.len() - rest.trim_start().len();
    }
    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }
    /// `OR` as a whole word.
    fn eat_or(&mut self) -> bool {
        let next = self.rest().strip_prefix("OR");
        let found = next.is_some_and(|r| r.is_empty() || r.starts_with([' ', '\t', '(', '"']));
        if found {
            self.at += 2;
        }
        found
    }
    fn deeper(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(invalid("too many levels"));
        }
        Ok(())
    }
    /// Up to the next `end`, with `\` escaping it.
    fn until(&mut self, end: char, keep_escapes: bool) -> Option<String> {
        let mut out = String::new();
        let mut escaped = false;
        for (i, c) in self.rest().char_indices() {
            if escaped {
                if c != end && (c != '\\' || keep_escapes) {
                    out.push('\\');
                }
                out.push(c);
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == end {
                self.at += i + c.len_utf8();
                return Some(out);
            } else {
                out.push(c);
            }
        }
        None
    }
    fn word(&mut self, stop: &[char]) -> &'a str {
        let rest = self.rest();
        let end = rest
            .find(|c: char| c.is_whitespace() || stop.contains(&c))
            .unwrap_or(rest.len());
        self.at += end;
        &rest[..end]
    }

    fn any(&mut self, case: bool) -> Result<Expr> {
        self.deeper()?;
        let mut any = Vec::new();
        loop {
            let mut all = Vec::new();
            let or = loop {
                self.space();
                if self.peek().is_none_or(|c| c == ')') {
                    break false;
                }
                if self.eat_or() {
                    break true;
                }
                all.push(self.unary(case)?);
            };
            if all.is_empty() {
                return Err(invalid("something is missing"));
            }
            any.push(one_or(all, Expr::All));
            if !or {
                break;
            }
        }
        self.depth -= 1;
        Ok(one_or(any, Expr::Any))
    }

    fn unary(&mut self, case: bool) -> Result<Expr> {
        let rest = self.rest();
        if rest.starts_with('-') && rest[1..].starts_with(|c: char| !c.is_whitespace() && c != ')')
        {
            self.at += 1;
            self.deeper()?;
            let inner = self.unary(case)?;
            self.depth -= 1;
            return Ok(Expr::Not(Box::new(inner)));
        }
        let text = |regex, raw| Expr::Text(Term { regex, raw });
        if self.eat("(") {
            let inner = self.any(case)?;
            if !self.eat(")") {
                return Err(invalid("missing parenthesis"));
            }
            return Ok(inner);
        }
        if self.eat("\"") {
            let phrase = self
                .until('"', false)
                .ok_or_else(|| invalid("missing quote"))?;
            return Ok(text(literal(&phrase, case)?, false));
        }
        if rest.starts_with('/') {
            let start = self.at;
            self.at += 1;
            if let Some(pattern) = self.until('/', true).filter(|p| !p.is_empty()) {
                return Ok(text(compile(&pattern, case)?, true));
            }
            self.at = start;
        }
        if self.eat("[") {
            return self.property(case);
        }
        if let Some((name, _)) = rest.split_once(':')
            && let Some(expr) = self.operator(name, case)?
        {
            return Ok(expr);
        }
        let word = self.word(&['(', ')', '"']);
        if word.is_empty() {
            return Err(invalid("unexpected character"));
        }
        Ok(text(literal(word, case)?, false))
    }

    /// `None` if `name` is not an operator: `http://x` is a word.
    fn operator(&mut self, name: &str, case: bool) -> Result<Option<Expr>> {
        let known = [
            "file",
            "path",
            "content",
            "tag",
            "line",
            "block",
            "section",
            "task",
            "task-todo",
            "task-done",
            "match-case",
            "ignore-case",
        ];
        let Some(name) = known.into_iter().find(|k| k.eq_ignore_ascii_case(name)) else {
            return Ok(None);
        };
        self.at += name.len() + 1;
        self.space();
        if self.peek().is_none_or(|c| c == ')') {
            return Err(invalid("nothing after the operator"));
        }
        self.deeper()?;
        let expr = if name == "tag" {
            let quoted = self.eat("\"");
            let tag = if quoted {
                self.until('"', false)
                    .ok_or_else(|| invalid("missing quote"))?
            } else {
                self.word(&['(', ')', '"']).to_owned()
            };
            let tag = tag.trim().trim_start_matches('#').trim_end_matches('/');
            if tag.is_empty() {
                return Err(invalid("nothing after the operator"));
            }
            Expr::Tag(tag.to_lowercase())
        } else {
            let case = match name {
                "match-case" => true,
                "ignore-case" => false,
                _ => case,
            };
            let inner = Box::new(self.unary(case)?);
            match name {
                "file" => Expr::File(inner),
                "path" => Expr::Path(inner),
                "content" => Expr::Content(inner),
                "line" => Expr::In(Scope::Line, inner),
                "block" => Expr::In(Scope::Block, inner),
                "section" => Expr::In(Scope::Section, inner),
                "task" => Expr::In(Scope::Task(None), inner),
                "task-todo" => Expr::In(Scope::Task(Some(false)), inner),
                "task-done" => Expr::In(Scope::Task(Some(true)), inner),
                _ => *inner,
            }
        };
        self.depth -= 1;
        Ok(Some(expr))
    }

    fn property(&mut self, case: bool) -> Result<Expr> {
        self.space();
        let name = if self.eat("\"") {
            self.until('"', false)
                .ok_or_else(|| invalid("missing quote"))?
        } else {
            let rest = self.rest();
            let end = rest
                .find([':', ']'])
                .ok_or_else(|| invalid("missing bracket"))?;
            self.at += end;
            rest[..end].to_owned()
        };
        let name = name.trim().to_lowercase();
        if name.is_empty() {
            return Err(invalid("property without a name"));
        }
        self.space();
        let test = if self.eat(":") {
            self.space();
            if self.peek() == Some(']') {
                None
            } else {
                Some(self.test_any(case)?)
            }
        } else {
            None
        };
        if !self.eat("]") {
            return Err(invalid("missing bracket"));
        }
        Ok(Expr::Property(name, test))
    }

    fn test_any(&mut self, case: bool) -> Result<Test> {
        self.deeper()?;
        let mut any = Vec::new();
        loop {
            let mut all = Vec::new();
            let or = loop {
                self.space();
                if self.peek().is_none_or(|c| matches!(c, ')' | ']')) {
                    break false;
                }
                if self.eat_or() {
                    break true;
                }
                all.push(self.test(case)?);
            };
            if all.is_empty() {
                return Err(invalid("something is missing"));
            }
            any.push(one_or(all, Test::All));
            if !or {
                break;
            }
        }
        self.depth -= 1;
        Ok(one_or(any, Test::Any))
    }

    fn test(&mut self, case: bool) -> Result<Test> {
        const STOP: &[char] = &['(', ')', '"', ']'];
        if self.eat("(") {
            let inner = self.test_any(case)?;
            if !self.eat(")") {
                return Err(invalid("missing parenthesis"));
            }
            return Ok(inner);
        }
        for (token, comparison) in [
            ("<=", Comparison::LessEqual),
            (">=", Comparison::GreaterEqual),
            ("<", Comparison::Less),
            (">", Comparison::Greater),
            ("=", Comparison::Equal),
        ] {
            if self.eat(token) {
                self.space();
                let value = if self.eat("\"") {
                    self.until('"', false)
                        .ok_or_else(|| invalid("missing quote"))?
                } else {
                    self.word(STOP).to_owned()
                };
                if value.is_empty() {
                    return Err(invalid("nothing to compare with"));
                }
                return Ok(Test::Compare(comparison, value));
            }
        }
        if self.eat("\"") {
            let phrase = self
                .until('"', false)
                .ok_or_else(|| invalid("missing quote"))?;
            return Ok(Test::Text(literal(&phrase, case)?, phrase));
        }
        let rest = self.rest();
        if rest.starts_with('/') {
            let start = self.at;
            self.at += 1;
            if let Some(pattern) = self.until('/', true).filter(|p| !p.is_empty()) {
                return Ok(Test::Text(compile(&pattern, case)?, String::new()));
            }
            self.at = start;
        }
        if rest.starts_with('-') && rest[1..].starts_with(|c: char| c.is_alphabetic() || c == '"') {
            self.at += 1;
            return Ok(Test::Not(Box::new(self.test(case)?)));
        }
        let word = self.word(STOP);
        match word {
            "" => Err(invalid("unexpected character")),
            "null" => Ok(Test::Null),
            word => Ok(Test::Text(literal(word, case)?, word.to_owned())),
        }
    }
}

fn one_or<T>(mut items: Vec<T>, join: fn(Vec<T>) -> T) -> T {
    match items.pop() {
        Some(only) if items.is_empty() => only,
        Some(last) => {
            items.push(last);
            join(items)
        }
        None => join(items),
    }
}

// Evaluation

struct Context<'a> {
    note: &'a NoteData,
    /// With extension.
    path: &'a str,
    content: &'a str,
    /// Where plain words are searched besides the content.
    file: Option<&'a str>,
    /// Of `content` in the text of the note.
    offset: usize,
}

impl Context<'_> {
    fn part(&self, range: Range<usize>) -> Option<Context<'_>> {
        Some(Context {
            content: self.content.get(range.clone())?,
            offset: self.offset + range.start,
            file: None,
            ..*self
        })
    }

    /// Ranges in `content` of each part of the kind.
    fn parts(&self, scope: Scope) -> Vec<Range<usize>> {
        let end = self.offset + self.content.len();
        let inside = |r: &Range<usize>| r.start < end && r.end > self.offset;
        let local =
            |r: Range<usize>| r.start.max(self.offset) - self.offset..r.end.min(end) - self.offset;
        let parsed = &self.note.parsed;
        match scope {
            Scope::Line => {
                let mut at = 0;
                self.content
                    .split_inclusive('\n')
                    .map(|line| {
                        let start = at;
                        at += line.len();
                        start..start + line.trim_end_matches(['\n', '\r']).len()
                    })
                    .collect()
            }
            Scope::Block => parsed
                .sections
                .iter()
                .filter(|r| inside(r))
                .cloned()
                .map(local)
                .collect(),
            Scope::Task(done) => parsed
                .tasks
                .iter()
                .filter(|t| done.is_none_or(|d| d == t.done) && inside(&t.range))
                .map(|t| local(t.range.clone()))
                .collect(),
            Scope::Section => sections(&parsed.headings, self.note.text().len())
                .into_iter()
                .filter(inside)
                .map(local)
                .collect(),
        }
    }
}

/// From each heading to the next one, and what comes before the first.
fn sections(headings: &[Heading], end: usize) -> Vec<Range<usize>> {
    let starts = std::iter::once(0).chain(headings.iter().map(|h| h.start));
    let ends = headings.iter().map(|h| h.start).chain([end]);
    starts
        .zip(ends)
        .map(|(a, b)| a..b)
        .filter(|r| !r.is_empty())
        .collect()
}

impl Expr {
    /// Cheap answer over the whole content: `false` means that no part of it can match.
    fn may_match(&self, content: &str) -> bool {
        match self {
            Self::All(all) => all.iter().all(|e| e.may_match(content)),
            Self::Any(any) => any.iter().any(|e| e.may_match(content)),
            Self::Text(term) => term.raw || term.regex.is_match(content),
            Self::Content(inner) | Self::In(_, inner) => inner.may_match(content),
            Self::Not(_) | Self::File(_) | Self::Path(_) | Self::Tag(_) | Self::Property(..) => {
                true
            }
        }
    }

    fn matches(&self, cx: &Context<'_>) -> bool {
        match self {
            Self::All(all) => all.iter().all(|e| e.matches(cx)),
            Self::Any(any) => any.iter().any(|e| e.matches(cx)),
            Self::Not(inner) => !inner.matches(cx),
            Self::Text(term) => {
                cx.file.is_some_and(|f| term.regex.is_match(f)) || term.regex.is_match(cx.content)
            }
            Self::File(inner) => inner.matches(&cx.name(file_name(cx.path))),
            Self::Path(inner) => inner.matches(&cx.name(cx.path)),
            Self::Content(inner) => inner.matches(&Context { file: None, ..*cx }),
            Self::Tag(tag) => cx.note.parsed.tag_uses.iter().any(|t| {
                is_tag_or_child(&t.name, tag)
                    && t.range.as_ref().is_none_or(|r| {
                        r.start >= cx.offset && r.end <= cx.offset + cx.content.len()
                    })
            }),
            Self::In(scope, inner) => {
                inner.may_match(cx.content)
                    && cx
                        .parts(*scope)
                        .into_iter()
                        .filter_map(|r| cx.part(r))
                        .any(|part| inner.matches(&part))
            }
            Self::Property(name, test) => {
                let value = find_property(&cx.note.parsed.properties, name);
                match (value, test) {
                    (Some(_), None) => true,
                    (Some(value), Some(test)) => test.matches(value),
                    (None, _) => false,
                }
            }
        }
    }

    /// What to highlight in a note that matched.
    fn collect(&self, cx: &Context<'_>, out: &mut Vec<Range<usize>>) {
        match self {
            Self::All(all) => all.iter().for_each(|e| e.collect(cx, out)),
            Self::Any(any) => any
                .iter()
                .filter(|e| e.matches(cx))
                .for_each(|e| e.collect(cx, out)),
            Self::Text(term) => out.extend(
                term.regex
                    .find_iter(cx.content)
                    .filter(|m| !m.is_empty())
                    .map(|m| m.start() + cx.offset..m.end() + cx.offset),
            ),
            Self::Content(inner) => inner.collect(cx, out),
            Self::Tag(tag) => out.extend(
                cx.note
                    .parsed
                    .tag_uses
                    .iter()
                    .filter(|t| is_tag_or_child(&t.name, tag))
                    .filter_map(|t| t.range.clone())
                    .filter(|r| r.start >= cx.offset && r.end <= cx.offset + cx.content.len()),
            ),
            Self::In(scope, inner) => {
                for range in cx.parts(*scope) {
                    if let Some(part) = cx.part(range).filter(|p| inner.matches(p)) {
                        inner.collect(&part, out);
                    }
                }
            }
            Self::Not(_) | Self::File(_) | Self::Path(_) | Self::Property(..) => {}
        }
    }

    /// Whether a word of the query is in the name, to put the note first.
    fn in_name(&self, name: &str) -> bool {
        match self {
            Self::All(all) | Self::Any(all) => all.iter().any(|e| e.in_name(name)),
            Self::Text(term) => term.regex.is_match(name),
            Self::File(inner) => inner.in_name(name),
            _ => false,
        }
    }
}

impl<'a> Context<'a> {
    fn name(&self, name: &'a str) -> Context<'a> {
        Context {
            content: name,
            file: None,
            ..*self
        }
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn is_tag_or_child(name: &str, tag: &str) -> bool {
    let name = name.to_lowercase();
    name.strip_prefix(tag)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub fn find_property<'a>(properties: &'a BTreeMap<String, Value>, name: &str) -> Option<&'a Value> {
    properties
        .iter()
        .find(|(k, _)| k.to_lowercase() == name)
        .map(|(_, v)| v)
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Text(t) => t.trim().is_empty(),
        Value::List(l) => l.is_empty(),
        Value::Map(m) => m.is_empty(),
        Value::Bool(_) | Value::Number(_) => false,
    }
}

impl Test {
    fn matches(&self, value: &Value) -> bool {
        match self {
            Self::All(all) => return all.iter().all(|t| t.matches(value)),
            Self::Any(any) => return any.iter().any(|t| t.matches(value)),
            Self::Not(inner) => return !inner.matches(value),
            Self::Null => return is_empty(value),
            Self::Text(..) | Self::Compare(..) => {}
        }
        if let Value::List(items) = value {
            return items.iter().any(|v| self.matches(v));
        }
        match (self, value) {
            (Self::Text(regex, _), Value::Text(t)) => regex.is_match(t),
            (Self::Text(regex, text), Value::Number(n)) => match text.parse::<f64>() {
                Ok(wanted) => wanted == *n,
                Err(_) => text.is_empty() && regex.is_match(&n.to_string()),
            },
            (Self::Text(regex, text), Value::Bool(b)) => {
                let shown = if *b { "true" } else { "false" };
                text.eq_ignore_ascii_case(shown) || text.is_empty() && regex.is_match(shown)
            }
            (Self::Compare(how, text), value) => compare(*how, value, text),
            _ => false,
        }
    }
}

fn compare(how: Comparison, value: &Value, wanted: &str) -> bool {
    let wanted_number = wanted.parse::<f64>().ok();
    let order = match (value, wanted_number) {
        (Value::Number(n), Some(w)) => n.partial_cmp(&w),
        (Value::Text(t), Some(w)) => t.trim().parse::<f64>().ok().and_then(|n| n.partial_cmp(&w)),
        // Dates of the same precision; ISO 8601 sorts as text.
        (Value::Text(t), None) => {
            let t = t.trim().to_lowercase().replace(' ', "t");
            let w = wanted.to_lowercase().replace(' ', "t");
            let is_date = |s: &str| s.len() >= 10 && s.as_bytes().get(4) == Some(&b'-');
            if is_date(&t) && is_date(&w) && w.len() == 10 {
                t.get(..10).map(|day| day.cmp(&w))
            } else {
                Some(t.cmp(&w))
            }
        }
        (Value::Bool(b), None) => wanted.parse::<bool>().ok().map(|w| b.cmp(&w)),
        _ => None,
    };
    order.is_some_and(|o| match how {
        Comparison::Less => o.is_lt(),
        Comparison::LessEqual => o.is_le(),
        Comparison::Greater => o.is_gt(),
        Comparison::GreaterEqual => o.is_ge(),
        Comparison::Equal => o.is_eq(),
    })
}

impl Query {
    /// `None` when there is nothing to search.
    pub fn parse(text: &str) -> Result<Option<Self>> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        if text.len() > MAX_QUERY {
            return Err(invalid("too long"));
        }
        let mut parser = Parser {
            text,
            at: 0,
            depth: 0,
        };
        let expr = parser.any(false)?;
        parser.space();
        if parser.peek().is_some() {
            return Err(invalid("unexpected parenthesis"));
        }
        Ok(Some(Self { expr }))
    }

    /// `path` has the extension.
    pub fn matches(&self, note: &NoteData, path: &str) -> bool {
        self.expr.matches(&context(note, path))
    }

    pub fn ranges(&self, note: &NoteData, path: &str) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        self.expr.collect(&context(note, path), &mut out);
        out
    }

    pub fn in_name(&self, path: &str) -> bool {
        self.expr.in_name(file_name(path))
    }
}

fn context<'a>(note: &'a NoteData, path: &'a str) -> Context<'a> {
    Context {
        note,
        path,
        content: note.text(),
        file: Some(file_name(path)),
        offset: 0,
    }
}

/// Where the texts mention one of the names: whole words, outside links, code and properties.
pub struct Mentions(Regex);

impl Mentions {
    pub fn new<'a>(names: impl Iterator<Item = &'a str>) -> Option<Self> {
        let mut names: Vec<_> = names
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(regex::escape)
            .collect();
        if names.is_empty() {
            return None;
        }
        // The longest first: the alternation stops at the first that matches.
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        Some(Self(compile(&names.join("|"), false).ok()?))
    }

    pub fn find(&self, note: &NoteData) -> Vec<Range<usize>> {
        let text = note.text();
        let word =
            |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '#'));
        self.0
            .find_iter(text)
            .map(|m| m.range())
            .filter(|r| {
                !word(text[..r.start].chars().next_back())
                    && !word(text[r.end..].chars().next())
                    && !crate::parse::contains(&note.parsed.ignored, r.start)
            })
            .collect()
    }
}
