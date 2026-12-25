//! Names of files made from names of records, as Postman makes them.
use std::collections::HashSet;

const MAX: usize = 64;

/// Valid on every system: no separators or control characters, no names Windows reserves.
pub fn safe(name: &str) -> String {
    let mut out = String::new();
    let mut last_replaced = false;
    for c in name.trim().chars().take(MAX) {
        let bad = c.is_control()
            || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            // They would show a name different from the real one.
            || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        if !bad {
            out.push(c);
        } else if !last_replaced {
            out.push('-');
        }
        last_replaced = bad;
    }
    // Windows drops them, and a leading dot hides the folder.
    if out.ends_with(['.', ' ']) {
        out.pop();
        out.push('-');
    }
    if out.starts_with('.') {
        out.replace_range(..1, "-");
    }
    if out.is_empty() {
        return "Untitled".into();
    }
    let stem = out.split('.').next().unwrap_or_default().trim_end();
    let numbered = |prefix: &str| {
        stem.get(..3)
            .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
            && stem.chars().count() == 4
            && stem.ends_with(|c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
    };
    let reserved = ["con", "prn", "aux", "nul", "conin$", "conout$"]
        .iter()
        .any(|r| stem.eq_ignore_ascii_case(r));
    if reserved || numbered("com") || numbered("lpt") {
        out.insert(0, '-');
    }
    out
}

/// Names already used in a folder. Windows and macOS do not tell upper from lower case.
#[derive(Debug, Clone, Default)]
pub struct Names(HashSet<String>);

impl Names {
    pub fn taken(&mut self, name: &str) {
        self.0.insert(fold(name));
    }

    pub fn unique(&mut self, name: &str) -> String {
        let base = safe(name);
        let mut out = base.clone();
        let mut n = 1;
        while !self.0.insert(fold(&out)) {
            out = format!("{base}-{n}");
            n += 1;
        }
        out
    }
}

fn fold(name: &str) -> String {
    name.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_valid_everywhere() {
        for (name, expected) in [
            ("List orders", "List orders"),
            ("https://x/y", "https-x-y"),
            ("a.", "a-"),
            ("..", "--"),
            ("../../etc", "-.-..-etc"),
            (".resources", "-resources"),
            ("", "Untitled"),
            ("  ", "Untitled"),
            ("CON", "-CON"),
            ("nul.txt", "-nul.txt"),
            ("com1", "-com1"),
            ("COM10", "COM10"),
            ("Console", "Console"),
            ("ação 🚀 {{x}}", "ação 🚀 {{x}}"),
            ("a\nb\0c", "a-b-c"),
        ] {
            assert_eq!(safe(name), expected, "{name:?}");
        }
        assert_eq!(safe(&"é".repeat(200)).chars().count(), 64);
    }

    #[test]
    fn unique_without_looking_at_case() {
        let mut names = Names::default();
        assert_eq!(names.unique("Login"), "Login");
        assert_eq!(names.unique("login"), "login-1");
        assert_eq!(names.unique("LOGIN"), "LOGIN-2");
        assert_eq!(names.unique("login-1"), "login-1-1");
    }
}
