//! Values of the expressions and what does not depend on the notes.
use super::date::{Date, Duration};
use super::expr::Pattern;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub enum Val {
    Null,
    Bool(bool),
    Number(f64),
    Text(Rc<str>),
    /// Without `#`. Equal to the text with or without it.
    Tag(Rc<str>),
    Date(Date),
    Duration(Duration),
    List(Rc<List>),
    Object(Rc<Object>),
    Link(Rc<Link>),
    Url(Rc<Url>),
    /// Position of the entry.
    File(usize),
    /// Properties of the entry, converted only when needed.
    Props(usize),
    Regex(Rc<Pattern>),
}

/// Values inside, with those of shared lists counted every time, and levels. Limiting both is what
/// keeps every later walk short, since a list can hold the same list many times.
#[derive(Debug, Clone, Copy, Default)]
pub struct Weight {
    pub size: usize,
    pub depth: usize,
}

const MAX_SIZE: usize = 250_000;
/// Above the depth of a property, so that one always fits.
const MAX_DEPTH: usize = 80;

#[derive(Debug)]
pub struct List {
    pub items: Vec<Val>,
    weight: Weight,
}

#[derive(Debug)]
pub struct Object {
    pub fields: BTreeMap<String, Val>,
    weight: Weight,
}

#[derive(Debug)]
pub struct Link {
    /// As written, with the subpath.
    pub target: String,
    pub display: Option<String>,
    /// Note where it is written, from where it is resolved.
    pub from: Option<usize>,
}

#[derive(Debug)]
pub struct Url {
    pub url: String,
    pub display: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    Message(String),
    /// Out of steps.
    Exhausted,
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Message(m) => m,
            Self::Exhausted => "the expression takes too long",
        })
    }
}

pub type Eval<T = Val> = Result<T, Fail>;

pub fn fail<T>(message: impl Into<String>) -> Eval<T> {
    Err(Fail::Message(message.into()))
}

fn weigh<'a>(values: impl Iterator<Item = &'a Val>) -> Eval<Weight> {
    let mut total = Weight { size: 1, depth: 0 };
    for value in values {
        let w = value.weight();
        total.size = total.size.saturating_add(w.size);
        total.depth = total.depth.max(w.depth);
    }
    total.depth += 1;
    if total.size > MAX_SIZE || total.depth > MAX_DEPTH {
        return fail("the list is too large");
    }
    Ok(total)
}

impl Val {
    pub fn text(text: &str) -> Self {
        Self::Text(text.into())
    }
    pub fn list(items: Vec<Self>) -> Eval {
        let weight = weigh(items.iter())?;
        Ok(Self::List(Rc::new(List { items, weight })))
    }
    pub fn object(fields: BTreeMap<String, Self>) -> Eval {
        let weight = weigh(fields.values())?;
        Ok(Self::Object(Rc::new(Object { fields, weight })))
    }
    pub fn weight(&self) -> Weight {
        let size = match self {
            Self::List(l) => return l.weight,
            Self::Object(o) => return o.weight,
            Self::Text(t) | Self::Tag(t) => t.len(),
            Self::Link(l) => l.target.len() + l.display.as_ref().map_or(0, String::len),
            Self::Url(u) => u.url.len() + u.display.as_ref().map_or(0, String::len),
            _ => 0,
        };
        Weight {
            size: 1 + size / 64,
            depth: 0,
        }
    }
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool(_) => "boolean",
            Self::Number(_) => "number",
            Self::Text(_) | Self::Tag(_) => "string",
            Self::Date(_) => "date",
            Self::Duration(_) => "duration",
            Self::List(_) => "list",
            Self::Object(_) | Self::Props(_) => "object",
            Self::Link(_) => "link",
            Self::Url(_) => "url",
            Self::File(_) => "file",
            Self::Regex(_) => "regexp",
        }
    }
    /// Text, tags and URLs, which share the functions of a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(t) | Self::Tag(t) => Some(t),
            Self::Url(u) => Some(&u.url),
            _ => None,
        }
    }
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            Self::Bool(b) => Some(f64::from(u8::from(*b))),
            Self::Duration(d) => Some(d.total_ms()),
            Self::Text(t) => parse_number(t),
            _ => None,
        }
    }
    pub fn as_duration(&self) -> Option<Duration> {
        match self {
            Self::Duration(d) => Some(*d),
            Self::Number(n) => Some(Duration::from_ms(*n)),
            Self::Text(t) => Duration::parse(t),
            _ => None,
        }
    }
    /// Has no value or nothing inside.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Null => true,
            Self::List(l) => l.items.is_empty(),
            Self::Object(o) => o.fields.is_empty(),
            other => other.as_str().is_some_and(str::is_empty),
        }
    }
    pub fn truthy(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Number(n) => *n != 0.0 && !n.is_nan(),
            other => !other.is_empty(),
        }
    }
}

pub fn parse_number(text: &str) -> Option<f64> {
    let text = text.trim();
    // `inf` and `nan` are numbers for Rust.
    let numeric = text
        .bytes()
        .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b));
    numeric.then(|| text.parse().ok())?
}

/// As JavaScript writes it.
pub fn number_text(n: f64) -> String {
    if n.is_nan() {
        "NaN".into()
    } else if n.is_infinite() {
        if n > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else if n == 0.0 {
        "0".into()
    } else if n.abs() >= 1e21 {
        format!("{n:e}").replace('e', "e+")
    } else if n.abs() < 1e-6 {
        format!("{n:e}")
    } else {
        n.to_string()
    }
}

/// Half goes up, as in JavaScript.
pub fn round(n: f64, digits: f64) -> f64 {
    let half_up = |n: f64| {
        let floor = n.floor();
        if n - floor >= 0.5 { floor + 1.0 } else { floor }
    };
    let digits = digits.trunc().clamp(-300.0, 300.0) as i32;
    if digits == 0 {
        return half_up(n);
    }
    let power = 10f64.powi(digits);
    let rounded = half_up(n * power) / power;
    if rounded.is_finite() { rounded } else { n }
}

pub fn to_fixed(n: f64, digits: f64) -> Eval<String> {
    if !(0.0..=100.0).contains(&digits) {
        return fail("the number of digits must be between 0 and 100");
    }
    if !n.is_finite() || n.abs() >= 1e21 {
        return Ok(number_text(n));
    }
    let digits = digits as usize;
    let mut abs = n.abs();
    // Rust rounds an exact half to even, JavaScript away from zero.
    let exact = format!("{abs:.*}", digits + 40);
    let tail = &exact[exact.len() - 40..];
    if tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0') {
        abs = abs.next_up();
    }
    let sign = if n < 0.0 { "-" } else { "" };
    Ok(format!("{sign}{abs:.digits$}"))
}

/// Target and alias of `[[target|alias]]`.
pub fn parse_wikilink(text: &str) -> Option<(&str, Option<&str>)> {
    let inner = text.trim().strip_prefix("[[")?.strip_suffix("]]")?;
    if inner.is_empty() || inner.contains("]]") || inner.contains('\n') {
        return None;
    }
    Some(match inner.split_once('|') {
        Some((target, alias)) => (target.trim(), Some(alias.trim())),
        None => (inner.trim(), None),
    })
}

pub fn is_url(text: &str) -> bool {
    let scheme = text
        .split_once("://")
        .map(|(scheme, rest)| (scheme, rest.is_empty()));
    scheme.is_some_and(|(s, empty)| {
        !empty
            && s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    }) && !text.contains(char::is_whitespace)
}

/// Accents of the Latin alphabet do not count in the order.
fn fold(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        'ý' | 'ÿ' => 'y',
        _ => c,
    }
}

/// Ignores case, and `item 9` comes before `item 10`.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a, b);
    loop {
        let (Some(c), Some(d)) = (x.chars().next(), y.chars().next()) else {
            return x.len().cmp(&y.len()).then_with(|| a.cmp(b));
        };
        if c.is_ascii_digit() && d.is_ascii_digit() {
            let run = |t: &str| t.bytes().take_while(u8::is_ascii_digit).count();
            let (m, n) = (x.split_at(run(x)), y.split_at(run(y)));
            let (p, q) = (m.0.trim_start_matches('0'), n.0.trim_start_matches('0'));
            let order = p.len().cmp(&q.len()).then_with(|| p.cmp(q));
            if order.is_ne() {
                return order;
            }
            (x, y) = (m.1, n.1);
        } else {
            let order = fold(c).cmp(&fold(d));
            if order.is_ne() {
                return order;
            }
            (x, y) = (&x[c.len_utf8()..], &y[d.len_utf8()..]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_text() {
        for (n, expected) in [
            (1.0, "1"),
            (0.1 + 0.2, "0.30000000000000004"),
            (-0.0, "0"),
            (1e21, "1e+21"),
            (1.5e-7, "1.5e-7"),
            (f64::NAN, "NaN"),
            (f64::NEG_INFINITY, "-Infinity"),
        ] {
            assert_eq!(number_text(n), expected);
        }
        assert_eq!(parse_number(" 1.5 "), Some(1.5));
        for bad in ["", "inf", "nan", "1,5", "1 2", "e"] {
            assert_eq!(parse_number(bad), None);
        }
    }

    #[test]
    fn rounding() {
        assert_eq!(round(2.5, 0.0), 3.0);
        assert_eq!(round(-2.5, 0.0), -2.0);
        assert_eq!(round(2.3333, 2.0), 2.33);
        assert_eq!(round(1234.0, -2.0), 1200.0);
        assert_eq!(round(0.49999999999999994, 0.0), 0.0);
        for (n, digits, expected) in [
            (2.5, 0.0, "3"),
            (1.005, 2.0, "1.00"),
            (0.125, 2.0, "0.13"),
            (-1.5, 0.0, "-2"),
            (9.87654, 2.0, "9.88"),
            (5.0, 2.0, "5.00"),
        ] {
            assert_eq!(to_fixed(n, digits).as_deref(), Ok(expected));
        }
        assert!(to_fixed(1.0, 101.0).is_err() && to_fixed(1.0, f64::NAN).is_err());
    }

    #[test]
    fn natural_order() {
        let mut names = ["item 10", "Item 9", "água", "azul", "item", "b", "item 09"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(
            names,
            ["água", "azul", "b", "item", "Item 9", "item 09", "item 10"]
        );
    }

    #[test]
    fn links_and_urls() {
        assert_eq!(parse_wikilink("[[a/b#c|d]]"), Some(("a/b#c", Some("d"))));
        assert_eq!(parse_wikilink("[[a]] and [[b]]"), None);
        assert_eq!(parse_wikilink("[[]]"), None);
        assert!(is_url("https://x.com/a") && is_url("portopus://host/1"));
        assert!(!is_url("see https://x.com") && !is_url("a b://c") && !is_url("https://"));
    }

    #[test]
    fn weight_counts_shared_lists() {
        let mut list = Val::list(vec![Val::Null; 10]).unwrap();
        let grown = (0..10).try_for_each(|_| {
            list = Val::list(vec![list.clone(); 10])?;
            Ok::<_, Fail>(())
        });
        assert!(grown.is_err());
    }
}
