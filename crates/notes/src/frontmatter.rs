//! Properties at the top of the note: a tolerant subset of YAML, read-only.
use saphyr_parser::{Event, Parser, ScalarStyle, ScanError, Tag};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

/// Above it, the text is not read as YAML at all.
const MAX_BYTES: usize = 1024 * 1024;
/// Also keeps recursion over a [`Value`] (clone, drop, compare) far from the end of the stack.
const MAX_DEPTH: usize = 64;
/// Values created, counting again what each alias copies.
const MAX_COST: usize = 200_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    /// Dates stay as text; whoever uses them decides.
    Text(String),
    List(Vec<Value>),
    Map(BTreeMap<String, Value>),
}

impl Value {
    /// `key: [[Note]]` without quotes is a list inside a list for YAML. Gives back `[[Note]]`.
    pub fn unquoted_link(&self) -> Option<String> {
        let Value::List(outer) = self else {
            return None;
        };
        let [Value::List(inner)] = outer.as_slice() else {
            return None;
        };
        let parts: Option<Vec<_>> = inner.iter().map(Value::scalar_text).collect();
        let text = parts?.join(", ");
        (!text.is_empty()).then(|| format!("[[{text}]]"))
    }

    fn scalar_text(&self) -> Option<String> {
        match self {
            Value::Bool(b) => Some(b.to_string()),
            Value::Number(n) => Some(n.to_string()),
            Value::Text(t) => Some(t.clone()),
            Value::Null | Value::List(_) | Value::Map(_) => None,
        }
    }
}

/// Parses a YAML document (also used for `.base` files and embedded base blocks). An empty one is
/// `Null`, and only the first of several is read. The error has the position, never the text.
pub fn yaml(text: &str) -> Result<Value, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.len() > MAX_BYTES {
        return Err("the YAML is too large".into());
    }
    // The parser has internal `unwrap`s, and the text may be hostile.
    std::panic::catch_unwind(|| build(text)).unwrap_or_else(|_| Err("invalid YAML".into()))
}

/// Splits `---` properties from the text: the YAML and the byte offset where the text begins.
pub fn split(body: &str) -> (Option<&str>, usize) {
    let bom = if body.starts_with('\u{feff}') { 3 } else { 0 };
    let mut lines = body[bom..].split_inclusive('\n');
    let Some(first) = lines.next().filter(|l| l.trim_end() == "---") else {
        return (None, 0);
    };
    let start = bom + first.len();
    let mut at = start;
    for line in lines {
        let next = at + line.len();
        if matches!(line.trim_end(), "---" | "...") {
            return (Some(&body[start..at]), next);
        }
        at = next;
    }
    (None, 0)
}

enum Items {
    List(Vec<Value>),
    Map(BTreeMap<String, Value>, Option<String>),
}

struct Frame {
    items: Items,
    anchor: usize,
    /// Cost when it was opened, to know how much is inside.
    cost: usize,
    /// Levels of the deepest child.
    depth: usize,
}

struct Anchored {
    value: Value,
    cost: usize,
    depth: usize,
}

fn build(text: &str) -> Result<Value, String> {
    let mut parser = Parser::new_from_str(text);
    let mut stack: Vec<Frame> = Vec::new();
    let mut anchors: HashMap<usize, Anchored> = HashMap::new();
    let mut cost = 0usize;
    while let Some(event) = parser.next_event() {
        let (event, _) = event.map_err(|e| position(&e))?;
        let (value, anchor, inside, depth) = match event {
            Event::SequenceStart(anchor, _) | Event::MappingStart(anchor, _) => {
                if stack.len() >= MAX_DEPTH {
                    return Err("the YAML is nested too deeply".into());
                }
                let items = if matches!(event, Event::SequenceStart(..)) {
                    Items::List(Vec::new())
                } else {
                    Items::Map(BTreeMap::new(), None)
                };
                stack.push(Frame {
                    items,
                    anchor,
                    cost,
                    depth: 0,
                });
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let Some(frame) = stack.pop() else {
                    return Err("invalid YAML".into());
                };
                let value = match frame.items {
                    Items::List(list) => Value::List(list),
                    Items::Map(map, _) => Value::Map(map),
                };
                (
                    value,
                    frame.anchor,
                    (cost - frame.cost).saturating_add(1),
                    frame.depth + 1,
                )
            }
            Event::Scalar(text, style, anchor, tag) => {
                let size = 1 + text.len() / 64;
                (scalar(text, style, tag.as_deref()), anchor, size, 0)
            }
            Event::Alias(id) => {
                // The anchor of a value still open would contain itself.
                let Some(found) = anchors.get(&id) else {
                    return Err("invalid alias in the YAML".into());
                };
                if stack.len() + found.depth > MAX_DEPTH {
                    return Err("the YAML is nested too deeply".into());
                }
                cost = cost.saturating_add(found.cost);
                check(cost)?;
                (found.value.clone(), 0, 0, found.depth)
            }
            Event::DocumentEnd | Event::StreamEnd => break,
            Event::Nothing | Event::StreamStart | Event::DocumentStart(_) => continue,
        };
        // What is inside a collection was already counted.
        cost += if depth == 0 {
            inside
        } else {
            usize::from(inside > 0)
        };
        check(cost)?;
        if anchor != 0 {
            cost = cost.saturating_add(inside);
            check(cost)?;
            let copy = Anchored {
                value: value.clone(),
                cost: inside,
                depth,
            };
            anchors.insert(anchor, copy);
        }
        let Some(parent) = stack.last_mut() else {
            return Ok(value);
        };
        parent.depth = parent.depth.max(depth);
        match &mut parent.items {
            Items::List(list) => list.push(value),
            Items::Map(map, key) => match key.take() {
                None => *key = Some(key_text(&value)),
                // The last of the repeated keys wins.
                Some(name) => {
                    map.insert(name, value);
                }
            },
        }
    }
    Ok(Value::Null)
}

fn check(cost: usize) -> Result<(), String> {
    if cost > MAX_COST {
        return Err("the YAML has too many values".into());
    }
    Ok(())
}

/// The parser's own message may quote the text.
fn position(e: &ScanError) -> String {
    let at = e.marker();
    format!(
        "invalid YAML at line {}, column {}",
        at.line(),
        at.col() + 1
    )
}

fn key_text(value: &Value) -> String {
    value
        .scalar_text()
        .or_else(|| value.unquoted_link())
        .unwrap_or_else(|| match value {
            Value::Null => "null".into(),
            _ => "?".into(),
        })
}

fn scalar(text: Cow<'_, str>, style: ScalarStyle, tag: Option<&Tag>) -> Value {
    let quoted = !matches!(style, ScalarStyle::Plain);
    if quoted || tag.is_some_and(|t| t.is_yaml_core_schema() && t.suffix == "str") {
        return Value::Text(text.into_owned());
    }
    match text.as_ref() {
        "" | "~" | "null" | "Null" | "NULL" => Value::Null,
        "true" | "True" | "TRUE" => Value::Bool(true),
        "false" | "False" | "FALSE" => Value::Bool(false),
        t => match number(t) {
            Some(n) => Value::Number(n),
            None => Value::Text(text.into_owned()),
        },
    }
}

/// Numbers of the YAML 1.2 core schema.
fn number(text: &str) -> Option<f64> {
    let radix = |digits: &str, radix| u64::from_str_radix(digits, radix).ok().map(|n| n as f64);
    if let Some(hex) = text.strip_prefix("0x") {
        return hex
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
            .then(|| radix(hex, 16))?;
    }
    if let Some(octal) = text.strip_prefix("0o") {
        return octal
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| radix(octal, 8))?;
    }
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    if matches!(unsigned, ".inf" | ".Inf" | ".INF") {
        let sign = if text.starts_with('-') { -1.0 } else { 1.0 };
        return Some(sign * f64::INFINITY);
    }
    if matches!(text, ".nan" | ".NaN" | ".NAN") {
        return Some(f64::NAN);
    }
    // Rust also reads `inf` and `nan`, which are text here.
    let digits = unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.');
    let valid = unsigned
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'));
    (digits && valid).then(|| text.parse().ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Value {
        Value::Text(t.into())
    }
    fn get(yaml_text: &str, key: &str) -> Value {
        match yaml(yaml_text) {
            Ok(Value::Map(map)) => map.get(key).cloned().unwrap_or(Value::Null),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn splits_the_block() {
        assert_eq!(split("---\na: 1\n---\ntext"), (Some("a: 1\n"), 13));
        assert_eq!(split("---\r\na: 1\r\n---\r\ntext"), (Some("a: 1\r\n"), 16));
        assert_eq!(split("\u{feff}---\na: 1\n...\nx"), (Some("a: 1\n"), 16));
        assert_eq!(split("---\n---"), (Some(""), 7));
        assert_eq!(split("---  \na: 1\n--- \n"), (Some("a: 1\n"), 16));
    }

    #[test]
    fn no_block() {
        for body in [
            "",
            "text",
            "---",
            "---\na: 1\n",
            "\n---\na: 1\n---\n",
            " ---\na: 1\n---\n",
            "----\na: 1\n---\n",
            "---\na: 1\n ---\n",
        ] {
            assert_eq!(split(body), (None, 0), "{body:?}");
        }
    }

    #[test]
    fn scalars() {
        let doc = "date: 2024-05-01\ntime: 2024-05-01T10:00:00\nn: 42\nf: -1.5e2\nhex: 0x1F\n\
                   oct: 0o17\nb: true\nno: no\nnil: ~\nempty:\nquoted: \"1\"\ntag: !!str 5\n\
                   ip: 1.2.3.4\ninf: inf\nplus: 1+1\nversion: 1.0\nunder: 1_000";
        assert_eq!(get(doc, "date"), text("2024-05-01"));
        assert_eq!(get(doc, "time"), text("2024-05-01T10:00:00"));
        assert_eq!(get(doc, "n"), Value::Number(42.0));
        assert_eq!(get(doc, "f"), Value::Number(-150.0));
        assert_eq!(get(doc, "hex"), Value::Number(31.0));
        assert_eq!(get(doc, "oct"), Value::Number(15.0));
        assert_eq!(get(doc, "b"), Value::Bool(true));
        assert_eq!(get(doc, "no"), text("no"));
        assert_eq!(get(doc, "nil"), Value::Null);
        assert_eq!(get(doc, "empty"), Value::Null);
        assert_eq!(get(doc, "quoted"), text("1"));
        assert_eq!(get(doc, "tag"), text("5"));
        assert_eq!(get(doc, "ip"), text("1.2.3.4"));
        assert_eq!(get(doc, "inf"), text("inf"));
        assert_eq!(get(doc, "plus"), text("1+1"));
        assert_eq!(get(doc, "version"), Value::Number(1.0));
        assert_eq!(get(doc, "under"), text("1_000"));
    }

    #[test]
    fn collections_and_repeated_keys() {
        let doc = "a: 1\na: 2\nlist:\n- x\n- [y, 3]\nmap: {k: v}\n5: five\n";
        assert_eq!(get(doc, "a"), Value::Number(2.0));
        assert_eq!(
            get(doc, "list"),
            Value::List(vec![
                text("x"),
                Value::List(vec![text("y"), Value::Number(3.0)])
            ])
        );
        assert_eq!(
            get(doc, "map"),
            Value::Map(BTreeMap::from([("k".into(), text("v"))]))
        );
        assert_eq!(get(doc, "5"), text("five"));
        assert_eq!(get("a: |\n  one\n  two\n", "a"), text("one\ntwo\n"));
        assert_eq!(get("\u{feff}a: 1\r\nb: x\r\n", "b"), text("x"));
        assert_eq!(yaml(""), Ok(Value::Null));
        assert_eq!(yaml("# comment"), Ok(Value::Null));
    }

    #[test]
    fn unquoted_links() {
        let link = |doc: &str| get(doc, "a").unquoted_link();
        assert_eq!(link("a: [[Note]]").as_deref(), Some("[[Note]]"));
        assert_eq!(
            link("a: [[Dir/Note#h|x]]").as_deref(),
            Some("[[Dir/Note#h|x]]")
        );
        assert_eq!(link("a: [[One, two]]").as_deref(), Some("[[One, two]]"));
        assert_eq!(link("a: [[2024]]").as_deref(), Some("[[2024]]"));
        for doc in ["a: [x]", "a: [[x], [y]]", "a: [[]]", "a: x", "a: [[[x]]]"] {
            assert_eq!(link(doc), None, "{doc}");
        }
    }

    #[test]
    fn aliases() {
        assert_eq!(
            get("a: &x [1]\nb: *x\n", "b"),
            Value::List(vec![Value::Number(1.0)])
        );
        assert!(yaml("a: *missing\n").is_err());
        assert!(yaml("a: &x [*x]\n").is_err());
        let mut bomb = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
        for i in 1..20 {
            let refs = vec![format!("*a{}", i - 1); 10].join(", ");
            bomb.push_str(&format!("a{i}: &a{i} [{refs}]\n"));
        }
        assert!(yaml(&bomb).is_err());
        let mut deep = String::from("a0: &a0 [x]\n");
        for i in 1..200 {
            deep.push_str(&format!("a{i}: &a{i} [*a{}]\n", i - 1));
        }
        assert!(yaml(&deep).is_err());
    }

    #[test]
    fn hostile_input_is_refused_quickly() {
        let started = std::time::Instant::now();
        let blocks: String = (0..1000)
            .map(|i| format!("{}a:\n", " ".repeat(i)))
            .collect();
        for doc in [
            "[".repeat(500_000),
            "{a: ".repeat(200_000),
            "- ".repeat(400_000),
            "? ".repeat(400_000),
            blocks,
            "a".repeat(MAX_BYTES + 1),
            "- x\n".repeat(250_000),
        ] {
            assert!(yaml(&doc).is_err());
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }

    #[test]
    fn errors_have_the_position_but_not_the_text() {
        let error = yaml("ok: 1\nsecret: \"open\nother").unwrap_err();
        assert!(error.contains("line"), "{error}");
        assert!(
            !error.contains("secret") && !error.contains("open"),
            "{error}"
        );
    }

    #[test]
    fn odd_input_never_panics() {
        let pieces = [
            "a", ":", " ", "\n", "-", "[", "]", "{", "}", "&x", "*x", "!", "|", ">", "\"", "'",
            "#", "%", "\t", "?", ",", "---", "é", "\r\n", "  ", "\\",
        ];
        let mut seed = 1u64;
        for _ in 0..20_000 {
            let mut doc = String::new();
            for _ in 0..12 {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                doc.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
            }
            let _ = yaml(&doc);
            let _ = split(&doc);
        }
    }
}
