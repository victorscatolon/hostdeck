//! `{{ _.name }}` and `{% tag %}` of Insomnia.
use crate::common::Notes;
use portopus_core::api::ApiNoteCode;

/// Converts what has an equivalent; the rest stays as it was, with a note.
pub(super) fn convert(text: &str, notes: &mut Notes) -> String {
    if !text.contains("{{") && !text.contains("{%") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let variable = rest.find("{{");
        let tag = rest.find("{%");
        let (at, close) = match (variable, tag) {
            (Some(v), Some(t)) if t < v => (t, "%}"),
            (Some(v), _) => (v, "}}"),
            (None, Some(t)) => (t, "%}"),
            (None, None) => break,
        };
        let Some(end) = rest[at + 2..].find(close).map(|e| at + 2 + e) else {
            break;
        };
        out.push_str(&rest[..at]);
        // `{{- x -}}` trims the spaces around.
        let inside = rest[at + 2..end].trim_matches('-').trim();
        let new = match close {
            "}}" => variable_path(inside).map(|p| format!("{{{{{p}}}}}")),
            _ => dynamic(inside).map(str::to_owned),
        };
        match new {
            Some(t) => out.push_str(&t),
            None => {
                let what = match close {
                    "}}" => "{{ }}".to_owned(),
                    // Only the name: the arguments may have a secret.
                    _ => format!("{{% {} %}}", inside.split(' ').next().unwrap_or_default()),
                };
                notes.lossy(ApiNoteCode::UnsupportedField, what);
                out.push_str(&rest[at..end + 2]);
            }
        }
        rest = &rest[end + 2..];
    }
    out.push_str(rest);
    out
}

/// `_.a.b`, `_['a-b'][0]` or `a.b` as `a.b`, `a-b.0`. `None` for an expression.
fn variable_path(text: &str) -> Option<String> {
    let mut rest = match text.strip_prefix('_') {
        Some(r) if r.starts_with(['.', '[']) => r.strip_prefix('.').unwrap_or(r),
        _ => text,
    };
    let mut parts: Vec<&str> = Vec::new();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('[') {
            let (inside, after) = r.split_once(']')?;
            let quoted = ["'", "\""]
                .iter()
                .find_map(|q| inside.strip_prefix(*q)?.strip_suffix(*q));
            let part = match quoted {
                Some(p) => p,
                None if !inside.is_empty() && inside.bytes().all(|b| b.is_ascii_digit()) => inside,
                None => return None,
            };
            parts.push(part);
            rest = after;
        } else {
            let end = rest.find(['.', '[']).unwrap_or(rest.len());
            parts.push(&rest[..end]);
            rest = &rest[end..];
        }
        rest = rest.strip_prefix('.').unwrap_or(rest);
    }
    let valid = |p: &&str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '$' | ' ' | '.'))
            && p.trim() == *p
    };
    // `a b` outside quotes, or `a | upper`.
    if parts.is_empty() || !parts.iter().all(valid) || (!text.contains('[') && text.contains(' ')) {
        return None;
    }
    Some(parts.join("."))
}

/// Tags that a dynamic variable replaces.
fn dynamic(tag: &str) -> Option<&'static str> {
    let clean = tag.replace(['"', '\'', ','], " ");
    let words: Vec<&str> = clean.split_whitespace().collect();
    Some(match words.as_slice() {
        ["uuid"] | ["uuid", "v4"] => "{{$guid}}",
        ["now"] | ["now", "iso-8601"] => "{{$isoTimestamp}}",
        ["now", "unix"] => "{{$timestamp}}",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates() {
        for (from, to, notes) in [
            ("{{ _.base_url }}/x", "{{base_url}}/x", 0),
            ("{{_.a.b}}{{ c }}", "{{a.b}}{{c}}", 0),
            (
                "{{ _['api-key'] }} {{ _.list[0].id }}",
                "{{api-key}} {{list.0.id}}",
                0,
            ),
            ("{{ _.name | upper }}", "{{ _.name | upper }}", 1),
            ("{{ 'a' }} {{ _.a + _.b }}", "{{ 'a' }} {{ _.a + _.b }}", 1),
            (
                "{% uuid 'v4' %}-{% now 'unix', '' %}",
                "{{$guid}}-{{$timestamp}}",
                0,
            ),
            (
                "{% response 'body', 'req_1', 'x' %}",
                "{% response 'body', 'req_1', 'x' %}",
                1,
            ),
            ("{{ open", "{{ open", 0),
            ("no {} templates", "no {} templates", 0),
        ] {
            let mut n = Notes::default();
            assert_eq!(convert(from, &mut n), to);
            let list = n.into_list();
            assert_eq!(list.len(), notes, "{from}: {list:?}");
            assert!(list.iter().all(|n| !n.detail.contains("req_1")));
        }
    }
}
