//! Lexer and parser of the expressions in filters, formulas and summaries.
use regex::{Regex, RegexBuilder};
use std::rc::Rc;

const MAX_SOURCE: usize = 20_000;
/// Levels of the tree. The evaluation is recursive.
pub const MAX_DEPTH: usize = 128;
const MAX_REGEXES: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Debug)]
pub enum Expr {
    Null,
    Bool(bool),
    Number(f64),
    Text(Rc<str>),
    Regex(Rc<Pattern>),
    List(Vec<Expr>),
    Object(Vec<(String, Expr)>),
    Name(String),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    Method(Box<Expr>, String, Vec<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
}

#[derive(Debug)]
pub struct Pattern {
    pub regex: Regex,
    pub source: String,
    pub global: bool,
    /// How expensive each byte of text is, from the size of the compiled program.
    pub weight: u64,
}

pub const FUNCTIONS: &[&str] = &[
    "escapeHTML",
    "date",
    "duration",
    "file",
    "html",
    "if",
    "image",
    "icon",
    "link",
    "list",
    "max",
    "min",
    "now",
    "number",
    "today",
    "random",
];

pub const METHODS: &[&str] = &[
    "isTruthy",
    "isType",
    "toString",
    "isEmpty",
    "date",
    "format",
    "time",
    "relative",
    "contains",
    "containsAll",
    "containsAny",
    "endsWith",
    "lower",
    "upper",
    "replace",
    "repeat",
    "reverse",
    "slice",
    "split",
    "startsWith",
    "title",
    "trim",
    "abs",
    "ceil",
    "floor",
    "round",
    "toFixed",
    "filter",
    "flat",
    "join",
    "map",
    "reduce",
    "sort",
    "unique",
    "mean",
    "average",
    "median",
    "stddev",
    "sum",
    "min",
    "max",
    "asFile",
    "linksTo",
    "asLink",
    "hasLink",
    "hasProperty",
    "hasTag",
    "inFolder",
    "keys",
    "values",
    "matches",
];

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Regex(String, String),
    Name(String),
    Symbol(&'static str),
}

const SYMBOLS: [&str; 28] = [
    "===", "!==", "||", "&&", "==", "!=", "<=", ">=", "<", ">", "+", "-", "*", "/", "%", "!", "(",
    ")", "[", "]", "{", "}", ",", ".", ":", "?", "=", ";",
];

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn lex(source: &str) -> Result<Vec<Token>, String> {
    let mut tokens: Vec<Token> = Vec::new();
    let mut rest = source;
    loop {
        rest = rest.trim_start();
        let Some(c) = rest.chars().next() else {
            return Ok(tokens);
        };
        let after_dot = rest[c.len_utf8()..].starts_with(|c: char| c.is_ascii_digit());
        if c.is_ascii_digit() || c == '.' && after_dot {
            let (number, tail) = lex_number(rest)?;
            tokens.push(Token::Number(number));
            rest = tail;
        } else if is_name(c) {
            let end = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
            tokens.push(Token::Name(rest[..end].to_owned()));
            rest = &rest[end..];
        } else if c == '"' || c == '\'' {
            let (text, tail) = lex_text(rest, c)?;
            tokens.push(Token::Text(text));
            rest = tail;
        } else if c == '/' && !ends_value(tokens.last()) {
            let (pattern, flags, tail) = lex_regex(rest)?;
            tokens.push(Token::Regex(pattern, flags));
            rest = tail;
        } else if let Some(symbol) = SYMBOLS.iter().find(|s| rest.starts_with(**s)) {
            tokens.push(Token::Symbol(match *symbol {
                "===" => "==",
                "!==" => "!=",
                other => other,
            }));
            rest = &rest[symbol.len()..];
        } else {
            return Err(format!("unexpected character `{c}`"));
        }
    }
}

/// After a value, `/` divides; anywhere else it opens a regular expression.
fn ends_value(last: Option<&Token>) -> bool {
    match last {
        None => false,
        Some(Token::Symbol(s)) => matches!(*s, ")" | "]" | "}"),
        Some(_) => true,
    }
}

fn lex_number(text: &str) -> Result<(f64, &str), String> {
    let bytes = text.as_bytes();
    let digits = |mut i: usize| {
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let mut end = digits(0);
    // In `1.round()` the dot is a method call.
    if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
        end = digits(end + 1);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent > end + 1 + sign {
            end = exponent;
        }
    }
    if text[end..].starts_with(is_name) {
        return Err(format!("invalid number near `{}`", &text[..end]));
    }
    let number = text[..end].parse();
    Ok((number.map_err(|_| "invalid number")?, &text[end..]))
}

fn lex_text(text: &str, quote: char) -> Result<(String, &str), String> {
    let mut out = String::new();
    let mut chars = text.char_indices().skip(1);
    while let Some((i, c)) = chars.next() {
        if c == quote {
            return Ok((out, &text[i + 1..]));
        }
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some((at, escaped)) = chars.next() else {
            break;
        };
        out.push(match escaped {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'u' => {
                let code = text
                    .get(at + 1..at + 5)
                    .ok_or("invalid escape in the text")?;
                let code =
                    u32::from_str_radix(code, 16).map_err(|_| "invalid escape in the text")?;
                chars.nth(3);
                char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER)
            }
            other => other,
        });
    }
    Err("the text has no closing quote".into())
}

fn lex_regex(text: &str) -> Result<(String, String, &str), String> {
    let mut class = false;
    let mut escaped = false;
    for (i, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            '/' if !class => {
                let rest = &text[i + 1..];
                let end = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
                let (flags, tail) = rest.split_at(end);
                return Ok((text[1..i].to_owned(), flags.to_owned(), tail));
            }
            _ => {}
        }
    }
    Err("the regular expression has no closing `/`".into())
}

impl Pattern {
    fn new(source: &str, flags: &str) -> Result<Self, String> {
        if let Some(flag) = flags.chars().find(|c| !"gimsuy".contains(*c)) {
            return Err(format!("unknown regular expression flag `{flag}`"));
        }
        let translated = translate(source);
        // Matching takes time proportional to the text times the program.
        for (weight, limit) in [(1, 16 << 10), (4, 64 << 10), (16, 256 << 10)] {
            let built = RegexBuilder::new(&translated)
                .case_insensitive(flags.contains('i'))
                .multi_line(flags.contains('m'))
                .dot_matches_new_line(flags.contains('s'))
                .size_limit(limit)
                .dfa_size_limit(1 << 20)
                .nest_limit(50)
                .build();
            match built {
                Ok(regex) => {
                    return Ok(Self {
                        regex,
                        source: source.to_owned(),
                        global: flags.contains('g'),
                        weight,
                    });
                }
                Err(regex::Error::CompiledTooBig(_)) => {}
                Err(_) => {
                    return Err(format!(
                        "invalid or unsupported regular expression `/{source}/`"
                    ));
                }
            }
        }
        Err("the regular expression is too large".into())
    }
}

/// From the syntax of JavaScript to that of the `regex` crate, where it differs: `\d`, `\w` and
/// `\b` are ASCII, and inside a class `[`, `&`, `~` and `--` are plain characters.
fn translate(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut class = false;
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('d') => out.push_str(if class { "0-9" } else { "[0-9]" }),
                Some('w') if class => out.push_str("0-9A-Za-z_"),
                Some('w') => out.push_str("[0-9A-Za-z_]"),
                Some('D') if !class => out.push_str("[^0-9]"),
                Some('W') if !class => out.push_str("[^0-9A-Za-z_]"),
                Some('b') if !class => out.push_str("(?-u:\\b)"),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            },
            '[' if !class => {
                class = true;
                out.push('[');
                if chars.next_if_eq(&'^').is_some() {
                    out.push('^');
                }
            }
            ']' if class => {
                class = false;
                out.push(']');
            }
            '[' | '&' | '~' => {
                if class {
                    out.push('\\');
                }
                out.push(c);
            }
            '-' if class && chars.peek() == Some(&'-') => out.push_str("\\-"),
            _ => out.push(c),
        }
    }
    out
}

pub fn parse(source: &str) -> Result<Expr, String> {
    if source.len() > MAX_SOURCE {
        return Err("the expression is too long".into());
    }
    let mut parser = Parser {
        tokens: lex(source)?,
        at: 0,
        level: 0,
        regexes: 0,
    };
    let (expr, _) = parser.binary(0)?;
    match parser.tokens.get(parser.at) {
        None => Ok(expr),
        Some(token) => Err(unexpected(Some(token))),
    }
}

fn unexpected(token: Option<&Token>) -> String {
    match token {
        None => "the expression ends too early".into(),
        Some(Token::Symbol(s)) => format!("unexpected `{s}`"),
        Some(Token::Name(n)) => format!("unexpected `{n}`"),
        Some(Token::Number(n)) => format!("unexpected `{n}`"),
        Some(Token::Text(_)) => "unexpected text".into(),
        Some(Token::Regex(..)) => "unexpected regular expression".into(),
    }
}

/// An expression and the levels it has.
type Parsed = Result<(Expr, usize), String>;

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    level: usize,
    regexes: usize,
}

fn deeper(depth: usize) -> Result<usize, String> {
    if depth >= MAX_DEPTH {
        return Err("the expression is nested too deeply".into());
    }
    Ok(depth + 1)
}

impl Parser {
    fn eat(&mut self, symbol: &str) -> bool {
        let found = matches!(self.tokens.get(self.at), Some(Token::Symbol(s)) if *s == symbol);
        self.at += usize::from(found);
        found
    }
    fn expect(&mut self, symbol: &str) -> Result<(), String> {
        if self.eat(symbol) {
            return Ok(());
        }
        let found = self.tokens.get(self.at).map(|t| unexpected(Some(t)));
        Err(match found {
            Some(found) => format!("expected `{symbol}`, {found}"),
            None => format!("missing `{symbol}`"),
        })
    }
    fn operator(&self) -> Option<(Op, u8)> {
        let Some(Token::Symbol(symbol)) = self.tokens.get(self.at) else {
            return None;
        };
        Some(match *symbol {
            "||" => (Op::Or, 1),
            "&&" => (Op::And, 2),
            "==" => (Op::Eq, 3),
            "!=" => (Op::Ne, 3),
            "<" => (Op::Lt, 4),
            "<=" => (Op::Le, 4),
            ">" => (Op::Gt, 4),
            ">=" => (Op::Ge, 4),
            "+" => (Op::Add, 5),
            "-" => (Op::Sub, 5),
            "*" => (Op::Mul, 6),
            "/" => (Op::Div, 6),
            "%" => (Op::Rem, 6),
            _ => return None,
        })
    }

    fn binary(&mut self, min: u8) -> Parsed {
        self.level = deeper(self.level)?;
        let (mut left, mut depth) = self.unary()?;
        while let Some((op, power)) = self.operator().filter(|(_, power)| *power >= min) {
            self.at += 1;
            let (right, right_depth) = self.binary(power + 1)?;
            depth = deeper(depth.max(right_depth))?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        self.level -= 1;
        Ok((left, depth))
    }

    fn unary(&mut self) -> Parsed {
        let make: fn(Box<Expr>) -> Expr = if self.eat("!") {
            Expr::Not
        } else if self.eat("-") {
            Expr::Neg
        } else {
            return self.postfix();
        };
        self.level = deeper(self.level)?;
        let (inner, depth) = self.unary()?;
        self.level -= 1;
        Ok((make(Box::new(inner)), deeper(depth)?))
    }

    fn postfix(&mut self) -> Parsed {
        let (mut expr, mut depth) = self.primary()?;
        loop {
            if self.eat(".") {
                let Some(Token::Name(name)) = self.tokens.get(self.at).cloned() else {
                    return Err(unexpected(self.tokens.get(self.at)));
                };
                self.at += 1;
                if self.eat("(") {
                    if !METHODS.contains(&name.as_str()) {
                        return Err(format!("unknown function `{name}`"));
                    }
                    let (args, inner) = self.items(")")?;
                    depth = depth.max(inner);
                    expr = Expr::Method(Box::new(expr), name, args);
                } else {
                    expr = Expr::Member(Box::new(expr), name);
                }
            } else if self.eat("[") {
                let (index, inner) = self.binary(0)?;
                self.expect("]")?;
                depth = depth.max(inner);
                expr = Expr::Index(Box::new(expr), Box::new(index));
            } else {
                return Ok((expr, depth));
            }
            depth = deeper(depth)?;
        }
    }

    fn items(&mut self, close: &str) -> Result<(Vec<Expr>, usize), String> {
        let mut items = Vec::new();
        let mut depth = 0;
        while !self.eat(close) {
            if !items.is_empty() {
                self.expect(",")?;
                // A comma after the last one is accepted.
                if self.eat(close) {
                    break;
                }
            }
            let (item, inner) = self.binary(0)?;
            depth = depth.max(inner);
            items.push(item);
        }
        Ok((items, depth))
    }

    fn primary(&mut self) -> Parsed {
        let Some(token) = self.tokens.get(self.at).cloned() else {
            return Err(unexpected(None));
        };
        self.at += 1;
        let expr = match token {
            Token::Number(n) => Expr::Number(n),
            Token::Text(t) => Expr::Text(t.into()),
            Token::Regex(pattern, flags) => {
                self.regexes += 1;
                if self.regexes > MAX_REGEXES {
                    return Err("too many regular expressions".into());
                }
                Expr::Regex(Rc::new(Pattern::new(&pattern, &flags)?))
            }
            Token::Name(name) if self.eat("(") => {
                if !FUNCTIONS.contains(&name.as_str()) {
                    return Err(format!("unknown function `{name}`"));
                }
                let (args, depth) = self.items(")")?;
                return Ok((Expr::Call(name, args), deeper(depth)?));
            }
            Token::Name(name) => match name.as_str() {
                "true" => Expr::Bool(true),
                "false" => Expr::Bool(false),
                "null" | "undefined" => Expr::Null,
                _ => Expr::Name(name),
            },
            Token::Symbol("(") => {
                let inner = self.binary(0)?;
                self.expect(")")?;
                return Ok(inner);
            }
            Token::Symbol("[") => {
                let (items, depth) = self.items("]")?;
                return Ok((Expr::List(items), deeper(depth)?));
            }
            Token::Symbol("{") => return self.object(),
            Token::Symbol(_) => return Err(unexpected(Some(&token))),
        };
        Ok((expr, 1))
    }

    fn object(&mut self) -> Parsed {
        let mut fields = Vec::new();
        let mut depth = 0;
        while !self.eat("}") {
            if !fields.is_empty() {
                self.expect(",")?;
                if self.eat("}") {
                    break;
                }
            }
            let key = match self.tokens.get(self.at) {
                Some(Token::Name(key) | Token::Text(key)) => key.clone(),
                Some(Token::Number(key)) => key.to_string(),
                other => return Err(unexpected(other)),
            };
            self.at += 1;
            self.expect(":")?;
            let (value, inner) = self.binary(0)?;
            depth = depth.max(inner);
            fields.push((key, value));
        }
        Ok((Expr::Object(fields), deeper(depth)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With parentheses around each operation.
    fn show(expr: &Expr) -> String {
        let list = |items: &[Expr]| items.iter().map(show).collect::<Vec<_>>().join(" ");
        match expr {
            Expr::Name(n) => n.clone(),
            Expr::Number(n) => n.to_string(),
            Expr::Text(t) => format!("{t:?}"),
            Expr::Member(a, n) => format!("{}.{n}", show(a)),
            Expr::Index(a, i) => format!("{}[{}]", show(a), show(i)),
            Expr::Call(n, args) => format!("{n}({})", list(args)),
            Expr::Method(a, n, args) => format!("{}.{n}({})", show(a), list(args)),
            Expr::Not(a) => format!("(! {})", show(a)),
            Expr::Neg(a) => format!("(- {})", show(a)),
            Expr::Binary(op, a, b) => format!("({op:?} {} {})", show(a), show(b)),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn precedence() {
        for (source, expected) in [
            ("a || b && c", "(Or a (And b c))"),
            ("a - b - c", "(Sub (Sub a b) c)"),
            ("a + b * c == d", "(Eq (Add a (Mul b c)) d)"),
            ("(a + b) * c", "(Mul (Add a b) c)"),
            ("!a.b && -c > 1", "(And (! a.b) (Gt (- c) 1))"),
            ("a.b[0].lower()", "a.b[0].lower()"),
            ("if(a, 'x', \"y\")", "if(a \"x\" \"y\")"),
            ("1.round()", "1.round()"),
            ("a === 1.5e1", "(Eq a 15)"),
            ("a / b / c", "(Div (Div a b) c)"),
            ("preço != 1", "(Ne preço 1)"),
            (
                "[1,2,].map(value)",
                "List([Number(1.0), Number(2.0)]).map(value)",
            ),
        ] {
            assert_eq!(
                parse(source).map(|e| show(&e)).as_deref(),
                Ok(expected),
                "{source}"
            );
        }
    }

    #[test]
    fn strings_and_regexes() {
        assert_eq!(show(&parse(r#""a\"b\n\u00e9""#).unwrap()), "\"a\\\"b\\né\"");
        let Ok(Expr::Regex(r)) = parse(r"/a[/\w&&[]\/\d/gi") else {
            panic!();
        };
        assert!(r.global && r.regex.is_match("x A[/7") && !r.regex.is_match("a]/7"));
    }

    #[test]
    fn errors() {
        for source in [
            "",
            "a +",
            "(a",
            "a b",
            "a ? b : c",
            "a = 1",
            "\"open",
            "/open",
            "foo(1)",
            "a.foo()",
            "a.",
            "12abc",
            "@",
            "[1 2]",
            "{a 1}",
            "/(?=x)/",
            "/a/q",
            "\"\\u12\"",
            "\"\\uéé\"",
        ] {
            assert!(parse(source).is_err(), "{source}");
        }
        assert!(parse(&"x".repeat(30_000)).is_err());
        assert!(parse("/((a{500}){500}){500}/").is_err());
    }

    #[test]
    fn depth_is_limited() {
        for source in [
            "(".repeat(15_000),
            "!".repeat(15_000),
            "[".repeat(15_000),
            "-".repeat(15_000) + "1",
            vec!["1"; 5000].join("+"),
            format!("a{}", ".b".repeat(5000)),
        ] {
            assert!(parse(&source).is_err());
        }
        assert!(parse(&vec!["a"; 100].join(" || ")).is_ok());
    }
}
