//! `.env` files. There is no standard: this follows what the common libraries agree on, without
//! replacing `${OTHER}` in the values.
use crate::credential::CredentialDraft;
use crate::{Draft, Item, read_text};
use hostdeck_core::import::ImportPassword;
use hostdeck_core::model::{Credential, CredentialKind};
use hostdeck_core::{Error, Result, Secret};
use std::path::Path;
use zeroize::Zeroizing;

/// Code of the entries that cannot be read, translated by the UI.
const UNCLOSED: &str = "unclosedQuotes";

pub fn load(path: &Path) -> Result<Vec<Item>> {
    let bytes = read_text(path)?;
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return Err(Error::invalid("the file must be saved as UTF-8"));
    }
    // An old encoding is usually only in the comments, so it does not reject the file.
    let text = Zeroizing::new(String::from_utf8_lossy(&bytes).replace("\r\n", "\n"));
    Ok(parse(text.trim_start_matches('\u{FEFF}')))
}

fn parse(text: &str) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let (line, next) = rest.split_once('\n').unwrap_or((rest, ""));
        let Some((name, raw)) = assignment(line) else {
            rest = next;
            continue;
        };
        // From the value on, with the lines below, because quotes may span them.
        let from = &rest[line.len() - raw.trim_start().len()..];
        let (value, after) = match quoted(from) {
            Quoted::No => (Some(Secret::new(unquoted(raw))), next),
            Quoted::Closed(value, after) => (Some(value), after),
            // Only this line is lost.
            Quoted::Unclosed => (None, next),
        };
        rest = after;
        // The last one wins, even if it is empty.
        items.retain(|i| i.name != name);
        let draft = match value {
            Some(v) if v.is_empty() => continue,
            Some(v) if !v.expose().contains('\u{FFFD}') => {
                Draft::Credential(Box::new(CredentialDraft {
                    credential: Credential {
                        name: name.to_owned(),
                        kind: kind(name),
                        ..Credential::default()
                    },
                    value: Some(v),
                    ..CredentialDraft::default()
                }))
            }
            Some(_) => Draft::Unsupported {
                kind: "notUtf8".into(),
                target: String::new(),
            },
            None => Draft::Unsupported {
                kind: UNCLOSED.into(),
                target: String::new(),
            },
        };
        items.push(Item {
            id: name.to_owned(),
            name: name.to_owned(),
            folder: Vec::new(),
            jumps: Vec::new(),
            password: ImportPassword::Saved,
            ignored: Vec::new(),
            draft,
        });
    }
    items
}

/// Name and raw text after the `=`. Anything else, such as a comment, is not a variable.
fn assignment(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split_once('=')?;
    let name = name.trim();
    let name = match name.strip_prefix("export") {
        Some(rest) if rest.starts_with([' ', '\t']) => rest.trim_start(),
        _ => name,
    };
    let mut chars = name.chars();
    let first = chars.next()?;
    let valid = (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    valid.then_some((name, value))
}

/// `#` only starts a comment after a space: passwords have it in the middle.
fn unquoted(raw: &str) -> &str {
    let comment = raw
        .char_indices()
        .find(|&(i, c)| c == '#' && raw[..i].ends_with([' ', '\t']))
        .map_or(raw.len(), |(i, _)| i);
    raw[..comment].trim()
}

enum Quoted<'a> {
    No,
    /// Value and the lines after it.
    Closed(Secret, &'a str),
    /// No closing quote, or something other than a comment after it.
    Unclosed,
}

fn quoted(text: &str) -> Quoted<'_> {
    let Some(quote) = text
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))
    else {
        return Quoted::No;
    };
    let body = &text[1..];
    let mut value = Zeroizing::new(String::new());
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        if c == quote {
            let (tail, after) = body[i + 1..]
                .split_once('\n')
                .unwrap_or((&body[i + 1..], ""));
            let tail = tail.trim();
            return if tail.is_empty() || tail.starts_with('#') {
                Quoted::Closed(Secret::new(value.as_str()), after)
            } else {
                Quoted::Unclosed
            };
        }
        if c != '\\' || quote != '"' {
            value.push(c);
            continue;
        }
        match chars.next() {
            Some((_, 'n')) => value.push('\n'),
            Some((_, 'r')) => value.push('\r'),
            Some((_, 't')) => value.push('\t'),
            Some((_, c @ ('"' | '\\' | '$' | '`'))) => value.push(c),
            Some((_, other)) => {
                value.push('\\');
                value.push(other);
            }
            None => break,
        }
    }
    Quoted::Unclosed
}

/// Best guess from the usual names; the user can change it later.
fn kind(name: &str) -> CredentialKind {
    let name = name.to_ascii_uppercase();
    let has = |parts: &[&str]| parts.iter().any(|p| name.contains(p));
    if has(&["PRIVATE_KEY"]) {
        CredentialKind::PrivateKey
    } else if has(&["TOKEN"]) {
        CredentialKind::Token
    } else if has(&["API_KEY", "APIKEY", "ACCESS_KEY", "SECRET_KEY"]) {
        CredentialKind::ApiKey
    } else if has(&["PASSWORD", "PASSWD"]) || name.ends_with("_PASS") || name.ends_with("_PWD") {
        CredentialKind::Password
    } else {
        CredentialKind::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Name and value; `None` for the unreadable ones.
    fn read(text: &str) -> Vec<(String, Option<String>)> {
        let value = |i: &Item| match &i.draft {
            Draft::Credential(c) => c.value.as_ref().map(|v| v.expose().to_owned()),
            _ => None,
        };
        parse(text)
            .iter()
            .map(|i| (i.name.clone(), value(i)))
            .collect()
    }

    fn ok(name: &str, value: &str) -> (String, Option<String>) {
        (name.into(), Some(value.into()))
    }

    #[test]
    fn values() {
        let text = r##"
# comment with A=1
PLAIN=abc
export TOKEN = spaced value  # inline
HASH=pa#ss
EMPTY=
QUOTED_EMPTY=""
ONLY_COMMENT= # nothing
SINGLE='a\n${X} # "b"' # comment
DOUBLE="a\tb\"c\\ \$HOME \d"
BACK=`it's "ok"`
URL=postgres://u:p@h/db?x=1&y=2
REF=${PLAIN}/x
DUP=first
DUP=last
GONE=x
GONE=
"##;
        assert_eq!(
            read(text),
            [
                ok("PLAIN", "abc"),
                ok("TOKEN", "spaced value"),
                ok("HASH", "pa#ss"),
                ok("SINGLE", "a\\n${X} # \"b\""),
                ok("DOUBLE", "a\tb\"c\\ $HOME \\d"),
                ok("BACK", "it's \"ok\""),
                ok("URL", "postgres://u:p@h/db?x=1&y=2"),
                ok("REF", "${PLAIN}/x"),
                ok("DUP", "last"),
            ]
        );
    }

    #[test]
    fn multi_line() {
        let text = "KEY=\"-----BEGIN-----\nabc=\n-----END-----\"\nNEXT='1\n2'\nLAST=3";
        assert_eq!(
            read(text),
            [
                ok("KEY", "-----BEGIN-----\nabc=\n-----END-----"),
                ok("NEXT", "1\n2"),
                ok("LAST", "3")
            ]
        );
    }

    #[test]
    fn malformed_lines_lose_only_themselves() {
        let text =
            "no equals\n=x\n1A=x\nA B=x\nçã=x\nBAD=\"open\nNEXT=ok\nOTHER='it\nLAST='z'\nEND=\"x\\";
        assert_eq!(
            read(text),
            [
                ("BAD".into(), None),
                ok("NEXT", "ok"),
                ("OTHER".into(), None),
                ok("LAST", "z"),
                ("END".into(), None),
            ]
        );
    }

    #[test]
    fn kinds() {
        use CredentialKind as K;
        for (name, want) in [
            ("GITHUB_TOKEN", K::Token),
            ("STRIPE_API_KEY", K::ApiKey),
            ("DB_PASSWORD", K::Password),
            ("db_pass", K::Password),
            ("APP_PRIVATE_KEY", K::PrivateKey),
            ("PORT", K::Other),
        ] {
            assert_eq!(kind(name), want, "{name}");
        }
    }
}
