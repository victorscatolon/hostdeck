//! What a log line says: level, error type and the part that repeats.
use portopus_core::observe::LogLevel;
use serde_json::Value;

/// Without ANSI sequences and control characters.
pub(super) fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if !c.is_control() || c == '\t' || c == '\n' {
                out.push(c);
            }
            continue;
        }
        match chars.next() {
            Some('[') => {
                // Parameters up to the letter of the command.
                while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            Some(' '..='/') => {
                chars.next();
            }
            _ => {}
        }
    }
    out
}

fn level_of(word: &str) -> Option<LogLevel> {
    Some(match word.to_ascii_lowercase().as_str() {
        "fatal" | "panic" | "critical" | "crit" | "emerg" | "emergency" => LogLevel::Fatal,
        "error" | "err" | "severe" => LogLevel::Error,
        "warn" | "warning" => LogLevel::Warn,
        "info" | "notice" | "information" => LogLevel::Info,
        "debug" => LogLevel::Debug,
        "trace" | "verbose" => LogLevel::Trace,
        _ => return None,
    })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Meaning {
    pub level: Option<LogLevel>,
    /// The message inside a structured line.
    pub message: Option<String>,
    pub trace_id: Option<String>,
}

pub(super) fn meaning(line: &str) -> Meaning {
    if line.starts_with('{')
        && let Ok(v) = serde_json::from_str::<Value>(line)
    {
        return structured(&v);
    }
    Meaning {
        level: written_level(line),
        ..Meaning::default()
    }
}

fn structured(v: &Value) -> Meaning {
    let text = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| v.get(k)?.as_str())
            .map(str::to_owned)
    };
    let number = v.get("level").and_then(Value::as_u64);
    let level = text(&[
        "level",
        "severity",
        "lvl",
        "log.level",
        "levelname",
        "@l",
        "Level",
    ])
    .and_then(|l| level_of(&l))
    // Pino and Bunyan.
    .or_else(|| {
        Some(match number? {
            60.. => LogLevel::Fatal,
            50.. => LogLevel::Error,
            40.. => LogLevel::Warn,
            30.. => LogLevel::Info,
            20.. => LogLevel::Debug,
            _ => LogLevel::Trace,
        })
    });
    Meaning {
        level,
        message: text(&["message", "msg", "@m", "Message"]),
        trace_id: text(&["trace_id", "traceId", "traceID", "trace.id"]),
    }
}

/// A word in capitals anywhere near the start, or in any case where only a level goes:
/// `[error]`, `level=error`, `error: ...`.
fn written_level(line: &str) -> Option<LogLevel> {
    if is_continuation(line) {
        return None;
    }
    let start: String = line.chars().take(200).collect();
    let mut from = 0;
    while let Some(at) = start[from..].find(|c: char| c.is_ascii_alphabetic()) {
        let begin = from + at;
        let rest = &start[begin..];
        let length = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(rest.len());
        let word = &rest[..length];
        let (before, after) = (&start[..begin], &rest[length..]);
        let marked = (before.ends_with('[') && after.starts_with(']'))
            || ["level=", "level=\"", "lvl=", "severity="]
                .iter()
                .any(|p| before.ends_with(p))
            || (before.is_empty() && after.starts_with(':'));
        if (marked || word.chars().all(|c| c.is_ascii_uppercase()))
            && let Some(level) = level_of(word)
        {
            return Some(level);
        }
        from = begin + length;
    }
    (exception(&start).is_some() || start.starts_with("Traceback (most recent"))
        .then_some(LogLevel::Error)
}

/// Line of a stack trace, part of the one above.
pub(super) fn is_continuation(line: &str) -> bool {
    line.starts_with([' ', '\t']) || line.starts_with("Caused by:") || line.starts_with("... ")
}

/// Name such as `java.lang.IllegalStateException` or `TypeError`, without the package.
pub(super) fn exception(text: &str) -> Option<&str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$')))
        .filter_map(|w| w.trim_matches('.').rsplit('.').next())
        .find(|w| {
            w.starts_with(|c: char| c.is_ascii_uppercase())
                && ["Exception", "Error"]
                    .iter()
                    .any(|end| w.ends_with(end) && w.len() > end.len())
        })
}

const UUID: usize = 36;

fn is_uuid(text: &[char]) -> bool {
    text.len() >= UUID
        && text[..UUID].iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// The message without what changes from one occurrence to the next: numbers, ids and dates.
pub(super) fn normalize(message: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        let digits = word.chars().filter(char::is_ascii_digit).count();
        let hex = word.len() >= 4 && word.chars().all(|c| c.is_ascii_hexdigit());
        if digits > 0 && (hex || digits * 2 >= word.len()) {
            out.push('#');
        } else {
            let mut number = false;
            for c in word.chars() {
                if !c.is_ascii_digit() {
                    out.push(c);
                } else if !number {
                    out.push('#');
                }
                number = c.is_ascii_digit();
            }
        }
        word.clear();
    };
    let first = message.lines().next().unwrap_or_default();
    let chars: Vec<char> = first.chars().take(400).collect();
    let mut at = 0;
    while let Some(c) = chars.get(at) {
        if word.is_empty() && is_uuid(&chars[at..]) {
            out.push('#');
            at += UUID;
            continue;
        }
        if c.is_ascii_alphanumeric() {
            word.push(*c);
        } else {
            flush(&mut word, &mut out);
            out.push(*c);
        }
        at += 1;
    }
    flush(&mut word, &mut out);
    // Dates, UUIDs and addresses.
    for pair in ["#-#", "#:#", "#.#", "#,#", "#/#", "# #"] {
        while out.contains(pair) {
            out = out.replace(pair, "#");
        }
    }
    let shown = out
        .trim_start_matches(['#', ' ', '[', ']', '-', ':', '|', '+'])
        .trim();
    let shown = if shown.is_empty() { out.trim() } else { shown };
    shown.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_removed() {
        assert_eq!(plain("\u{1b}[1;31mERROR\u{1b}[0m a\tb\r"), "ERROR a\tb");
        assert_eq!(
            plain("\u{1b}]0;title\u{7}x\u{1b}(By\u{1b}]8;;u\u{1b}\\z"),
            "xyz"
        );
        assert_eq!(plain("\u{1b}["), "");
    }

    #[test]
    fn levels() {
        let level = |l: &str| meaning(l).level;
        for error in [
            "2026-12-24 10:00:00.123 ERROR 1 --- [main] c.e.App : failed",
            "2026/12/24 10:00:00 [error] 29#29: *1 open() failed",
            "time=x level=error msg=\"boom\"",
            "error: could not connect",
            r#"{"level":"error","msg":"x"}"#,
            r#"{"level":50,"msg":"x"}"#,
            "java.lang.IllegalStateException: no",
            "2026-12-24 10:00:00 UTC [1] ERROR:  relation \"x\" does not exist",
        ] {
            assert_eq!(level(error), Some(LogLevel::Error), "{error}");
        }
        assert_eq!(
            level("INFO finished with ERROR count 0"),
            Some(LogLevel::Info)
        );
        assert_eq!(level("no error here"), None);
        assert_eq!(level("\tat com.example.SomeException.x(A.java:1)"), None);
        assert_eq!(level("panic: runtime error"), Some(LogLevel::Fatal));
        assert_eq!(level("olá, acentuação ERROR é aqui"), Some(LogLevel::Error));
    }

    #[test]
    fn the_same_error_has_the_same_text() {
        let line = |at: &str, order: &str, id: &str| {
            normalize(&format!("{at} ERROR order {order} of {id} failed"))
        };
        let a = line(
            "2026-12-24 10:00:00,123",
            "12",
            "9f8e7d6c-beef-2a22-cafe-abcdefabcdef",
        );
        let b = line(
            "2026-12-25T11:30:09.9Z",
            "9876",
            "00000000-aaaa-bbbb-9999-123456789012",
        );
        assert_eq!(a, "ERROR order # of # failed");
        assert_eq!(
            normalize("a 10.0.0.1:80 worker12 deadbeef00"),
            "a # worker#"
        );
        assert_eq!(normalize("123"), "#");
        assert_eq!(b, a);
        assert_eq!(
            exception("Caused: java.lang.IllegalStateException: x"),
            Some("IllegalStateException")
        );
        assert_eq!(exception("Error: x"), None);
    }
}
