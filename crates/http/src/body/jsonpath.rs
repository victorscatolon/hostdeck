//! JSONPath (RFC 9535) over the text of a JSON.
use super::json::{Doc, Kind, unescape};
use super::{Budget, Out};
use hostdeck_core::{Error, ErrorCode, Result};
use regex::Regex;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;

const MAX_DEPTH: usize = 64;
/// Largest index allowed: what fits in the numbers of JavaScript.
const MAX_INT: i64 = 9_007_199_254_740_991;

/// Writes the value found, or an array with all of them when the path may find several.
pub(super) fn filter(text: &str, path: &str, pretty: bool, out: &mut Out) -> Result<()> {
    let path = match path.as_bytes().first() {
        Some(b'$') => path.to_owned(),
        Some(b'.' | b'[') => format!("${path}"),
        _ => format!("$.{path}"),
    };
    let query = Parser::parse(&path)?;
    let doc = Doc::parse(text)?;
    let found = Eval::new(&doc).query(&query, 0)?;
    if query.is_singular() {
        if let Some(node) = found.first() {
            doc.write(*node, pretty, out);
        }
        return Ok(());
    }
    // Each one is already valid, so the array is formatted as a whole.
    let mut all = String::from("[");
    for (i, node) in found.iter().enumerate() {
        if i > 0 {
            all.push(',');
        }
        all.push_str(doc.source(*node));
        if all.len() / 4 > out.limit && !pretty {
            break;
        }
        if all.len() > 256 << 20 {
            return Err(Error::invalid("the filter finds too much"));
        }
    }
    all.push(']');
    if pretty {
        super::json::pretty(&all, out);
    } else {
        out.push(&all);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
struct Query {
    /// `@` instead of `$`.
    relative: bool,
    segments: Vec<Segment>,
}

#[derive(Debug, Clone, PartialEq)]
struct Segment {
    descendants: bool,
    selectors: Vec<Selector>,
}

#[derive(Debug, Clone, PartialEq)]
enum Selector {
    Name(String),
    Wildcard,
    Index(i64),
    Slice(Option<i64>, Option<i64>, i64),
    Filter(Box<Logical>),
}

#[derive(Debug, Clone, PartialEq)]
enum Logical {
    Any(Vec<Logical>),
    All(Vec<Logical>),
    Not(Box<Logical>),
    Exists(Query),
    Compare(Operand, Operator, Operand),
    Match(Box<(Operand, Operand)>, bool),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Operator {
    Equal,
    Different,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

#[derive(Debug, Clone, PartialEq)]
enum Operand {
    Literal(Value),
    Query(Query),
    Length(Box<Operand>),
    Count(Query),
    Value(Query),
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Nothing,
    Null,
    Bool(bool),
    Number(Number),
    Text(String),
    /// Array or object.
    Node(u32),
}

/// Integers are compared exactly: identifiers do not fit in a float.
#[derive(Debug, Clone, Copy)]
struct Number(Option<i128>, f64);

impl Number {
    fn parse(text: &str) -> Self {
        Self(text.parse().ok(), text.parse().unwrap_or(f64::NAN))
    }
    fn order(self, other: Self) -> Option<Ordering> {
        match (self.0, other.0) {
            (Some(a), Some(b)) => Some(a.cmp(&b)),
            _ => self.1.partial_cmp(&other.1),
        }
    }
}
impl PartialEq for Number {
    fn eq(&self, other: &Self) -> bool {
        self.order(*other) == Some(Ordering::Equal)
    }
}

impl Query {
    fn is_singular(&self) -> bool {
        self.segments.iter().all(|s| {
            !s.descendants && matches!(s.selectors[..], [Selector::Name(_) | Selector::Index(_)])
        })
    }
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn parse(text: &'a str) -> Result<Query> {
        let mut parser = Self {
            text,
            at: 0,
            depth: 0,
        };
        parser.expect('$')?;
        let segments = parser.segments()?;
        if parser.at < text.len() {
            return Err(parser.error("unexpected character"));
        }
        Ok(Query {
            relative: false,
            segments,
        })
    }

    fn error(&self, what: &str) -> Error {
        let column = self.text[..self.at.min(self.text.len())].chars().count() + 1;
        Error::invalid(format!("invalid JSONPath: {what} at column {column}"))
    }
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }
    fn eat(&mut self, what: &str) -> bool {
        let found = self.rest().starts_with(what);
        if found {
            self.at += what.len();
        }
        found
    }
    fn expect(&mut self, c: char) -> Result<()> {
        if self.peek() == Some(c) {
            self.next();
            return Ok(());
        }
        Err(self.error(&format!("expected '{c}'")))
    }
    fn blank(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\r' | '\n')) {
            self.at += 1;
        }
    }

    fn segments(&mut self) -> Result<Vec<Segment>> {
        let mut out = Vec::new();
        loop {
            let before = self.at;
            self.blank();
            let descendants = self.eat("..");
            if descendants || self.eat(".") {
                let selector = match self.peek() {
                    Some('*') => {
                        self.next();
                        Selector::Wildcard
                    }
                    Some('[') if descendants => {
                        out.push(Segment {
                            descendants,
                            selectors: self.bracket()?,
                        });
                        continue;
                    }
                    _ => Selector::Name(self.short_name()?),
                };
                out.push(Segment {
                    descendants,
                    selectors: vec![selector],
                });
            } else if self.peek() == Some('[') {
                out.push(Segment {
                    descendants: false,
                    selectors: self.bracket()?,
                });
            } else {
                self.at = before;
                return Ok(out);
            }
        }
    }

    fn short_name(&mut self) -> Result<String> {
        let rest = self.rest();
        let valid = |(i, c): (usize, char)| {
            c.is_ascii_alphabetic() || c == '_' || !c.is_ascii() || (i > 0 && c.is_ascii_digit())
        };
        let end = rest
            .char_indices()
            .find(|x| !valid(*x))
            .map_or(rest.len(), |(i, _)| i);
        if end == 0 {
            return Err(self.error("expected a name"));
        }
        self.at += end;
        Ok(rest[..end].to_owned())
    }

    fn bracket(&mut self) -> Result<Vec<Selector>> {
        self.expect('[')?;
        let mut out = Vec::new();
        loop {
            self.blank();
            out.push(self.selector()?);
            self.blank();
            if self.eat("]") {
                return Ok(out);
            }
            self.expect(',')?;
        }
    }

    fn selector(&mut self) -> Result<Selector> {
        match self.peek() {
            Some('*') => {
                self.next();
                Ok(Selector::Wildcard)
            }
            Some('\'' | '"') => Ok(Selector::Name(self.string()?)),
            Some('?') => {
                self.next();
                self.blank();
                Ok(Selector::Filter(Box::new(self.any()?)))
            }
            _ => {
                let start = self.integer()?;
                let after = self.at;
                self.blank();
                if !self.eat(":") {
                    self.at = after;
                    return start
                        .map(Selector::Index)
                        .ok_or_else(|| self.error("expected a selector"));
                }
                self.blank();
                let end = self.integer()?;
                let mut step = None;
                let after = self.at;
                self.blank();
                if self.eat(":") {
                    self.blank();
                    step = self.integer()?;
                } else {
                    self.at = after;
                }
                Ok(Selector::Slice(start, end, step.unwrap_or(1)))
            }
        }
    }

    fn integer(&mut self) -> Result<Option<i64>> {
        let rest = self.rest();
        let sign = usize::from(rest.starts_with('-'));
        let digits = rest[sign..].bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return if sign == 1 {
                Err(self.error("expected a number"))
            } else {
                Ok(None)
            };
        }
        let text = &rest[..sign + digits];
        let zero = rest.as_bytes()[sign] == b'0';
        let value = text
            .parse()
            .ok()
            .filter(|v: &i64| v.abs() <= MAX_INT && !(zero && (digits > 1 || sign == 1)))
            .ok_or_else(|| self.error("invalid number"))?;
        self.at += text.len();
        Ok(Some(value))
    }

    fn string(&mut self) -> Result<String> {
        let quote = self.next().unwrap_or('"');
        let mut out = String::new();
        loop {
            let c = self.next().ok_or_else(|| self.error("text without end"))?;
            match c {
                _ if c == quote => return Ok(out),
                '\0'..='\x1f' => return Err(self.error("invalid character")),
                '\\' => {
                    let c = self.next().ok_or_else(|| self.error("text without end"))?;
                    out.push(match c {
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        '/' | '\\' => c,
                        _ if c == quote => c,
                        'u' => self.unicode()?,
                        _ => return Err(self.error("invalid escape")),
                    });
                }
                _ => out.push(c),
            }
        }
    }

    fn unicode(&mut self) -> Result<char> {
        let unit = |p: &mut Self| -> Result<u16> {
            let value = p
                .rest()
                .get(..4)
                .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|h| u16::from_str_radix(h, 16).ok())
                .ok_or_else(|| p.error("invalid escape"))?;
            p.at += 4;
            Ok(value)
        };
        let first = unit(self)?;
        let units = if (0xd800..0xdc00).contains(&first) {
            if !self.eat("\\u") {
                return Err(self.error("invalid escape"));
            }
            vec![first, unit(self)?]
        } else {
            vec![first]
        };
        match char::decode_utf16(units).next() {
            Some(Ok(c)) => Ok(c),
            _ => Err(self.error("invalid escape")),
        }
    }

    fn any(&mut self) -> Result<Logical> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("too many levels"));
        }
        let mut all = vec![self.all()?];
        loop {
            self.blank();
            if !self.eat("||") {
                break;
            }
            self.blank();
            all.push(self.all()?);
        }
        self.depth -= 1;
        Ok(if all.len() == 1 {
            all.remove(0)
        } else {
            Logical::Any(all)
        })
    }

    fn all(&mut self) -> Result<Logical> {
        let mut all = vec![self.basic()?];
        loop {
            self.blank();
            if !self.eat("&&") {
                break;
            }
            self.blank();
            all.push(self.basic()?);
        }
        Ok(if all.len() == 1 {
            all.remove(0)
        } else {
            Logical::All(all)
        })
    }

    fn basic(&mut self) -> Result<Logical> {
        let negated = self.eat("!");
        self.blank();
        let result = if self.eat("(") {
            self.blank();
            let inner = self.any()?;
            self.blank();
            self.expect(')')?;
            inner
        } else {
            self.test(negated)?
        };
        Ok(if negated {
            Logical::Not(Box::new(result))
        } else {
            result
        })
    }

    fn test(&mut self, negated: bool) -> Result<Logical> {
        for (name, whole) in [("match(", true), ("search(", false)] {
            if self.eat(name) {
                let value = self.argument()?;
                self.blank();
                self.expect(',')?;
                let pattern = self.argument()?;
                self.close()?;
                return Ok(Logical::Match(Box::new((value, pattern)), whole));
            }
        }
        let left = self.operand()?;
        let after = self.at;
        self.blank();
        let operator = [
            ("==", Operator::Equal),
            ("!=", Operator::Different),
            ("<=", Operator::LessOrEqual),
            (">=", Operator::GreaterOrEqual),
            ("<", Operator::Less),
            (">", Operator::Greater),
        ]
        .into_iter()
        .find_map(|(text, op)| self.eat(text).then_some(op));
        let Some(operator) = operator.filter(|_| !negated) else {
            self.at = after;
            return match left {
                Operand::Query(query) => Ok(Logical::Exists(query)),
                _ => Err(self.error("expected a comparison")),
            };
        };
        self.blank();
        let right = self.operand()?;
        for side in [&left, &right] {
            if matches!(side, Operand::Query(q) if !q.is_singular()) {
                return Err(self.error("a comparison needs a path to a single value"));
            }
        }
        Ok(Logical::Compare(left, operator, right))
    }

    fn close(&mut self) -> Result<()> {
        self.blank();
        self.expect(')')
    }

    /// Argument of a function that takes a value.
    fn argument(&mut self) -> Result<Operand> {
        self.blank();
        let operand = self.operand()?;
        if matches!(&operand, Operand::Query(q) if !q.is_singular()) {
            return Err(self.error("the function needs a path to a single value"));
        }
        Ok(operand)
    }

    fn nodes(&mut self) -> Result<Query> {
        self.blank();
        match self.operand()? {
            Operand::Query(query) => {
                self.close()?;
                Ok(query)
            }
            _ => Err(self.error("the function needs a path")),
        }
    }

    fn operand(&mut self) -> Result<Operand> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("too many levels"));
        }
        let found = self.operand_inner();
        self.depth -= 1;
        found
    }

    fn operand_inner(&mut self) -> Result<Operand> {
        for relative in [true, false] {
            if self.eat(if relative { "@" } else { "$" }) {
                return Ok(Operand::Query(Query {
                    relative,
                    segments: self.segments()?,
                }));
            }
        }
        if self.eat("length(") {
            let inner = self.argument()?;
            self.close()?;
            return Ok(Operand::Length(Box::new(inner)));
        }
        if self.eat("count(") {
            return Ok(Operand::Count(self.nodes()?));
        }
        if self.eat("value(") {
            return Ok(Operand::Value(self.nodes()?));
        }
        for (word, value) in [
            ("true", Value::Bool(true)),
            ("false", Value::Bool(false)),
            ("null", Value::Null),
        ] {
            if self.eat(word) {
                return Ok(Operand::Literal(value));
            }
        }
        match self.peek() {
            Some('\'' | '"') => Ok(Operand::Literal(Value::Text(self.string()?))),
            Some('-' | '0'..='9') => {
                let rest = self.rest();
                let end = rest
                    .find(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c)))
                    .unwrap_or(rest.len());
                let text = &rest[..end];
                let digits = text.strip_prefix('-').unwrap_or(text);
                let leading = digits.len() > 1
                    && digits.starts_with('0')
                    && digits.as_bytes()[1].is_ascii_digit();
                if leading || super::pretty_json(text).is_none() {
                    return Err(self.error("invalid number"));
                }
                self.at += end;
                Ok(Operand::Literal(Value::Number(Number::parse(text))))
            }
            _ => Err(self.error("expected a value")),
        }
    }
}

struct Eval<'a> {
    doc: &'a Doc<'a>,
    budget: Budget,
    patterns: RefCell<HashMap<(String, bool), Option<Regex>>>,
}

impl<'a> Eval<'a> {
    fn new(doc: &'a Doc<'a>) -> Self {
        Self {
            doc,
            budget: Budget::new(),
            patterns: RefCell::default(),
        }
    }

    fn children(&self, node: u32) -> Vec<u32> {
        match &self.doc.nodes[node as usize].kind {
            Kind::Plain => Vec::new(),
            Kind::Array(items) => items.clone(),
            Kind::Object(items) => items.iter().map(|(_, i)| *i).collect(),
        }
    }

    fn query(&self, query: &Query, current: u32) -> Result<Vec<u32>> {
        let mut nodes = vec![if query.relative { current } else { 0 }];
        for segment in &query.segments {
            let mut next = Vec::new();
            for &node in &nodes {
                if !segment.descendants {
                    self.select(segment, node, &mut next)?;
                    continue;
                }
                // Each value before its children.
                let mut stack = vec![node];
                while let Some(node) = stack.pop() {
                    self.select(segment, node, &mut next)?;
                    let mut children = self.children(node);
                    children.reverse();
                    self.budget.spend(children.len() + 1)?;
                    stack.extend(children);
                }
            }
            nodes = next;
        }
        Ok(nodes)
    }

    fn select(&self, segment: &Segment, node: u32, out: &mut Vec<u32>) -> Result<()> {
        let kind = &self.doc.nodes[node as usize].kind;
        self.budget.spend(1)?;
        for selector in &segment.selectors {
            match (selector, kind) {
                (Selector::Name(name), Kind::Object(items)) => {
                    self.budget.spend(items.len() / 8)?;
                    out.extend(items.iter().find(|(n, _)| n == name).map(|(_, i)| *i));
                }
                (Selector::Index(index), Kind::Array(items)) => {
                    out.extend(absolute(*index, items.len()).and_then(|i| items.get(i)));
                }
                (Selector::Slice(start, end, step), Kind::Array(items)) => {
                    let picked = slice(*start, *end, *step, items.len());
                    self.budget.spend(picked.len())?;
                    out.extend(picked.iter().map(|i| items[*i]));
                }
                (Selector::Wildcard, _) => {
                    let children = self.children(node);
                    self.budget.spend(children.len())?;
                    out.extend(children);
                }
                (Selector::Filter(test), _) => {
                    for child in self.children(node) {
                        self.budget.spend(1)?;
                        if self.test(test, child)? {
                            out.push(child);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn test(&self, test: &Logical, node: u32) -> Result<bool> {
        Ok(match test {
            Logical::Any(all) => {
                for test in all {
                    if self.test(test, node)? {
                        return Ok(true);
                    }
                }
                false
            }
            Logical::All(all) => {
                for test in all {
                    if !self.test(test, node)? {
                        return Ok(false);
                    }
                }
                true
            }
            Logical::Not(test) => !self.test(test, node)?,
            Logical::Exists(query) => !self.query(query, node)?.is_empty(),
            Logical::Compare(left, operator, right) => {
                let (left, right) = (self.value(left, node)?, self.value(right, node)?);
                let order = || match (&left, &right) {
                    (Value::Number(a), Value::Number(b)) => a.order(*b),
                    (Value::Text(a), Value::Text(b)) => Some(a.cmp(b)),
                    _ => None,
                };
                match operator {
                    Operator::Equal => self.equal(&left, &right)?,
                    Operator::Different => !self.equal(&left, &right)?,
                    Operator::Less => order() == Some(Ordering::Less),
                    Operator::Greater => order() == Some(Ordering::Greater),
                    Operator::LessOrEqual => {
                        order() == Some(Ordering::Less) || self.equal(&left, &right)?
                    }
                    Operator::GreaterOrEqual => {
                        order() == Some(Ordering::Greater) || self.equal(&left, &right)?
                    }
                }
            }
            Logical::Match(arguments, whole) => {
                let (value, pattern) = &**arguments;
                match (self.value(value, node)?, self.value(pattern, node)?) {
                    (Value::Text(text), Value::Text(pattern)) => {
                        self.budget.spend(text.len() / 16)?;
                        self.matches(&text, pattern, *whole)?
                    }
                    _ => false,
                }
            }
        })
    }

    fn matches(&self, text: &str, pattern: String, whole: bool) -> Result<bool> {
        let mut patterns = self.patterns.borrow_mut();
        if patterns.len() > 1000 {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "the filter uses too many different patterns",
            ));
        }
        let regex = patterns
            .entry((pattern, whole))
            .or_insert_with_key(|(p, _)| {
                let pattern = i_regexp(p);
                Regex::new(&if whole {
                    format!("^(?:{pattern})$")
                } else {
                    pattern
                })
                .ok()
            });
        Ok(regex.as_ref().is_some_and(|r| r.is_match(text)))
    }

    fn value(&self, operand: &Operand, node: u32) -> Result<Value> {
        Ok(match operand {
            Operand::Literal(value) => value.clone(),
            Operand::Query(query) => match self.query(query, node)?.first() {
                Some(node) => self.read(*node),
                None => Value::Nothing,
            },
            Operand::Count(query) => count(self.query(query, node)?.len()),
            Operand::Value(query) => match self.query(query, node)?[..] {
                [node] => self.read(node),
                _ => Value::Nothing,
            },
            Operand::Length(inner) => match self.value(inner, node)? {
                Value::Text(text) => count(text.chars().count()),
                Value::Node(node) => count(self.children(node).len()),
                _ => Value::Nothing,
            },
        })
    }

    fn read(&self, node: u32) -> Value {
        if !matches!(self.doc.nodes[node as usize].kind, Kind::Plain) {
            return Value::Node(node);
        }
        match self.doc.source(node) {
            "null" => Value::Null,
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            text if text.starts_with('"') => Value::Text(unescape(text)),
            text => Value::Number(Number::parse(text)),
        }
    }

    fn equal(&self, left: &Value, right: &Value) -> Result<bool> {
        let (Value::Node(left), Value::Node(right)) = (left, right) else {
            return Ok(left == right);
        };
        let mut pairs = vec![(*left, *right)];
        while let Some((left, right)) = pairs.pop() {
            self.budget.spend(1)?;
            match (
                &self.doc.nodes[left as usize].kind,
                &self.doc.nodes[right as usize].kind,
            ) {
                (Kind::Array(a), Kind::Array(b)) if a.len() == b.len() => {
                    pairs.extend(a.iter().copied().zip(b.iter().copied()));
                }
                (Kind::Object(a), Kind::Object(b)) if a.len() == b.len() => {
                    let names: HashMap<&str, u32> =
                        b.iter().map(|(n, i)| (n.as_str(), *i)).collect();
                    for (name, id) in a {
                        let Some(other) = names.get(name.as_str()) else {
                            return Ok(false);
                        };
                        pairs.push((*id, *other));
                    }
                }
                (Kind::Plain, Kind::Plain) if self.read(left) == self.read(right) => {}
                _ => return Ok(false),
            }
        }
        Ok(true)
    }
}

fn count(size: usize) -> Value {
    Value::Number(Number(Some(size as i128), size as f64))
}

fn absolute(index: i64, len: usize) -> Option<usize> {
    let index = if index < 0 { index + len as i64 } else { index };
    usize::try_from(index).ok().filter(|i| *i < len)
}

fn slice(start: Option<i64>, end: Option<i64>, step: i64, len: usize) -> Vec<usize> {
    let len = len as i64;
    let at = |i: i64| if i >= 0 { i } else { len + i };
    if step == 0 {
        return Vec::new();
    }
    let forward = step > 0;
    let start = at(start.unwrap_or(if forward { 0 } else { len - 1 }));
    let end = end.map_or(if forward { len } else { -1 }, at);
    let (mut i, stop) = if forward {
        (start.clamp(0, len), end.clamp(0, len))
    } else {
        (start.clamp(-1, len - 1), end.clamp(-1, len - 1))
    };
    let mut out = Vec::new();
    while if forward { i < stop } else { i > stop } {
        out.push(i as usize);
        i = i.saturating_add(step);
    }
    out
}

/// RFC 9485: here "." does not match the end of a line in any of its forms.
fn i_regexp(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let (mut escaped, mut class) = (false, false);
    for c in pattern.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            '.' if !class => {
                out.push_str("[^\\n\\r]");
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const STORE: &str = r#"{"store":{"book":[
        {"category":"reference","author":"Nigel Rees","title":"Sayings of the Century","price":8.95},
        {"category":"fiction","author":"Evelyn Waugh","title":"Sword of Honour","price":12.99},
        {"category":"fiction","author":"Herman Melville","title":"Moby Dick","isbn":"0-553-21311-3","price":8.990},
        {"category":"fiction","author":"J. R. R. Tolkien","title":"The Lord of the Rings","isbn":"0-395-19395-8","price":22.99}],
        "bicycle":{"color":"red","price":399}},"id":[9007199254740993,9007199254740992]}"#;

    fn run(text: &str, path: &str) -> Result<String> {
        let mut out = Out::new(1 << 20);
        filter(text, path, false, &mut out)?;
        Ok(out.finish().0)
    }

    #[test]
    fn bookstore() {
        for (path, found) in [
            ("$.store.bicycle.price", "399"),
            ("store.book[-1].isbn", "\"0-395-19395-8\""),
            ("$.store.missing", ""),
            ("$..price", "[8.95,12.99,8.990,22.99,399]"),
            ("$.store.book[?@.price < 10].price", "[8.95,8.990]"),
            (
                "$.store.book[?(@.isbn && @.price > 9)].title",
                "[\"The Lord of the Rings\"]",
            ),
            (
                "$.store.book[?!@.isbn].author",
                "[\"Nigel Rees\",\"Evelyn Waugh\"]",
            ),
            ("$.store.book[::-2]['price','x']", "[22.99,12.99]"),
            (
                "$.store.book[?search(@.author, 'R\\\\. ')].price",
                "[22.99]",
            ),
            (
                "$.store.book[?match(@.category, 'fic.*') && length(@.title) == 9].price",
                "[8.990]",
            ),
            ("$.store[?count(@.*) == 2].color", "[\"red\"]"),
            ("$.store.*.color", "[\"red\"]"),
            ("$.id[?@ == 9007199254740993]", "[9007199254740993]"),
            ("$.id[5,0]", "[9007199254740993]"),
            ("$.nothing.*", "[]"),
        ] {
            assert_eq!(run(STORE, path).unwrap(), found, "{path}");
        }
    }

    #[test]
    fn invalid_paths() {
        for path in [
            "$.",
            "$[",
            "$[01]",
            "$[-0]",
            "$['a]",
            "$[?@.a==]",
            "$[?@.*==1]",
            "$[?count(1)>1]",
            "$ .a.",
            "$[?length(@.a)]",
            "$[?'a']",
            "$.a b",
            "$[9007199254740992]",
            "$[?(@.a]",
            "$['\\x']",
            "$[?match(@.a)]",
        ] {
            let error = run("[]", path).unwrap_err();
            assert!(error.message.contains("JSONPath"), "{path}: {error}");
        }
        assert!(
            run("{", "$")
                .unwrap_err()
                .message
                .contains("not valid JSON")
        );
    }

    #[test]
    fn several_documents() {
        assert_eq!(
            run("{\"a\":1}\n{\"a\":[2]}\n", "$[*].a").unwrap(),
            "[1,[2]]"
        );
        assert_eq!(run("{\"a\":1,\"a\":2}", "$.a").unwrap(), "2");
    }
}
