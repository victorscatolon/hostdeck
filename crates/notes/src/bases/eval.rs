//! Evaluator of the expressions. Nothing here can touch more than the entries it receives.
use super::Entry;
use super::date::{Date, Duration};
use super::expr::{self, Expr, Op, Pattern};
use super::value::*;
use crate::frontmatter::Value;
use hostdeck_core::notes::BaseValue;
use std::cell::{Cell, OnceCell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Rough units of work: a node of the expression, an item of a list or 16 bytes of text.
const MAX_STEPS: u64 = 60_000_000;
const MAX_STEPS_EACH: u64 = 5_000_000;
/// Nested evaluations, also through formulas that use others.
const MAX_LEVEL: usize = 300;
const MAX_TEXT: usize = 1024 * 1024;
/// Everything that goes to the interface.
const MAX_OUTPUT: usize = 64 * 1024 * 1024;

pub struct Formula {
    name: String,
    source: String,
    parsed: OnceCell<Result<Expr, String>>,
}

impl Formula {
    pub fn new(name: String, source: String) -> Self {
        Self {
            name,
            source,
            parsed: OnceCell::new(),
        }
    }
    fn parsed(&self) -> Result<&Expr, &String> {
        self.parsed
            .get_or_init(|| expr::parse(&self.source))
            .as_ref()
    }
}

#[derive(Clone)]
enum Memo {
    Empty,
    Running,
    Done(Eval),
}

/// Names that exist only inside some expressions.
#[derive(Clone, Default)]
pub struct Scope {
    pub value: Option<Val>,
    pub index: Option<Val>,
    pub acc: Option<Val>,
    /// In summaries.
    pub values: Option<Val>,
}

/// Lowercase, to find the destination of a link.
#[derive(Default)]
struct Index {
    paths: HashMap<String, usize>,
    names: HashMap<String, Vec<usize>>,
}

pub struct Evaluator<'a> {
    entries: &'a [Entry],
    context: Option<&'a Entry>,
    formulas: Vec<Formula>,
    formula_names: HashMap<String, usize>,
    now: u64,
    offset: i32,
    row: Cell<Option<usize>>,
    /// Formulas of the current row.
    memo: RefCell<Vec<Memo>>,
    index: OnceCell<Index>,
    steps: Cell<u64>,
    steps_each: Cell<u64>,
    level: Cell<usize>,
    output: Cell<usize>,
    random: Cell<u64>,
}

fn without_md(path: &str) -> &str {
    let cut = path.len().saturating_sub(3);
    match path.get(cut..) {
        Some(ext) if ext.eq_ignore_ascii_case(".md") => &path[..cut],
        _ => path,
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("/", |(folder, _)| folder)
}

fn basename(path: &str) -> &str {
    let name = file_name(path);
    match name.rsplit_once('.') {
        Some((base, _)) if !base.is_empty() => base,
        _ => name,
    }
}

fn extension(path: &str) -> &str {
    match file_name(path).rsplit_once('.') {
        Some((base, ext)) if !base.is_empty() => ext,
        _ => "",
    }
}

fn same_tag(a: &str, b: &str) -> bool {
    let plain = |t: &str| t.trim_start_matches('#').to_lowercase();
    plain(a) == plain(b)
}

/// Position from the start; negative ones count from the end.
fn position(n: f64, len: usize) -> usize {
    let n = if n.is_nan() { 0.0 } else { n.trunc() };
    let n = if n < 0.0 { n + len as f64 } else { n };
    n.clamp(0.0, len as f64) as usize
}

impl<'a> Evaluator<'a> {
    pub fn new(
        entries: &'a [Entry],
        context: Option<&'a Entry>,
        formulas: Vec<Formula>,
        now: u64,
        offset: i32,
    ) -> Self {
        let names = formulas.iter().enumerate();
        Self {
            entries,
            context,
            formula_names: names.map(|(i, f)| (f.name.clone(), i)).collect(),
            memo: RefCell::new(vec![Memo::Empty; formulas.len()]),
            formulas,
            now,
            offset,
            row: Cell::new(None),
            index: OnceCell::new(),
            steps: Cell::new(0),
            steps_each: Cell::new(0),
            level: Cell::new(0),
            output: Cell::new(0),
            random: Cell::new(0),
        }
    }

    /// Evaluates for one entry, or for none in a summary.
    pub fn run(&self, expr: &Expr, row: Option<usize>, scope: &Scope) -> Eval {
        self.start(row);
        self.eval(expr, scope)
    }

    fn start(&self, row: Option<usize>) {
        self.steps_each.set(0);
        if self.row.get() != row {
            self.row.set(row);
            self.memo.borrow_mut().fill(Memo::Empty);
            // The same for the same row, so that sorting and showing agree.
            let row = row.map_or(0, |r| r as u64 + 1);
            self.random
                .set(self.now ^ row.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        }
    }

    /// Whether the entry passes a filter.
    pub fn test(&self, expr: &Expr, row: usize) -> Eval<bool> {
        self.run(expr, Some(row), &Scope::default())
            .map(|v| self.truthy(&v))
    }

    /// For work outside the rows.
    pub fn restart(&self) {
        self.start(None);
    }

    /// Value written in the base itself.
    pub fn constant(&self, value: &Value) -> Eval {
        self.convert(value, self.entries.len())
    }

    /// Formulas in use that could not be parsed.
    pub fn broken_formulas(&self) -> impl Iterator<Item = (&str, &String)> {
        self.formulas.iter().filter_map(|f| {
            let error = f.parsed.get()?.as_ref().err()?;
            Some((f.name.as_str(), error))
        })
    }

    /// Value of `note.x`, `file.x` or `formula.x` in a row.
    pub fn column(&self, column: &super::Column, row: usize) -> Eval {
        self.start(Some(row));
        match column {
            super::Column::Note(name) => self.property(row, name),
            super::Column::File(name) => self.file_field(row, name),
            super::Column::Formula(name) => self.formula(name),
        }
    }

    /// No work left for this query.
    pub fn exhausted(&self) -> bool {
        self.steps.get() > MAX_STEPS
    }

    fn charge(&self, steps: usize) -> Eval<()> {
        let steps = steps as u64;
        self.steps.set(self.steps.get().saturating_add(steps));
        self.steps_each
            .set(self.steps_each.get().saturating_add(steps));
        if self.steps.get() > MAX_STEPS || self.steps_each.get() > MAX_STEPS_EACH {
            return Err(Fail::Exhausted);
        }
        Ok(())
    }

    fn text(&self, text: String) -> Eval {
        if text.len() > MAX_TEXT {
            return fail("the text is too long");
        }
        self.charge(1 + text.len() / 16)?;
        Ok(Val::Text(text.into()))
    }

    fn list(&self, items: Vec<Val>) -> Eval {
        self.charge(1 + items.len())?;
        Val::list(items)
    }

    fn entry(&self, at: usize) -> Eval<&'a Entry> {
        let found = self.entries.get(at).or(self.context);
        found.ok_or_else(|| Fail::Message("the file does not exist".into()))
    }

    // Names

    /// The context may be outside the entries; it then has the position after the last one.
    fn this(&self) -> Option<usize> {
        let context = self.context?;
        let index = self.index();
        let found = index.paths.get(&context.path.to_lowercase());
        let same = found.filter(|i| {
            self.entries
                .get(**i)
                .is_some_and(|e| e.path == context.path)
        });
        Some(same.copied().unwrap_or(self.entries.len()))
    }

    fn index(&self) -> &Index {
        self.index.get_or_init(|| {
            let mut index = Index::default();
            for (i, entry) in self.entries.iter().enumerate() {
                let path = entry.path.to_lowercase();
                let short = without_md(&path);
                let mut keys = vec![path.as_str()];
                if short.len() != path.len() {
                    keys.push(short);
                }
                for key in keys {
                    index.paths.entry(key.to_owned()).or_insert(i);
                    let name = file_name(key).to_owned();
                    index.names.entry(name).or_default().push(i);
                }
            }
            index
        })
    }

    /// Destination of a link or path, as seen from a note.
    fn resolve(&self, target: &str, from: Option<usize>) -> Eval<Option<usize>> {
        self.charge(2)?;
        let target = target.split_once('#').map_or(target, |(path, _)| path);
        let mut target = target.trim().to_lowercase();
        let from = from.and_then(|i| self.entry(i).ok());
        if target.is_empty() {
            return Ok(None);
        }
        if target.starts_with("./") || target.starts_with("../") {
            let mut parts: Vec<&str> = Vec::new();
            let base = from.map_or(String::new(), |e| folder(&e.path).to_lowercase());
            for part in base.split('/').chain(target.split('/')) {
                match part {
                    "" | "." => {}
                    ".." => {
                        parts.pop();
                    }
                    _ => parts.push(part),
                }
            }
            target = parts.join("/");
        }
        let target = target.trim_start_matches('/');
        let index = self.index();
        if target.contains('/')
            && let Some(found) = index.paths.get(target)
        {
            return Ok(Some(*found));
        }
        let suffix = format!("/{target}");
        let ends = |path: &str| {
            let path = path.to_lowercase();
            path.ends_with(&suffix) || without_md(&path).ends_with(&suffix)
        };
        let Some(named) = index.names.get(file_name(target)) else {
            return Ok(None);
        };
        self.charge(named.len())?;
        let found = named
            .iter()
            .filter(|i| {
                !target.contains('/') || self.entries.get(**i).is_some_and(|e| ends(&e.path))
            })
            .min_by_key(|i| {
                let path = self.entries.get(**i).map_or("", |e| e.path.as_str());
                // The index of the notes has already chosen, when the link is in the text.
                let chosen = named.len() > 1
                    && from.is_some_and(|f| f.resolved_links.iter().any(|l| l == path));
                let near = from.is_some_and(|f| folder(&f.path) == folder(path));
                (!chosen, !near, path.matches('/').count(), path.len(), **i)
            });
        Ok(found.copied())
    }

    fn property(&self, at: usize, name: &str) -> Eval {
        let entry = self.entry(at)?;
        self.charge(1)?;
        let found = entry.properties.get(name).or_else(|| {
            let mut all = entry.properties.iter();
            all.find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v)
        });
        found.map_or(Ok(Val::Null), |v| self.convert(v, at))
    }

    /// Dates, links and URLs are recognised by the text.
    fn convert(&self, value: &Value, from: usize) -> Eval {
        self.charge(1)?;
        Ok(match value {
            Value::Null => Val::Null,
            Value::Bool(b) => Val::Bool(*b),
            Value::Number(n) => Val::Number(*n),
            Value::Text(t) => {
                if let Some(date) = Date::parse(t, self.offset, true) {
                    Val::Date(date)
                } else if let Some((target, display)) = parse_wikilink(t) {
                    Self::link(target, display, Some(from))
                } else if is_url(t) {
                    Val::Url(Rc::new(Url {
                        url: t.clone(),
                        display: None,
                    }))
                } else {
                    self.text(t.clone())?
                }
            }
            Value::List(items) => {
                if let Some(link) = value.unquoted_link()
                    && let Some((target, display)) = parse_wikilink(&link)
                {
                    return Ok(Self::link(target, display, Some(from)));
                }
                let items: Eval<Vec<_>> = items.iter().map(|v| self.convert(v, from)).collect();
                self.list(items?)?
            }
            Value::Map(map) => {
                let fields = map
                    .iter()
                    .map(|(k, v)| Ok((k.clone(), self.convert(v, from)?)));
                Val::object(fields.collect::<Eval<_>>()?)?
            }
        })
    }

    fn link(target: &str, display: Option<&str>, from: Option<usize>) -> Val {
        Val::Link(Rc::new(Link {
            target: target.to_owned(),
            display: display.map(str::to_owned),
            from,
        }))
    }

    /// Properties become an ordinary object.
    fn force(&self, value: Val) -> Eval {
        let Val::Props(at) = value else {
            return Ok(value);
        };
        let entry = self.entry(at)?;
        let fields = entry.properties.iter();
        let fields = fields.map(|(k, v)| Ok((k.clone(), self.convert(v, at)?)));
        Val::object(fields.collect::<Eval<_>>()?)
    }

    fn file_field(&self, at: usize, name: &str) -> Eval {
        let e = self.entry(at)?;
        self.charge(1)?;
        let date = |ms: u64| Date::from_utc(ms as f64, self.offset).map_or(Val::Null, Val::Date);
        let links = |targets: &[String]| {
            let links = targets.iter().map(|t| Self::link(t, None, Some(at)));
            self.list(links.collect())
        };
        Ok(match name {
            "name" => Val::text(file_name(&e.path)),
            "basename" => Val::text(basename(&e.path)),
            "path" => Val::text(&e.path),
            "folder" => Val::text(folder(&e.path)),
            "ext" => Val::text(extension(&e.path)),
            "size" => Val::Number(e.size as f64),
            "ctime" => date(e.created_at),
            "mtime" => date(e.updated_at),
            "tags" => self.list(e.tags.iter().map(|t| Val::Tag(t.as_str().into())).collect())?,
            "links" => links(&e.links)?,
            "embeds" => links(&e.embeds)?,
            "backlinks" => {
                let paths: Vec<_> = e
                    .backlinks
                    .iter()
                    .map(|p| without_md(p).to_owned())
                    .collect();
                links(&paths)?
            }
            "properties" => Val::Props(at),
            "file" => Val::File(at),
            _ => return fail(format!("unknown file property `{name}`")),
        })
    }

    fn formula(&self, name: &str) -> Eval {
        let Some(at) = self.formula_names.get(name).copied() else {
            return fail(format!("unknown formula `{name}`"));
        };
        let Some(formula) = self.formulas.get(at) else {
            return Ok(Val::Null);
        };
        let set = |memo: Memo| {
            if let Some(slot) = self.memo.borrow_mut().get_mut(at) {
                *slot = memo;
            }
        };
        let known = self.memo.borrow().get(at).cloned();
        match known {
            Some(Memo::Done(result)) => return result,
            Some(Memo::Running) => return fail(format!("circular reference in formula `{name}`")),
            _ => {}
        }
        set(Memo::Running);
        let result = match formula.parsed() {
            Ok(expr) => self.eval(expr, &Scope::default()),
            Err(e) => fail(e.clone()),
        };
        // Without steps for this cell, another one may still have them.
        set(if matches!(result, Err(Fail::Exhausted)) {
            Memo::Empty
        } else {
            Memo::Done(result.clone())
        });
        result
    }

    // Expressions

    fn eval(&self, expr: &Expr, scope: &Scope) -> Eval {
        self.charge(1)?;
        let level = self.level.get();
        if level >= MAX_LEVEL {
            return fail("the expression is nested too deeply");
        }
        self.level.set(level + 1);
        let result = match expr {
            Expr::Null => Ok(Val::Null),
            Expr::Bool(b) => Ok(Val::Bool(*b)),
            Expr::Number(n) => Ok(Val::Number(*n)),
            Expr::Text(t) => Ok(Val::Text(t.clone())),
            Expr::Regex(r) => Ok(Val::Regex(r.clone())),
            Expr::List(items) => self
                .eval_all(items, scope)
                .and_then(|items| self.list(items)),
            Expr::Object(fields) => self.eval_object(fields, scope),
            Expr::Name(name) => self.name(name, scope),
            Expr::Member(of, name) => self.eval_member(of, name, scope),
            Expr::Index(of, index) => self.eval_index(of, index, scope),
            Expr::Call(name, args) => self.call(name, args, scope),
            Expr::Method(of, name, args) => self.eval_method(of, name, args, scope),
            Expr::Not(inner) => self.eval(inner, scope).map(|v| Val::Bool(!self.truthy(&v))),
            Expr::Neg(inner) => self.eval(inner, scope).and_then(|v| self.negate(&v)),
            Expr::Binary(op, a, b) => self.eval_binary(*op, a, b, scope),
        };
        self.level.set(level);
        result
    }

    fn eval_all(&self, items: &[Expr], scope: &Scope) -> Eval<Vec<Val>> {
        items.iter().map(|e| self.eval(e, scope)).collect()
    }

    fn eval_object(&self, fields: &[(String, Expr)], scope: &Scope) -> Eval {
        let fields = fields
            .iter()
            .map(|(k, e)| Ok((k.clone(), self.eval(e, scope)?)));
        Val::object(fields.collect::<Eval<_>>()?)
    }

    fn name(&self, name: &str, scope: &Scope) -> Eval {
        let local = match name {
            "value" => &scope.value,
            "index" => &scope.index,
            "acc" => &scope.acc,
            "values" => &scope.values,
            _ => &None,
        };
        if let Some(value) = local {
            return Ok(value.clone());
        }
        if name == "this" {
            return Ok(self.this().map_or(Val::Null, Val::File));
        }
        let Some(row) = self.row.get() else {
            return Ok(Val::Null);
        };
        match name {
            "file" => Ok(Val::File(row)),
            "note" => Ok(Val::Props(row)),
            _ => self.property(row, name),
        }
    }

    fn eval_member(&self, of: &Expr, name: &str, scope: &Scope) -> Eval {
        match of {
            Expr::Name(root) if root == "formula" => self.formula(name),
            Expr::Name(root) if root == "this" => {
                let Some(this) = self.this() else {
                    return Ok(Val::Null);
                };
                match name {
                    "file" => return Ok(Val::File(this)),
                    "note" => return Ok(Val::Props(this)),
                    _ => {}
                }
                let value = self.property(this, name)?;
                if matches!(value, Val::Null) {
                    return Ok(self.file_field(this, name).unwrap_or(Val::Null));
                }
                Ok(value)
            }
            _ => {
                let of = self.eval(of, scope)?;
                self.member(&of, name)
            }
        }
    }

    fn eval_index(&self, of: &Expr, index: &Expr, scope: &Scope) -> Eval {
        let index = self.eval(index, scope)?;
        if let Expr::Name(root) = of
            && let Some(name) = index.as_str()
            && matches!(root.as_str(), "formula" | "this")
        {
            return self.eval_member(of, name, scope);
        }
        let of = self.eval(of, scope)?;
        if let Some(name) = index.as_str() {
            return self.member(&of, name);
        }
        let Some(n) = index.as_number().filter(|n| *n >= 0.0 && n.fract() == 0.0) else {
            return Ok(Val::Null);
        };
        Ok(match &of {
            Val::List(l) => l.items.get(n as usize).cloned().unwrap_or(Val::Null),
            Val::Object(_) | Val::Props(_) => self.member(&of, &number_text(n))?,
            other => match other.as_str() {
                Some(t) => {
                    self.charge(t.len() / 16)?;
                    let c = t.chars().nth(n as usize);
                    c.map_or(Val::Null, |c| Val::text(c.encode_utf8(&mut [0; 4])))
                }
                None => Val::Null,
            },
        })
    }

    fn member(&self, of: &Val, name: &str) -> Eval {
        if name == "length" {
            if let Val::List(l) = of {
                return Ok(Val::Number(l.items.len() as f64));
            }
            if let Some(text) = of.as_str() {
                self.charge(text.len() / 16)?;
                return Ok(Val::Number(text.chars().count() as f64));
            }
        }
        match of {
            Val::File(at) => self.file_field(*at, name),
            Val::Props(at) => self.property(*at, name),
            Val::Object(o) => Ok(o.fields.get(name).cloned().unwrap_or(Val::Null)),
            Val::Date(d) => {
                let f = d.fields();
                Ok(Val::Number(match name {
                    "year" => f.year,
                    "month" => f.month,
                    "day" => f.day,
                    "hour" => f.hour,
                    "minute" => f.minute,
                    "second" => f.second,
                    "millisecond" => f.milli,
                    _ => return fail(format!("a date has no `{name}`")),
                } as f64))
            }
            Val::Duration(d) => match d.field(name) {
                Some(n) => Ok(Val::Number(n)),
                None => fail(format!("a duration has no `{name}`")),
            },
            _ => Ok(Val::Null),
        }
    }

    fn truthy(&self, value: &Val) -> bool {
        match value {
            Val::Props(at) => self.entry(*at).is_ok_and(|e| !e.properties.is_empty()),
            other => other.truthy(),
        }
    }

    // Operators

    fn negate(&self, value: &Val) -> Eval {
        match value {
            Val::Null => Ok(Val::Null),
            Val::Duration(d) => Ok(Val::Duration(d.scale(-1.0))),
            other => match other.as_number() {
                Some(n) => Ok(Val::Number(-n)),
                None => fail(format!("cannot negate a {}", other.type_name())),
            },
        }
    }

    fn eval_binary(&self, op: Op, a: &Expr, b: &Expr, scope: &Scope) -> Eval {
        let a = self.eval(a, scope)?;
        match op {
            Op::And if !self.truthy(&a) => return Ok(Val::Bool(false)),
            Op::Or if self.truthy(&a) => return Ok(Val::Bool(true)),
            _ => {}
        }
        let b = self.eval(b, scope)?;
        let test =
            |wanted: fn(Ordering) -> bool| Ok(Val::Bool(self.compare(&a, &b)?.is_some_and(wanted)));
        match op {
            Op::And | Op::Or => Ok(Val::Bool(self.truthy(&b))),
            Op::Eq => Ok(Val::Bool(self.equal(&a, &b)?)),
            Op::Ne => Ok(Val::Bool(!self.equal(&a, &b)?)),
            Op::Lt => test(Ordering::is_lt),
            Op::Le => test(Ordering::is_le),
            Op::Gt => test(Ordering::is_gt),
            Op::Ge => test(Ordering::is_ge),
            Op::Add => self.add(&a, &b),
            Op::Sub | Op::Mul | Op::Div | Op::Rem => self.arithmetic(op, &a, &b),
        }
    }

    fn shift(date: Date, by: Duration, sign: f64) -> Eval {
        match date.add(by, sign) {
            Some(date) => Ok(Val::Date(date)),
            None => fail("the date is out of range"),
        }
    }

    fn add(&self, a: &Val, b: &Val) -> Eval {
        match (a, b) {
            (Val::Null, other) | (other, Val::Null) => return Ok(other.clone()),
            (Val::Number(x), Val::Number(y)) => return Ok(Val::Number(x + y)),
            (Val::Date(d), other) | (other, Val::Date(d)) => {
                if let Some(by) = other.as_duration() {
                    return Self::shift(*d, by, 1.0);
                }
            }
            (Val::Duration(d), other) | (other, Val::Duration(d)) => {
                if let Some(e) = other.as_duration() {
                    return Ok(Val::Duration(Duration {
                        months: d.months + e.months,
                        ms: d.ms + e.ms,
                    }));
                }
            }
            (Val::Number(_) | Val::Bool(_), Val::Number(_) | Val::Bool(_)) => {
                if let (Some(x), Some(y)) = (a.as_number(), b.as_number()) {
                    return Ok(Val::Number(x + y));
                }
            }
            _ => {}
        }
        self.text(self.to_text(a)? + &self.to_text(b)?)
    }

    fn arithmetic(&self, op: Op, a: &Val, b: &Val) -> Eval {
        if matches!(a, Val::Null) || matches!(b, Val::Null) {
            return Ok(Val::Null);
        }
        match (op, a, b) {
            (Op::Sub, Val::Date(_), _) | (Op::Sub, _, Val::Date(_)) => {
                if let (Val::Date(d), Some(by)) = (a, b.as_duration()) {
                    return Self::shift(*d, by, -1.0);
                }
                if let (Some(x), Some(y)) = (self.as_date(a), self.as_date(b)) {
                    return Ok(Val::Duration(Duration::from_ms((x.ms - y.ms) as f64)));
                }
            }
            (Op::Sub, Val::Duration(_), _) | (Op::Sub, _, Val::Duration(_)) => {
                if let (Some(x), Some(y)) = (a.as_duration(), b.as_duration()) {
                    return Ok(Val::Duration(Duration {
                        months: x.months - y.months,
                        ms: x.ms - y.ms,
                    }));
                }
            }
            (Op::Mul, Val::Duration(d), Val::Number(n))
            | (Op::Mul, Val::Number(n), Val::Duration(d)) => {
                return Ok(Val::Duration(d.scale(*n)));
            }
            (Op::Div, Val::Duration(d), Val::Number(n)) => {
                return Ok(Val::Duration(d.scale(1.0 / n)));
            }
            _ => {}
        }
        let (Some(x), Some(y)) = (a.as_number(), b.as_number()) else {
            let verb = match op {
                Op::Sub => "subtract",
                Op::Mul => "multiply",
                Op::Div => "divide",
                _ => "take the remainder of",
            };
            let (a, b) = (a.type_name(), b.type_name());
            return fail(format!("cannot {verb} {a} and {b}"));
        };
        Ok(Val::Number(match op {
            Op::Sub => x - y,
            Op::Mul => x * y,
            Op::Div => x / y,
            _ => x % y,
        }))
    }

    fn as_date(&self, value: &Val) -> Option<Date> {
        match value {
            Val::Date(d) => Some(*d),
            Val::Text(t) => Date::parse(t, self.offset, true),
            _ => None,
        }
    }

    /// `None` when they have no order, and then every comparison is false.
    fn compare(&self, a: &Val, b: &Val) -> Eval<Option<Ordering>> {
        self.charge(a.weight().size.min(b.weight().size))?;
        if let (Some(x), Some(y)) = (a.as_str(), b.as_str()) {
            return Ok(Some(x.cmp(y)));
        }
        if matches!(a, Val::Date(_)) || matches!(b, Val::Date(_)) {
            let dates = self.as_date(a).zip(self.as_date(b));
            return Ok(dates.map(|(x, y)| x.ms.cmp(&y.ms)));
        }
        if matches!(a, Val::Duration(_)) || matches!(b, Val::Duration(_)) {
            let both = a.as_duration().zip(b.as_duration());
            return Ok(both.and_then(|(x, y)| x.total_ms().partial_cmp(&y.total_ms())));
        }
        let numbers = a.as_number().zip(b.as_number());
        Ok(numbers.and_then(|(x, y)| x.partial_cmp(&y)))
    }

    /// Entry a value refers to, if it is a file or a link.
    fn target(&self, value: &Val) -> Eval<Option<usize>> {
        match value {
            Val::File(at) => Ok(Some(*at)),
            Val::Link(l) => self.resolve(&l.target, l.from),
            _ => Ok(None),
        }
    }

    fn equal(&self, a: &Val, b: &Val) -> Eval<bool> {
        self.charge(a.weight().size.min(b.weight().size))?;
        Ok(match (a, b) {
            (Val::Null, Val::Null) => true,
            (Val::Null, _) | (_, Val::Null) => false,
            (Val::Bool(x), Val::Bool(y)) => x == y,
            (Val::File(_) | Val::Link(_), _) | (_, Val::File(_) | Val::Link(_)) => {
                self.same_file(a, b)?
            }
            (Val::Tag(x), other) | (other, Val::Tag(x)) => {
                other.as_str().is_some_and(|y| same_tag(x, y))
            }
            (Val::List(x), Val::List(y)) => {
                if x.items.len() != y.items.len() {
                    return Ok(false);
                }
                for (p, q) in x.items.iter().zip(&y.items) {
                    if !self.equal(p, q)? {
                        return Ok(false);
                    }
                }
                true
            }
            (Val::Object(_) | Val::Props(_), Val::Object(_) | Val::Props(_)) => {
                let (a, b) = (self.force(a.clone())?, self.force(b.clone())?);
                let (Val::Object(x), Val::Object(y)) = (&a, &b) else {
                    return Ok(false);
                };
                if x.fields.len() != y.fields.len() {
                    return Ok(false);
                }
                for ((k, p), (l, q)) in x.fields.iter().zip(&y.fields) {
                    if k != l || !self.equal(p, q)? {
                        return Ok(false);
                    }
                }
                true
            }
            (Val::Regex(x), Val::Regex(y)) => x.source == y.source,
            (Val::Bool(_), Val::Text(_)) | (Val::Text(_), Val::Bool(_)) => false,
            _ => self.compare(a, b)? == Some(Ordering::Equal),
        })
    }

    fn same_file(&self, a: &Val, b: &Val) -> Eval<bool> {
        let (x, y) = (self.target(a)?, self.target(b)?);
        if x.is_some() && x == y {
            return Ok(true);
        }
        // Text is compared with what the link says, or with the path.
        let (file, text) = if a.as_str().is_some() { (b, a) } else { (a, b) };
        if let Some(text) = text.as_str() {
            let plain = parse_wikilink(text).map_or(text, |(target, _)| target);
            return Ok(match file {
                Val::Link(l) => l.target == plain || l.display.as_deref() == Some(text),
                Val::File(at) => {
                    let path = &self.entry(*at)?.path;
                    path == plain || without_md(path) == plain
                }
                _ => false,
            });
        }
        Ok(match (a, b) {
            (Val::Link(p), Val::Link(q)) if x.is_none() && y.is_none() => p.target == q.target,
            _ => false,
        })
    }

    // Functions

    fn call(&self, name: &str, args: &[Expr], scope: &Scope) -> Eval {
        if name == "if" {
            let [condition, then, rest @ ..] = args else {
                return fail("`if` needs a condition and a result");
            };
            return if self.truthy(&self.eval(condition, scope)?) {
                self.eval(then, scope)
            } else {
                rest.first().map_or(Ok(Val::Null), |e| self.eval(e, scope))
            };
        }
        let args = self.eval_all(args, scope)?;
        let now = Date::from_utc(self.now as f64, self.offset);
        match name {
            "now" => return Ok(now.map_or(Val::Null, Val::Date)),
            "today" => return Ok(now.map_or(Val::Null, |d| Val::Date(d.date()))),
            "random" => return Ok(Val::Number(self.next_random())),
            "max" | "min" => return self.extreme(&args, name == "max"),
            _ => {}
        }
        let Some(first) = args.first() else {
            return fail(format!("`{name}` needs a value"));
        };
        if name == "list" {
            return match first {
                Val::List(_) => Ok(first.clone()),
                other => self.list(vec![other.clone()]),
            };
        }
        if matches!(first, Val::Null) {
            return Ok(Val::Null);
        }
        match name {
            "date" => self.to_date(first),
            "duration" => match first.as_duration() {
                Some(d) => Ok(Val::Duration(d)),
                None => fail("not a valid duration"),
            },
            "number" => match first {
                Val::Date(d) => Ok(Val::Number(d.utc_ms(self.offset) as f64)),
                other => match other.as_number() {
                    Some(n) => Ok(Val::Number(n)),
                    None => fail("not a valid number"),
                },
            },
            "file" => {
                let found = match first {
                    Val::Url(_) => None,
                    other => match other.as_str() {
                        Some(t) => {
                            let path = parse_wikilink(t).map_or(t, |(target, _)| target);
                            self.resolve(path, self.row.get())?
                        }
                        None => self.target(other)?,
                    },
                };
                Ok(found.map_or(Val::Null, Val::File))
            }
            // The interface has no images, icons or HTML inside a cell: the link, name or code.
            "link" | "image" => self.make_link(first, args.get(1)),
            "icon" | "html" => self.text(self.to_text(first)?),
            "escapeHTML" => {
                let mut out = String::new();
                for c in self.to_text(first)?.chars() {
                    match c {
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        '"' => out.push_str("&quot;"),
                        '\'' => out.push_str("&#39;"),
                        _ => out.push(c),
                    }
                }
                self.text(out)
            }
            _ => fail(format!("unknown function `{name}`")),
        }
    }

    fn next_random(&self) -> f64 {
        // SplitMix64: it only has to look random.
        let state = self.random.get().wrapping_add(0x9E37_79B9_7F4A_7C15);
        self.random.set(state);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Largest or smallest, skipping what has no value.
    fn extreme(&self, args: &[Val], largest: bool) -> Eval {
        let mut best: Option<&Val> = None;
        for value in args.iter().filter(|v| !matches!(v, Val::Null)) {
            if value.as_number().is_none() && self.as_date(value).is_none() {
                return fail(format!("expected a number, found a {}", value.type_name()));
            }
            let wins = match best {
                None => true,
                Some(best) => {
                    let order = self.compare(value, best)?;
                    order
                        == Some(if largest {
                            Ordering::Greater
                        } else {
                            Ordering::Less
                        })
                }
            };
            if wins {
                best = Some(value);
            }
        }
        Ok(match best {
            None => Val::Null,
            Some(Val::Text(t)) => parse_number(t).map_or(Val::Text(t.clone()), Val::Number),
            Some(other) => other.clone(),
        })
    }

    fn to_date(&self, value: &Val) -> Eval {
        let date = match value {
            Val::Date(d) => Some(*d),
            Val::Number(n) => Date::from_utc(*n, self.offset),
            // A daily note.
            Val::Link(l) => Date::parse(file_name(&l.target), self.offset, false),
            other => other
                .as_str()
                .and_then(|t| Date::parse(t, self.offset, false)),
        };
        date.map_or_else(|| fail("not a valid date"), |d| Ok(Val::Date(d)))
    }

    fn make_link(&self, to: &Val, display: Option<&Val>) -> Eval {
        let display = match display {
            None | Some(Val::Null) => None,
            Some(v) => Some(self.shown(v)?),
        };
        self.charge(1)?;
        let url = |url: &str, display| {
            Val::Url(Rc::new(Url {
                url: url.to_owned(),
                display,
            }))
        };
        Ok(match to {
            Val::Link(l) => {
                let display = display.or_else(|| l.display.clone());
                Self::link(&l.target, display.as_deref(), l.from)
            }
            Val::Url(u) => url(&u.url, display.or_else(|| u.display.clone())),
            Val::File(at) => {
                let path = without_md(&self.entry(*at)?.path);
                Self::link(path, display.as_deref(), Some(*at))
            }
            other => {
                let text = self.to_text(other)?;
                if is_url(&text) {
                    return Ok(url(&text, display));
                }
                let (target, alias) = parse_wikilink(&text).unwrap_or((&text, None));
                Self::link(target, display.as_deref().or(alias), self.row.get())
            }
        })
    }

    // Methods

    fn eval_method(&self, of: &Expr, name: &str, args: &[Expr], scope: &Scope) -> Eval {
        let of = self.eval(of, scope)?;
        if matches!(name, "filter" | "map" | "reduce") {
            return match &of {
                Val::Null => Ok(Val::Null),
                Val::List(l) => self.each(&l.items, name, args, scope),
                other => fail(format!(
                    "`{name}` needs a list, found a {}",
                    other.type_name()
                )),
            };
        }
        let args = self.eval_all(args, scope)?;
        let of = self.force(of)?;
        self.method(&of, name, &args)
    }

    fn each(&self, items: &[Val], name: &str, args: &[Expr], scope: &Scope) -> Eval {
        let Some(body) = args.first() else {
            return fail(format!("`{name}` needs an expression"));
        };
        let mut scope = scope.clone();
        let reduce = name == "reduce";
        if reduce {
            let start = args.get(1).map(|e| self.eval(e, &scope)).transpose()?;
            scope.acc = Some(start.unwrap_or(Val::Null));
        }
        let mut out = Vec::new();
        for (i, item) in items.iter().enumerate() {
            scope.value = Some(item.clone());
            scope.index = Some(Val::Number(i as f64));
            let result = self.eval(body, &scope)?;
            match name {
                "map" => out.push(result),
                "filter" if self.truthy(&result) => out.push(item.clone()),
                "filter" => {}
                _ => scope.acc = Some(result),
            }
        }
        if reduce {
            return Ok(scope.acc.unwrap_or(Val::Null));
        }
        self.list(out)
    }

    fn method(&self, of: &Val, name: &str, args: &[Val]) -> Eval {
        match name {
            "isTruthy" => return Ok(Val::Bool(of.truthy())),
            "isEmpty" => return Ok(Val::Bool(of.is_empty())),
            "toString" => return self.text(self.to_text(of)?),
            "isType" => {
                let wanted = self.to_text(arg(args, 0)?)?;
                let same = of.type_name().eq_ignore_ascii_case(&wanted)
                    || matches!(of, Val::Url(_)) && wanted == "string";
                return Ok(Val::Bool(same));
            }
            _ => {}
        }
        let found = match of {
            // A property the note does not have: nothing is in it, and the rest has no value.
            Val::Null => {
                let test = matches!(
                    name,
                    "contains"
                        | "containsAll"
                        | "containsAny"
                        | "startsWith"
                        | "endsWith"
                        | "linksTo"
                        | "hasLink"
                        | "hasProperty"
                        | "hasTag"
                        | "inFolder"
                        | "matches"
                );
                Some(if test { Val::Bool(false) } else { Val::Null })
            }
            Val::Number(n) => number_method(*n, name, args)?,
            Val::Duration(d) => number_method(d.total_ms(), name, args)?,
            Val::Date(d) => self.date_method(*d, name, args)?,
            Val::List(l) => self.list_method(&l.items, name, args)?,
            Val::File(at) => self.file_method(*at, name, args)?,
            Val::Link(l) => self.link_method(of, l, name, args)?,
            Val::Regex(r) => match name {
                "matches" => {
                    let text = self.to_text(arg(args, 0)?)?;
                    self.charge_match(r, &text)?;
                    Some(Val::Bool(r.regex.is_match(&text)))
                }
                _ => None,
            },
            Val::Object(o) => match name {
                "keys" => {
                    let keys = o.fields.keys().map(|k| Val::text(k));
                    Some(self.list(keys.collect())?)
                }
                "values" => Some(self.list(o.fields.values().cloned().collect())?),
                _ => None,
            },
            other => match other.as_str() {
                Some(text) => self.text_method(text, name, args)?,
                None => None,
            },
        };
        match found {
            Some(value) => Ok(value),
            None => {
                // Dates and links in the properties were text, so what works on text works on them.
                if matches!(of, Val::Date(_) | Val::Link(_))
                    && let Some(value) = self.text_method(&self.to_text(of)?, name, args)?
                {
                    return Ok(value);
                }
                fail(format!("cannot use `{name}` on a {}", of.type_name()))
            }
        }
    }

    fn date_method(&self, date: Date, name: &str, args: &[Val]) -> Eval<Option<Val>> {
        Ok(Some(match name {
            "date" => Val::Date(date.date()),
            "time" => Val::text(&date.format("HH:mm:ss", self.offset)),
            "format" => {
                let format = self.to_text(arg(args, 0)?)?;
                if format.len() > 1000 {
                    return fail("the date format is too long");
                }
                self.text(date.format(&format, self.offset))?
            }
            "relative" => match Date::from_utc(self.now as f64, self.offset) {
                Some(now) => self.text(date.relative(now))?,
                None => Val::Null,
            },
            _ => return Ok(None),
        }))
    }

    fn charge_match(&self, pattern: &Pattern, text: &str) -> Eval<()> {
        self.charge(1 + text.len() / 4 * pattern.weight as usize)
    }

    fn text_method(&self, text: &str, name: &str, args: &[Val]) -> Eval<Option<Val>> {
        self.charge(1 + text.len() / 16)?;
        let has = |v: &Val| Ok(text.contains(&self.to_text(v)?));
        Ok(Some(match name {
            "contains" => Val::Bool(has(arg(args, 0)?)?),
            "containsAll" => Val::Bool(self.all(args, true, has)?),
            "containsAny" => Val::Bool(self.all(args, false, has)?),
            "startsWith" => Val::Bool(text.starts_with(&self.to_text(arg(args, 0)?)?)),
            "endsWith" => Val::Bool(text.ends_with(&self.to_text(arg(args, 0)?)?)),
            "lower" => self.text(text.to_lowercase())?,
            "upper" => self.text(text.to_uppercase())?,
            "trim" => self.text(text.trim().to_owned())?,
            "reverse" => self.text(text.chars().rev().collect())?,
            "title" => {
                let mut out = String::with_capacity(text.len());
                let mut inside = false;
                for c in text.chars() {
                    if inside {
                        out.push(c);
                    } else {
                        out.extend(c.to_uppercase());
                    }
                    inside = !c.is_whitespace();
                }
                self.text(out)?
            }
            "repeat" => {
                let count = number_arg(args, 0)?;
                if !(count >= 0.0 && count.trunc() * text.len().max(1) as f64 <= MAX_TEXT as f64) {
                    return fail("invalid number of repetitions");
                }
                self.text(text.repeat(count as usize))?
            }
            "slice" => {
                let len = text.chars().count();
                let (start, end) = range(args, len)?;
                let part = text.chars().skip(start).take(end.saturating_sub(start));
                self.text(part.collect())?
            }
            "split" => self.split(text, args)?,
            "replace" => self.replace(text, args)?,
            _ => return Ok(None),
        }))
    }

    /// Whether all (or any) of the values pass.
    fn all(&self, args: &[Val], all: bool, test: impl Fn(&Val) -> Eval<bool>) -> Eval<bool> {
        for value in args {
            if test(value)? != all {
                return Ok(!all);
            }
        }
        Ok(all)
    }

    fn split(&self, text: &str, args: &[Val]) -> Eval {
        let limit = match args.get(1) {
            None | Some(Val::Null) => usize::MAX,
            Some(_) => number_arg(args, 1)?.max(0.0) as usize,
        };
        let mut parts = Vec::new();
        let mut push = |part: &str| {
            self.charge(1)?;
            parts.push(Val::text(part));
            Ok::<_, Fail>(())
        };
        if let Val::Regex(pattern) = arg(args, 0)? {
            self.charge_match(pattern, text)?;
            for part in pattern.regex.split(text).take(limit) {
                push(part)?;
            }
        } else {
            let separator = self.to_text(arg(args, 0)?)?;
            if separator.is_empty() {
                for c in text.chars().take(limit) {
                    push(c.encode_utf8(&mut [0; 4]))?;
                }
            } else {
                for part in text.split(&separator).take(limit) {
                    push(part)?;
                }
            }
        }
        self.list(parts)
    }

    fn replace(&self, text: &str, args: &[Val]) -> Eval {
        let to = self.to_text(arg(args, 1)?)?;
        let mut out = String::new();
        let mut last = 0;
        let grow = |out: &mut String, part: &str| {
            out.push_str(part);
            if out.len() > MAX_TEXT {
                return fail("the text is too long");
            }
            self.charge(1 + part.len() / 16)
        };
        if let Val::Regex(pattern) = arg(args, 0)? {
            self.charge_match(pattern, text)?;
            let limit = if pattern.global { usize::MAX } else { 1 };
            for captures in pattern.regex.captures_iter(text).take(limit) {
                let Some(whole) = captures.get(0) else {
                    continue;
                };
                grow(&mut out, &text[last..whole.start()])?;
                expand(&to, &captures, &mut |part| grow(&mut out, part))?;
                last = whole.end();
            }
        } else {
            let from = self.to_text(arg(args, 0)?)?;
            for (at, found) in text.match_indices(&from) {
                grow(&mut out, &text[last..at])?;
                grow(&mut out, &to)?;
                last = at + found.len();
            }
        }
        grow(&mut out, &text[last..])?;
        self.text(out)
    }

    fn list_method(&self, items: &[Val], name: &str, args: &[Val]) -> Eval<Option<Val>> {
        self.charge(1 + items.len())?;
        let has = |v: &Val| {
            for item in items {
                if self.equal(item, v)? {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        let numbers = || -> Vec<f64> {
            let numbers = items.iter().filter_map(|v| match v {
                Val::Number(n) => Some(*n),
                _ => None,
            });
            numbers.collect()
        };
        Ok(Some(match name {
            "contains" => Val::Bool(has(arg(args, 0)?)?),
            "containsAll" => Val::Bool(self.all(args, true, has)?),
            "containsAny" => Val::Bool(self.all(args, false, has)?),
            "join" => {
                let separator = match args.first() {
                    None => ",".to_owned(),
                    Some(v) => self.to_text(v)?,
                };
                let mut out = String::new();
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(&separator);
                    }
                    out.push_str(&self.to_text(item)?);
                    if out.len() > MAX_TEXT {
                        return fail("the text is too long");
                    }
                    self.charge(separator.len() / 16)?;
                }
                self.text(out)?
            }
            "reverse" => self.list(items.iter().rev().cloned().collect())?,
            "slice" => {
                let (start, end) = range(args, items.len())?;
                self.list(items.get(start..end).unwrap_or_default().to_vec())?
            }
            "flat" => {
                let levels = match args.first() {
                    None => 1,
                    Some(_) => number_arg(args, 0)?.clamp(0.0, 100.0) as usize,
                };
                let mut out = Vec::new();
                self.flatten(items, levels, &mut out)?;
                self.list(out)?
            }
            "sort" => {
                self.charge(
                    items
                        .len()
                        .saturating_mul(items.len().max(2).ilog2() as usize),
                )?;
                let mut keyed = Vec::with_capacity(items.len());
                for item in items {
                    keyed.push((self.sort_key(item)?, item));
                }
                keyed.sort_by(|a, b| a.0.order(&b.0, false));
                self.list(keyed.into_iter().map(|(_, v)| v.clone()).collect())?
            }
            "unique" => {
                let mut seen = HashSet::new();
                let mut out = Vec::new();
                for item in items {
                    if seen.insert(self.key(item)?) {
                        out.push(item.clone());
                    }
                }
                self.list(out)?
            }
            "sum" => Val::Number(numbers().iter().sum()),
            "min" => self.extreme(items, false)?,
            "max" => self.extreme(items, true)?,
            "mean" | "average" => super::summary::mean(&numbers()).map_or(Val::Null, Val::Number),
            "median" => super::summary::median(numbers()).map_or(Val::Null, Val::Number),
            "stddev" => super::summary::stddev(&numbers()).map_or(Val::Null, Val::Number),
            _ => return Ok(None),
        }))
    }

    fn flatten(&self, items: &[Val], levels: usize, out: &mut Vec<Val>) -> Eval<()> {
        for item in items {
            self.charge(1)?;
            match item {
                Val::List(inner) if levels > 0 => self.flatten(&inner.items, levels - 1, out)?,
                other => out.push(other.clone()),
            }
        }
        Ok(())
    }

    fn link_method(&self, of: &Val, link: &Link, name: &str, args: &[Val]) -> Eval<Option<Val>> {
        let file = self.target(of)?;
        Ok(match name {
            "asFile" => Some(file.map_or(Val::Null, Val::File)),
            "linksTo" => Some(Val::Bool(match file {
                Some(at) => self.has_link(at, arg(args, 0)?)?,
                None => false,
            })),
            // A property may have one link where other notes have a list of them.
            "contains" => {
                let value = arg(args, 0)?;
                let inside = value.as_str().is_some_and(|t| {
                    link.target.contains(t) || link.display.as_ref().is_some_and(|d| d.contains(t))
                });
                Some(Val::Bool(inside || self.equal(of, value)?))
            }
            "asLink" | "hasLink" | "hasProperty" | "hasTag" | "inFolder" => match file {
                Some(at) => self.file_method(at, name, args)?,
                None if name == "asLink" => Some(of.clone()),
                None => Some(Val::Bool(false)),
            },
            _ => None,
        })
    }

    fn file_method(&self, at: usize, name: &str, args: &[Val]) -> Eval<Option<Val>> {
        let entry = self.entry(at)?;
        Ok(Some(match name {
            "asLink" => self.make_link(&Val::File(at), args.first())?,
            "asFile" => Val::File(at),
            "hasLink" | "linksTo" => Val::Bool(self.has_link(at, arg(args, 0)?)?),
            "hasProperty" => {
                let name = self.to_text(arg(args, 0)?)?;
                self.charge(entry.properties.len())?;
                let mut keys = entry.properties.keys();
                Val::Bool(keys.any(|k| k.eq_ignore_ascii_case(&name)))
            }
            "hasTag" => {
                let mut wanted = Vec::new();
                for value in args {
                    match value {
                        Val::List(l) => {
                            for v in &l.items {
                                wanted.push(self.to_text(v)?);
                            }
                        }
                        other => wanted.push(self.to_text(other)?),
                    }
                }
                self.charge(1 + wanted.len().saturating_mul(entry.tags.len()))?;
                let wanted: Vec<String> = wanted
                    .iter()
                    .map(|w| w.trim_start_matches('#').to_lowercase())
                    .filter(|w| !w.is_empty())
                    .collect();
                Val::Bool(entry.tags.iter().any(|tag| {
                    let tag = tag.to_lowercase();
                    wanted.iter().any(|w| {
                        let rest = tag.strip_prefix(w.as_str());
                        rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
                    })
                }))
            }
            "inFolder" => {
                let wanted = self.to_text(arg(args, 0)?)?;
                let wanted = wanted.trim_matches('/');
                let folder = folder(&entry.path);
                let rest = folder.strip_prefix(wanted);
                let inside = rest.is_some_and(|r| r.is_empty() || r.starts_with('/'));
                Val::Bool(wanted.is_empty() || inside)
            }
            _ => return Ok(None),
        }))
    }

    fn has_link(&self, at: usize, to: &Val) -> Eval<bool> {
        let entry = self.entry(at)?;
        self.charge(1 + entry.links.len() + entry.resolved_links.len())?;
        let text = match to {
            Val::Link(l) => Some(l.target.as_str()),
            other => other.as_str(),
        };
        let text = text.map(|t| parse_wikilink(t).map_or(t, |(target, _)| target));
        let found = match (to, text) {
            (Val::Link(_) | Val::File(_), _) => self.target(to)?,
            (_, Some(text)) => self.resolve(text, Some(at))?,
            _ => None,
        };
        if let Some(found) = found {
            let path = &self.entry(found)?.path;
            if entry.resolved_links.contains(path) {
                return Ok(true);
            }
            for embed in &entry.embeds {
                if self.resolve(embed, Some(at))? == Some(found) {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        // Links to what does not exist are compared by the text.
        let Some(text) = text else {
            return Ok(false);
        };
        let wanted = without_md(text).to_lowercase();
        let mut links = entry.links.iter().chain(&entry.embeds);
        Ok(links.any(|l| without_md(l).to_lowercase() == wanted))
    }

    // Results

    /// The value as `toString` gives it.
    pub fn to_text(&self, value: &Val) -> Eval<String> {
        let mut out = String::new();
        self.write(value, &mut out, false)?;
        Ok(out)
    }

    /// The value as someone reads it.
    pub fn shown(&self, value: &Val) -> Eval<String> {
        let mut out = String::new();
        self.write(value, &mut out, true)?;
        Ok(out)
    }

    fn write(&self, value: &Val, out: &mut String, shown: bool) -> Eval<()> {
        self.charge(value.weight().size.min(64))?;
        match value {
            Val::Null => {}
            Val::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Val::Number(n) => out.push_str(&number_text(*n)),
            Val::Text(t) => out.push_str(t),
            Val::Tag(t) => {
                out.push('#');
                out.push_str(t);
            }
            Val::Date(d) if shown && d.has_time => {
                out.push_str(&d.format("YYYY-MM-DD HH:mm", self.offset));
            }
            Val::Date(d) => out.push_str(&d.iso()),
            Val::Duration(d) => out.push_str(&d.text()),
            Val::List(l) => {
                for (i, item) in l.items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    self.write(item, out, shown)?;
                }
            }
            Val::Object(o) => {
                out.push('{');
                for (i, (key, item)) in o.fields.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(key);
                    out.push_str(": ");
                    self.write(item, out, shown)?;
                }
                out.push('}');
            }
            Val::Props(_) => self.write(&self.force(value.clone())?, out, shown)?,
            Val::Link(l) if shown => out.push_str(l.display.as_ref().unwrap_or(&l.target)),
            Val::Link(l) => out.push_str(&wikilink(l)),
            Val::Url(u) if shown => out.push_str(u.display.as_ref().unwrap_or(&u.url)),
            Val::Url(u) => out.push_str(&u.url),
            Val::File(at) if shown => out.push_str(basename(&self.entry(*at)?.path)),
            Val::File(at) => out.push_str(&self.entry(*at)?.path),
            Val::Regex(r) => {
                out.push('/');
                out.push_str(&r.source);
                out.push('/');
            }
        }
        Ok(())
    }

    /// Equal for equal values, and different for the others.
    pub fn key(&self, value: &Val) -> Eval<String> {
        self.charge(value.weight().size)?;
        Ok(match value {
            Val::List(l) => {
                let mut out = String::from("[");
                for item in &l.items {
                    let key = self.key(item)?;
                    out.push_str(&format!("{}:{key}", key.len()));
                }
                out
            }
            Val::File(_) | Val::Link(_) => match (self.target(value)?, value) {
                (Some(at), _) => format!("file {at}"),
                (None, Val::Link(l)) => format!("link {}", l.target),
                _ => String::new(),
            },
            Val::Date(d) => format!("date {}", d.ms),
            Val::Duration(d) => format!("duration {}", d.total_ms()),
            Val::Tag(t) => format!("tag {}", t.to_lowercase()),
            other => format!("{} {}", other.type_name(), self.to_text(other)?),
        })
    }

    pub fn sort_key(&self, value: &Val) -> Eval<SortKey> {
        Ok(match value {
            Val::Null => SortKey::Empty,
            Val::Number(n) if n.is_nan() => SortKey::Empty,
            Val::Bool(b) => SortKey::Number(f64::from(u8::from(*b))),
            Val::Number(n) => SortKey::Number(*n),
            Val::Duration(d) => SortKey::Number(d.total_ms()),
            Val::Date(d) => SortKey::Date(d.ms),
            other if other.is_empty() => SortKey::Empty,
            Val::Tag(t) => SortKey::Text(t.chars().take(200).collect()),
            other => SortKey::Text(self.shown(other)?.chars().take(200).collect()),
        })
    }

    /// Reserves room in the result.
    pub fn reserve(&self, bytes: usize) -> Eval<()> {
        self.output.set(self.output.get().saturating_add(bytes));
        if self.output.get() > MAX_OUTPUT {
            return fail("the result is too large");
        }
        Ok(())
    }

    pub fn output(&self, value: &Val) -> Eval<BaseValue> {
        // Dates, numbers and lists take more than their text.
        self.reserve(value.weight().size.saturating_mul(64))?;
        Ok(match value {
            Val::Null => BaseValue::Null,
            Val::Bool(b) => BaseValue::Bool(*b),
            // JSON has no such numbers.
            Val::Number(n) if !n.is_finite() => BaseValue::Text(number_text(*n)),
            Val::Number(n) => BaseValue::Number(*n),
            Val::Date(d) => BaseValue::Date(d.iso()),
            Val::List(l) => {
                let items = l.items.iter().map(|v| self.output(v));
                BaseValue::List(items.collect::<Eval<_>>()?)
            }
            Val::Link(l) => BaseValue::Link(wikilink(l)),
            Val::File(at) => {
                let path = without_md(&self.entry(*at)?.path);
                BaseValue::Link(format!("[[{path}|{}]]", file_name(path)))
            }
            Val::Url(u) => BaseValue::Text(match &u.display {
                Some(display) => format!("[{display}]({})", u.url),
                None => u.url.clone(),
            }),
            other => BaseValue::Text(self.to_text(other)?),
        })
    }

    /// First image of the property of a card.
    pub fn cover(&self, value: &Val) -> Option<String> {
        let first = match value {
            Val::List(l) => l.items.first()?,
            other => other,
        };
        let text = self.to_text(first).ok()?;
        self.reserve(text.len()).ok()?;
        (!text.is_empty()).then_some(text)
    }
}

pub enum SortKey {
    Empty,
    Number(f64),
    Date(i64),
    Text(String),
}

impl SortKey {
    /// Empty ones are last in both directions.
    pub fn order(&self, other: &Self, descending: bool) -> Ordering {
        let rank = |k: &Self| match k {
            Self::Number(_) => 0,
            Self::Date(_) => 1,
            Self::Text(_) => 2,
            Self::Empty => 3,
        };
        let order = match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Self::Date(a), Self::Date(b)) => a.cmp(b),
            (Self::Text(a), Self::Text(b)) => natural(a, b),
            (Self::Empty, _) | (_, Self::Empty) => return rank(self).cmp(&rank(other)),
            _ => rank(self).cmp(&rank(other)),
        };
        if descending { order.reverse() } else { order }
    }
}

fn wikilink(link: &Link) -> String {
    match &link.display {
        Some(display) => format!("[[{}|{display}]]", link.target),
        None => format!("[[{}]]", link.target),
    }
}

fn arg(args: &[Val], at: usize) -> Eval<&Val> {
    args.get(at)
        .ok_or_else(|| Fail::Message("an argument is missing".into()))
}

fn number_arg(args: &[Val], at: usize) -> Eval<f64> {
    let value = arg(args, at)?;
    value
        .as_number()
        .ok_or_else(|| Fail::Message(format!("expected a number, found a {}", value.type_name())))
}

fn range(args: &[Val], len: usize) -> Eval<(usize, usize)> {
    let start = position(number_arg(args, 0)?, len);
    let end = match args.get(1) {
        None | Some(Val::Null) => len,
        Some(_) => position(number_arg(args, 1)?, len),
    };
    Ok((start, end))
}

fn number_method(n: f64, name: &str, args: &[Val]) -> Eval<Option<Val>> {
    let digits = || {
        if args.is_empty() {
            Ok(0.0)
        } else {
            number_arg(args, 0)
        }
    };
    Ok(Some(match name {
        "abs" => Val::Number(n.abs()),
        "ceil" => Val::Number(n.ceil()),
        "floor" => Val::Number(n.floor()),
        "round" => Val::Number(round(n, digits()?)),
        "toFixed" => Val::Text(to_fixed(n, digits()?)?.into()),
        _ => return Ok(None),
    }))
}

/// `$1`, `$&`, `$<name>` and `$$` of a replacement, as in JavaScript.
fn expand(
    to: &str,
    captures: &regex::Captures<'_>,
    push: &mut dyn FnMut(&str) -> Eval<()>,
) -> Eval<()> {
    let mut rest = to;
    while let Some(at) = rest.find('$') {
        push(&rest[..at])?;
        rest = &rest[at + 1..];
        let digits = rest.bytes().take(2).take_while(u8::is_ascii_digit).count();
        // `$12` is group 1 followed by a 2 when there is no group 12.
        let group = (1..=digits).rev().find_map(|len| {
            let n: usize = rest[..len].parse().ok()?;
            (n > 0 && n < captures.len()).then_some((n, len))
        });
        if let Some((n, len)) = group {
            push(captures.get(n).map_or("", |m| m.as_str()))?;
            rest = &rest[len..];
        } else if let Some(tail) = rest.strip_prefix('&') {
            push(captures.get(0).map_or("", |m| m.as_str()))?;
            rest = tail;
        } else if let Some((name, tail)) = rest.strip_prefix('<').and_then(|r| r.split_once('>')) {
            push(captures.name(name).map_or("", |m| m.as_str()))?;
            rest = tail;
        } else {
            push("$")?;
            rest = rest.strip_prefix('$').unwrap_or(rest);
        }
    }
    push(rest)
}
