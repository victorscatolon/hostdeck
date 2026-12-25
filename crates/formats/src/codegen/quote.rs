//! Literals of each language. Every value goes through one of these: what is in a request must
//! never become code.
use std::fmt::Write;

/// Characters that do not show, or that make the text look like something else.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{fff9}'..='\u{ffff}')
}

/// Between `"`, with the escapes that all of these languages have. `special` are the characters that
/// also take a backslash, and `other` writes the ones that do not show.
fn double(text: &str, special: &[char], other: impl Fn(&mut String, char)) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if special.contains(&c) => out.extend(['\\', c]),
            c if hidden(c) => other(&mut out, c),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `\u0000`
fn four(out: &mut String, c: char) {
    let _ = write!(out, "\\u{:04x}", c as u32);
}
/// `\u{0}`
fn braces(out: &mut String, c: char) {
    let _ = write!(out, "\\u{{{:x}}}", c as u32);
}

pub fn javascript(text: &str) -> String {
    double(text, &[], four)
}
pub fn python(text: &str) -> String {
    double(text, &[], four)
}
pub fn go(text: &str) -> String {
    double(text, &[], four)
}
pub fn csharp(text: &str) -> String {
    double(text, &[], four)
}
pub fn rust(text: &str) -> String {
    double(text, &[], braces)
}
pub fn swift(text: &str) -> String {
    double(text, &[], braces)
}
pub fn kotlin(text: &str) -> String {
    double(text, &['$'], four)
}
pub fn dart(text: &str) -> String {
    double(text, &['$'], braces)
}
pub fn php(text: &str) -> String {
    double(text, &['$'], braces)
}
pub fn ruby(text: &str) -> String {
    double(text, &['#'], braces)
}
/// `\u000a` would be a line break before the text is even split into words: octal is not.
pub fn java(text: &str) -> String {
    double(text, &[], |out, c| {
        if (c as u32) < 0x80 {
            let _ = write!(out, "\\{:03o}", c as u32);
        } else {
            four(out, c);
        }
    })
}

/// Of sh, bash and zsh.
pub fn posix(text: &str) -> String {
    let plain = |c: char| {
        c.is_ascii_alphanumeric()
            || matches!(c, '-' | '_' | '.' | '/' | ':' | '@' | '%' | '+' | ',')
    };
    if !text.is_empty() && text.chars().all(plain) {
        return text.to_owned();
    }
    if text.chars().any(|c| c.is_control() && c != '\n') {
        // In a terminal, a pasted tab or carriage return is a key.
        let mut out = String::from("$'");
        for c in text.chars() {
            match c {
                '\'' | '\\' => out.extend(['\\', c]),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '!' => out.push_str("\\x21"),
                c if c.is_ascii_control() => {
                    let _ = write!(out, "\\x{:02x}", c as u32);
                }
                c => out.push(c),
            }
        }
        out.push('\'');
        return out;
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Windows PowerShell also takes the curved quotes as the end of the text.
pub fn powershell(text: &str) -> String {
    let mut out = String::from("'");
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// Two rules at once: how a Windows program splits its command line and, over it, what the Command
/// Prompt gives a meaning to. Made for pasting in the window: in a `.bat` file, `%` is another story.
pub fn cmd(text: &str) -> String {
    let plain =
        |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':' | '@' | '+');
    if !text.is_empty() && text.chars().all(plain) {
        return text.to_owned();
    }
    let mut arg = String::from("\"");
    let mut slashes = 0;
    for c in text.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                // Those before a quote count double, and one more keeps the quote.
                arg.push_str(&"\\".repeat(slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        arg.push(c);
    }
    arg.push_str(&"\\".repeat(slashes));
    arg.push('"');
    let mut out = String::new();
    for c in arg.replace("\r\n", "\n").chars() {
        match c {
            // The mark, the end of the line and the line break itself.
            '\n' => out.push_str("^\n\n"),
            c if c.is_ascii_alphanumeric() || " -_.,:/=@+~;'".contains(c) || !c.is_ascii() => {
                out.push(c);
            }
            c => out.extend(['^', c]),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_each_language_gives_a_meaning_to() {
        assert_eq!(
            javascript("a\"\\\n\u{2028}\u{0}é🚀"),
            r#""a\"\\\n\u2028\u0000é🚀""#
        );
        assert_eq!(rust("\r\u{202e}"), r#""\r\u{202e}""#);
        assert_eq!(java("\u{1}\\u000a\u{85}"), r#""\001\\u000a\u0085""#);
        assert_eq!(kotlin("${x}$y"), r#""\${x}\$y""#);
        assert_eq!(dart("$x"), r#""\$x""#);
        assert_eq!(php("{$x}"), r#""{\$x}""#);
        assert_eq!(ruby("#{x} #@y"), r##""\#{x} \#@y""##);
        assert_eq!(swift("\\(x)"), r#""\\(x)""#);
        assert_eq!(posix("it's $(x) `y`"), r"'it'\''s $(x) `y`'");
        assert_eq!(posix("it's\t\\!\r\n\u{1b}1"), r"$'it\'s\t\\\x21\r\n\x1b1'");
        assert_eq!(posix(""), "''");
        assert_eq!(posix("application/json"), "application/json");
        assert_eq!(powershell("it's $x ’"), "'it''s $x ’’'");
        assert_eq!(cmd("a\"b&%PATH%"), "^\"a^\\^\"b^&^%PATH^%^\"");
        assert_eq!(cmd("a b\\"), "^\"a b^\\^\\^\"");
        assert_eq!(cmd("a\nb"), "^\"a^\n\nb^\"");
    }
}
