//! Fills the variables of a snippet. Plain values go in as typed; secrets are quoted for the place
//! where they land, so that a `$` or a quote in a token is never read by the shell.
use crate::{Error, Result, Secret};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Posix,
    PowerShell,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

/// Shorter values would hide ordinary text.
const MASK_MIN: usize = 4;

#[derive(Debug)]
pub struct Filled {
    pub text: Secret,
    secrets: Vec<Secret>,
}

impl Filled {
    /// Hides the secrets that a command printed.
    pub fn mask(&self, mut output: String) -> String {
        // The longest first: one value may contain another.
        for s in &self.secrets {
            let value = s.expose().trim();
            if value.len() >= MASK_MIN && output.contains(value) {
                output = output.replace(value, "***");
            }
        }
        output
    }
}

pub fn fill(
    body: &str,
    values: &BTreeMap<String, String>,
    secrets: &BTreeMap<String, Secret>,
    shell: Shell,
) -> Filled {
    let longest = secrets.values().map(|s| s.expose().len()).max();
    let slots = body.matches("{{").count();
    // Enough for the worst quoting, so that growing does not leave copies behind.
    let mut out = Zeroizing::new(String::with_capacity(
        body.len()
            + values.values().map(String::len).sum::<usize>() * slots
            + (longest.unwrap_or(0) * 5 + 4) * slots,
    ));
    let mut scan = Scanner::new(shell);
    let mut rest = body;
    while let Some(at) = rest.find("{{") {
        let (before, from) = rest.split_at(at);
        scan.feed(before);
        out.push_str(before);
        let Some((name, len)) = variable(from) else {
            scan.feed("{");
            out.push('{');
            rest = &from[1..];
            continue;
        };
        if let Some(secret) = secrets.get(name) {
            quote(&mut out, secret.expose(), scan.quote, shell);
            scan.escaped = false;
            scan.word = true;
        } else {
            let text = values.get(name).map_or(&from[..len], String::as_str);
            scan.feed(text);
            out.push_str(text);
        }
        rest = &from[len..];
    }
    out.push_str(rest);
    let mut used: Vec<Secret> = secrets.values().cloned().collect();
    used.sort_by_key(|s| std::cmp::Reverse(s.expose().len()));
    Filled {
        text: Secret::new(std::mem::take(&mut *out)),
        secrets: used,
    }
}

/// Name and length of the `{{name}}` or `{{name:default}}` at the start of `s`. Same rule as
/// `src/lib/snippet.ts`.
fn variable(s: &str) -> Option<(&str, usize)> {
    let inner = s.strip_prefix("{{")?;
    let end = inner.find('}')?;
    if !inner[end..].starts_with("}}") {
        return None;
    }
    let inside = &inner[..end];
    let name = inside.split_once(':').map_or(inside, |(n, _)| n).trim();
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-');
    valid.then_some((name, end + 4))
}

/// Follows the quotes of the script. Heredocs and `$(...)` inside quotes are not understood.
struct Scanner {
    shell: Shell,
    quote: Quote,
    escaped: bool,
    comment: bool,
    /// In the middle of a word, where `#` does not start a comment.
    word: bool,
}

impl Scanner {
    fn new(shell: Shell) -> Self {
        Self {
            shell,
            quote: Quote::None,
            escaped: false,
            comment: false,
            word: false,
        }
    }

    fn feed(&mut self, text: &str) {
        let escape = match self.shell {
            Shell::Posix => '\\',
            Shell::PowerShell => '`',
        };
        for c in text.chars() {
            if self.comment {
                self.comment = c != '\n';
                continue;
            }
            if self.escaped {
                self.escaped = false;
                self.word = true;
                continue;
            }
            match (self.quote, c) {
                (Quote::None | Quote::Double, c) if c == escape => self.escaped = true,
                (Quote::None, '\'') => self.quote = Quote::Single,
                (Quote::None, '"') => self.quote = Quote::Double,
                (Quote::Single, '\'') | (Quote::Double, '"') => self.quote = Quote::None,
                (Quote::None, '#') if !self.word => self.comment = true,
                _ => {}
            }
            self.word = !(c.is_whitespace() || matches!(c, ';' | '&' | '|' | '('));
        }
    }
}

fn quote(out: &mut String, value: &str, place: Quote, shell: Shell) {
    match (shell, place) {
        (Shell::Posix, _) => {
            // Inside double quotes it closes them, because `!` cannot be escaped there.
            let around = match place {
                Quote::None => "'",
                Quote::Single => "",
                Quote::Double => "\"'",
            };
            out.push_str(around);
            for c in value.chars() {
                match c {
                    '\'' => out.push_str(r"'\''"),
                    c => out.push(c),
                }
            }
            out.extend(around.chars().rev());
        }
        (Shell::PowerShell, Quote::Double) => {
            for c in value.chars() {
                if matches!(c, '`' | '$' | '"' | '\u{201c}' | '\u{201d}' | '\u{201e}') {
                    out.push('`');
                }
                out.push(c);
            }
        }
        (Shell::PowerShell, _) => {
            let around = if place == Quote::None { "'" } else { "" };
            out.push_str(around);
            for c in value.chars() {
                // PowerShell also takes the curly ones as quotes.
                if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
                    out.push(c);
                }
                out.push(c);
            }
            out.push_str(around);
        }
    }
}

/// Bytes a terminal sends when pasting. Without bracketed paste each line would run on its own, so
/// several lines are refused unless the user asked to run them.
pub fn paste(text: &Secret, bracketed: bool, submit: bool) -> Result<Secret> {
    let text = text.expose().trim_end_matches(['\r', '\n']);
    if !bracketed && !submit && text.contains(['\r', '\n']) {
        return Err(Error::invalid(
            "this program would run each line of the pasted text",
        ));
    }
    let mut out = Zeroizing::new(String::with_capacity(text.len() + 16));
    if bracketed {
        out.push_str("\x1b[200~");
    }
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => out.push('\r'),
            // Could end the paste early or act as a key.
            '\x1b' => {}
            c => out.push(c),
        }
    }
    if bracketed {
        out.push_str("\x1b[201~");
    }
    if submit {
        out.push('\r');
    }
    Ok(Secret::new(std::mem::take(&mut *out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(body: &str, secret: &str, shell: Shell) -> String {
        let values = BTreeMap::from([("host".to_owned(), "a b".to_owned())]);
        let secrets = BTreeMap::from([("KEY".to_owned(), Secret::new(secret))]);
        fill(body, &values, &secrets, shell)
            .text
            .expose()
            .to_owned()
    }

    #[test]
    fn posix_quotes_for_the_place() {
        let f = |body| run(body, "a'$b!", Shell::Posix);
        assert_eq!(f("x {{KEY}}"), r"x 'a'\''$b!'");
        assert_eq!(f("x '{{ KEY }}'"), r"x 'a'\''$b!'");
        assert_eq!(f("x \"T {{KEY:d}}\""), r#"x "T "'a'\''$b!'"""#);
        assert_eq!(f(r"it\'s {{KEY}}"), r"it\'s 'a'\''$b!'");
        assert_eq!(f("# don't\nx {{KEY}}"), "# don't\nx 'a'\\''$b!'");
        assert_eq!(f("a#'{{KEY}}'"), r"a#'a'\''$b!'");
    }

    #[test]
    fn powershell_quotes_for_the_place() {
        let f = |body| run(body, "a'$b\"", Shell::PowerShell);
        assert_eq!(f("x {{KEY}}"), "x 'a''$b\"'");
        assert_eq!(f("x '{{KEY}}'"), "x 'a''$b\"'");
        assert_eq!(f("x \"{{KEY}}\""), "x \"a'`$b`\"\"");
    }

    #[test]
    fn plain_values_and_unknown_variables() {
        assert_eq!(
            run("{{host}} {{none:1}} {{a b}} {{{host}} {{", "", Shell::Posix),
            "a b {{none:1}} {{a b}} {a b {{"
        );
        // A secret that looks like a variable is not expanded again.
        assert_eq!(run("{{KEY}}", "{{host}}", Shell::Posix), "'{{host}}'");
    }

    #[test]
    fn output_is_masked() {
        let secrets = BTreeMap::from([
            ("a".to_owned(), Secret::new("token")),
            ("b".to_owned(), Secret::new("token-long")),
            ("c".to_owned(), Secret::new("x")),
        ]);
        let filled = fill("", &BTreeMap::new(), &secrets, Shell::Posix);
        assert_eq!(filled.mask("token-long token x".into()), "*** *** x");
    }

    #[test]
    fn pasting() {
        let f = |text: &str, bracketed, submit| {
            paste(&Secret::new(text), bracketed, submit).map(|s| s.expose().to_owned())
        };
        assert_eq!(f("abc\n", false, false).unwrap(), "abc");
        assert!(f("a\nb", false, false).is_err());
        assert_eq!(f("a\r\nb", false, true).unwrap(), "a\rb\r");
        assert_eq!(
            f("a\n\x1b[201~b", true, true).unwrap(),
            "\x1b[200~a\r[201~b\x1b[201~\r"
        );
    }
}
