//! Data file of a run: a row per iteration, from CSV or JSON.
use hostdeck_core::{Error, Result};
use serde_json::{Map, Value};
use std::path::Path;

const MAX_FILE: u64 = 32 << 20;
const MAX_ROWS: usize = 100_000;

pub type Row = Map<String, Value>;

pub fn read(path: &Path) -> Result<Vec<Row>> {
    if std::fs::metadata(path)?.len() > MAX_FILE {
        return Err(Error::invalid("the data file is too large").with_detail("tooLarge"));
    }
    let bytes = std::fs::read(path)?;
    let text =
        String::from_utf8(bytes).map_err(|_| Error::invalid("the data file is not UTF-8 text"))?;
    parse(&text)
}

pub fn parse(text: &str) -> Result<Vec<Row>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let rows = match text.trim_start().chars().next() {
        Some('[' | '{') => json(text)?,
        _ => csv(text)?,
    };
    if rows.is_empty() {
        return Err(Error::invalid("the data file has no rows"));
    }
    if rows.len() > MAX_ROWS {
        return Err(Error::invalid("the data file has too many rows"));
    }
    Ok(rows)
}

fn json(text: &str) -> Result<Vec<Row>> {
    let value: Value = serde_json::from_str(text).map_err(|e| {
        Error::invalid(format!(
            "the data file is not valid JSON at {}:{}",
            e.line(),
            e.column()
        ))
    })?;
    let list = match value {
        Value::Array(list) => list,
        one => vec![one],
    };
    list.into_iter()
        .map(|row| match row {
            Value::Object(map) => Ok(map),
            _ => Err(Error::invalid(
                "each item of the data file has to be an object",
            )),
        })
        .collect()
}

/// As in Postman, a number or a boolean without quotes keeps its type. One that would change when
/// written again, such as "007" or a very long one, stays as text.
fn typed(text: &str) -> Value {
    match text {
        "true" => return true.into(),
        "false" => return false.into(),
        _ => {}
    }
    if text.starts_with(|c: char| c.is_ascii_digit() || c == '-')
        && text.len() <= 15
        && let Ok(number) = serde_json::from_str::<serde_json::Number>(text)
    {
        let written = number.to_string();
        if written == text {
            return number.into();
        }
    }
    text.into()
}

fn csv(text: &str) -> Result<Vec<Row>> {
    let mut lines = records(text)?.into_iter();
    let Some(names) = lines.next() else {
        return Ok(Vec::new());
    };
    let names: Vec<String> = names
        .into_iter()
        .map(|(n, _)| n.trim().to_owned())
        .collect();
    Ok(lines
        .take(MAX_ROWS + 1)
        .map(|line| {
            let mut line = line.into_iter();
            names
                .iter()
                .map(|name| {
                    let value = match line.next() {
                        Some((text, true)) => text.into(),
                        Some((text, false)) => typed(text.trim()),
                        None => "".into(),
                    };
                    (name.clone(), value)
                })
                .filter(|(name, _)| !name.is_empty())
                .collect()
        })
        .collect())
}

/// Fields, and whether each one had quotes. Blank lines are left out.
fn records(text: &str) -> Result<Vec<Vec<(String, bool)>>> {
    let mut out = Vec::new();
    let mut line: Vec<(String, bool)> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let mut inside = false;
    loop {
        let c = chars.next();
        if inside {
            match c {
                Some('"') if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                Some('"') => inside = false,
                Some(c) => field.push(c),
                None => {
                    return Err(Error::invalid(
                        "the data file has a quote that does not end",
                    ));
                }
            }
            continue;
        }
        match c {
            Some('"') if field.trim().is_empty() && !quoted => {
                field.clear();
                inside = true;
                quoted = true;
            }
            Some(',') => {
                line.push((std::mem::take(&mut field), std::mem::take(&mut quoted)));
            }
            Some('\r') if chars.peek() == Some(&'\n') => {}
            Some('\n') | None => {
                line.push((std::mem::take(&mut field), std::mem::take(&mut quoted)));
                let blank = matches!(line.as_slice(), [(text, false)] if text.trim().is_empty());
                let line = std::mem::take(&mut line);
                if !blank {
                    out.push(line);
                }
                if c.is_none() {
                    return Ok(out);
                }
            }
            // Spaces after the closing quote.
            Some(c) if quoted && c.is_whitespace() => {}
            Some(c) => field.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows(text: &str) -> Value {
        Value::Array(
            parse(text)
                .unwrap()
                .into_iter()
                .map(Value::Object)
                .collect(),
        )
    }

    #[test]
    fn csv_keeps_quotes_types_and_lines() {
        assert_eq!(
            rows(
                "\u{feff}id, name,note\r\n1,\"Ana, \"\"A\"\"\",\"two\nlines\" \r\n\r\n007,true,\"5\"\n-1.5,12345678901234567890\n"
            ),
            json!([
                {"id": 1, "name": "Ana, \"A\"", "note": "two\nlines"},
                {"id": "007", "name": true, "note": "5"},
                {"id": -1.5, "name": "12345678901234567890", "note": ""},
            ])
        );
        assert!(parse("a,b\n\"open").is_err());
        assert!(parse("a,b\n").is_err());
        assert!(parse("").is_err());
    }

    #[test]
    fn json_is_a_list_of_objects() {
        assert_eq!(
            rows(r#"[{"a": 1}, {"a": {"b": 2}}]"#),
            json!([{"a": 1}, {"a": {"b": 2}}])
        );
        assert_eq!(rows(r#"{"a": 1}"#), json!([{"a": 1}]));
        assert!(parse("[1]").is_err());
        assert!(parse("[{").is_err());
        assert!(parse("[]").is_err());
    }
}
