//! Splits a command into arguments as each shell does.
use hostdeck_core::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    /// sh, bash, zsh.
    Posix,
    /// Command Prompt of Windows, with `^`.
    Cmd,
    /// PowerShell.
    Backtick,
}

#[derive(Debug, Default, PartialEq)]
pub struct Command {
    pub args: Vec<String>,
    /// Text of a here document.
    pub stdin: Option<String>,
}

const MAX_ARGS: usize = 10_000;

/// By what only one of them has: how a line goes on and how a quote is escaped.
pub fn guess(text: &str) -> Shell {
    let ends = |mark: char| {
        text.lines()
            .any(|l| l.trim_end_matches('\r').ends_with(mark) && l.trim_end().len() > 1)
    };
    if text.contains("^\"") || (ends('^') && !ends('\\')) {
        Shell::Cmd
    } else if (ends('`') && !ends('\\')) || text.contains("`\"") {
        Shell::Backtick
    } else {
        Shell::Posix
    }
}

/// The first command and what comes after it.
pub fn split(text: &str, shell: Shell) -> Result<(Command, &str)> {
    let mut reader = Reader {
        text,
        at: 0,
        command: Command::default(),
        word: None,
        here: Vec::new(),
    };
    match shell {
        Shell::Posix => reader.posix()?,
        Shell::Cmd => reader.cmd()?,
        Shell::Backtick => reader.powershell()?,
    }
    let rest = text.get(reader.at..).unwrap_or_default();
    Ok((reader.command, rest))
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
    command: Command,
    word: Option<String>,
    /// End marks of here documents still to be read, and whether tabs are removed.
    here: Vec<(String, bool)>,
}

fn unfinished() -> Error {
    Error::invalid("the command has a quote that is not closed")
}

impl Reader<'_> {
    fn rest(&self) -> &str {
        self.text.get(self.at..).unwrap_or_default()
    }
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }
    fn eat(&mut self, text: &str) -> bool {
        let found = self.rest().starts_with(text);
        if found {
            self.at += text.len();
        }
        found
    }
    fn line_break(&mut self) -> bool {
        self.eat("\r\n") || self.eat("\n")
    }
    fn push(&mut self, c: char) {
        self.word.get_or_insert_default().push(c);
    }
    fn push_str(&mut self, text: &str) {
        self.word.get_or_insert_default().push_str(text);
    }
    fn end_word(&mut self) -> Result<()> {
        if let Some(word) = self.word.take() {
            if self.command.args.len() >= MAX_ARGS {
                return Err(Error::invalid("the command has too many arguments"));
            }
            self.command.args.push(word);
        }
        Ok(())
    }

    /// Text copied from a page often loses the marks at the end of each line.
    fn goes_on(&self) -> bool {
        let next = self.rest().trim_start();
        next.starts_with('-') && !next.starts_with("---")
    }

    fn posix(&mut self) -> Result<()> {
        while let Some(c) = self.next() {
            match c {
                '\\' => {
                    if !self.line_break()
                        && let Some(c) = self.next()
                    {
                        self.push(c);
                    }
                }
                '\'' => {
                    let end = self.rest().find('\'').ok_or_else(unfinished)?;
                    let inside = self.rest()[..end].to_owned();
                    self.push_str(&inside);
                    self.at += end + 1;
                }
                '"' => self.double()?,
                '$' if self.eat("'") => self.ansi()?,
                '$' if self.eat("\"") => self.double()?,
                '$' => self.variable(),
                '\r' if self.peek() == Some('\n') => {}
                '\n' => {
                    self.end_word()?;
                    if !self.here.is_empty() {
                        self.documents();
                    }
                    if !self.goes_on() {
                        return Ok(());
                    }
                }
                c if c.is_whitespace() => self.end_word()?,
                '#' if self.word.is_none() => {
                    let end = self.rest().find('\n').unwrap_or(self.rest().len());
                    self.at += end;
                }
                // The address of a query, pasted without quotes, has `&`: it is only the end of the
                // command after a space.
                '&' if self.word.is_some()
                    && self.peek().is_some_and(|c| !c.is_whitespace() && c != '&') =>
                {
                    self.push(c);
                }
                ';' | '|' | '&' | '(' | ')' if c != '(' || self.word.is_none() => {
                    self.end_word()?;
                    self.last_line();
                    return Ok(());
                }
                '<' if self.word.is_none() && self.eat("<<") => {
                    self.word = None;
                    let text = self.lone_word()?;
                    self.command.stdin = Some(text + "\n");
                }
                '<' if self.word.is_none() && self.eat("<") => {
                    let tabs = self.eat("-");
                    let mark = self.lone_word()?;
                    self.here.push((mark, tabs));
                }
                '<' | '>' => {
                    // `2>` and `&>`: the number is not an argument.
                    if self
                        .word
                        .as_deref()
                        .is_some_and(|w| w == "2" || w == "1" || w == "&")
                    {
                        self.word = None;
                    }
                    self.end_word()?;
                    while self.eat(">") || self.eat("&") {}
                    self.lone_word()?;
                }
                c => self.push(c),
            }
        }
        self.end_word()
    }

    /// Here documents come after the end of the line, even when the command ends before it.
    fn last_line(&mut self) {
        if self.here.is_empty() {
            return;
        }
        if let Some(end) = self.rest().find('\n') {
            self.at += end + 1;
            self.documents();
        }
    }

    fn documents(&mut self) {
        for (mark, tabs) in std::mem::take(&mut self.here) {
            let mut text = String::new();
            while !self.rest().is_empty() {
                let end = self.rest().find('\n').map_or(self.rest().len(), |e| e + 1);
                let line = self.rest()[..end].to_owned();
                self.at += end;
                let line = if tabs {
                    line.trim_start_matches('\t')
                } else {
                    &line
                };
                if line.trim_end_matches(['\r', '\n']) == mark {
                    break;
                }
                text.push_str(line);
            }
            self.command.stdin = Some(text);
        }
    }

    /// The word after a redirection, which is not an argument.
    fn lone_word(&mut self) -> Result<String> {
        while self.peek().is_some_and(|c| c == ' ' || c == '\t') {
            self.next();
        }
        while let Some(c) = self.peek() {
            if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>') {
                break;
            }
            self.next();
            match c {
                '\'' => {
                    let end = self.rest().find('\'').ok_or_else(unfinished)?;
                    let inside = self.rest()[..end].to_owned();
                    self.push_str(&inside);
                    self.at += end + 1;
                }
                '"' => self.double()?,
                c => self.push(c),
            }
        }
        Ok(self.word.take().unwrap_or_default())
    }

    fn double(&mut self) -> Result<()> {
        self.push_str("");
        loop {
            match self.next().ok_or_else(unfinished)? {
                '"' => return Ok(()),
                '\\' => {
                    if self.line_break() {
                        continue;
                    }
                    match self.next().ok_or_else(unfinished)? {
                        c @ ('"' | '\\' | '$' | '`') => self.push(c),
                        c => {
                            self.push('\\');
                            self.push(c);
                        }
                    }
                }
                '$' => self.variable(),
                c => self.push(c),
            }
        }
    }

    /// `$NAME` and `${NAME}` become `{{NAME}}`: they are what the reader has to fill in.
    fn variable(&mut self) {
        let rest = self.rest();
        let braces = rest.starts_with('{');
        let name: String = rest[usize::from(braces)..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let length = name.len() + 2 * usize::from(braces);
        let closed = !braces || rest[1 + name.len()..].starts_with('}');
        if closed && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            self.at += length;
            self.push_str(&format!("{{{{{name}}}}}"));
        } else {
            self.push('$');
        }
    }

    /// `$'…'`, which browsers use for line breaks and other characters.
    fn ansi(&mut self) -> Result<()> {
        // Escapes in octal and hexadecimal are bytes, and several make a character.
        let mut bytes = Vec::new();
        loop {
            let c = self.next().ok_or_else(unfinished)?;
            if c == '\'' {
                break;
            }
            if c != '\\' {
                bytes.extend(c.encode_utf8(&mut [0; 4]).bytes());
                continue;
            }
            let simple = match self.next().ok_or_else(unfinished)? {
                'n' => b'\n',
                'r' => b'\r',
                't' => b'\t',
                'a' => 7,
                'b' => 8,
                'e' | 'E' => 27,
                'f' => 12,
                'v' => 11,
                'x' => self.digits(16, 2) as u8,
                c @ '0'..='7' => {
                    let first = c.to_digit(8).unwrap_or_default();
                    let more = self.digits_after(first, 8, 2);
                    more as u8
                }
                c @ ('u' | 'U') => {
                    let mut code = self.digits(16, if c == 'u' { 4 } else { 8 });
                    // Browsers write emojis as a pair of `\u`.
                    if (0xd800..0xdc00).contains(&code) && self.rest().starts_with("\\u") {
                        self.at += 2;
                        let low = self.digits(16, 4);
                        code =
                            0x10000 + ((code - 0xd800) << 10) + (low.wrapping_sub(0xdc00) & 0x3ff);
                    }
                    let c = char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER);
                    bytes.extend(c.encode_utf8(&mut [0; 4]).bytes());
                    continue;
                }
                c @ ('\\' | '\'' | '"' | '?') => c as u8,
                c => {
                    bytes.push(b'\\');
                    bytes.extend(c.encode_utf8(&mut [0; 4]).bytes());
                    continue;
                }
            };
            bytes.push(simple);
        }
        self.push_str(&String::from_utf8_lossy(&bytes));
        Ok(())
    }

    fn digits(&mut self, radix: u32, max: usize) -> u32 {
        self.digits_after(0, radix, max)
    }

    fn digits_after(&mut self, mut value: u32, radix: u32, max: usize) -> u32 {
        for _ in 0..max {
            let Some(digit) = self.peek().and_then(|c| c.to_digit(radix)) else {
                break;
            };
            self.next();
            value = value.wrapping_mul(radix).wrapping_add(digit);
        }
        value
    }

    /// First what the Command Prompt does with `^`, then how a program splits its command line.
    fn cmd(&mut self) -> Result<()> {
        let mut line = String::new();
        let mut quoted = false;
        while let Some(c) = self.next() {
            match c {
                '^' if !quoted => {
                    if self.line_break() {
                        // An empty line after the mark is a line break in the text.
                        if self.line_break() {
                            line.push('\n');
                        }
                    } else if let Some(c) = self.next() {
                        line.push(c);
                    }
                }
                '"' => {
                    quoted = !quoted;
                    line.push(c);
                }
                '\r' if self.peek() == Some('\n') => {}
                '\n' if quoted => line.push(c),
                '\n' if self.goes_on() => line.push(' '),
                '\n' => break,
                '&' | '|' if !quoted => break,
                '%' if self.peek() == Some('%') => {
                    self.next();
                    line.push('%');
                }
                c => line.push(c),
            }
        }
        self.program_arguments(&line)
    }

    fn program_arguments(&mut self, line: &str) -> Result<()> {
        // Chrome doubles every backslash, although the program only undoes it before a quote.
        let doubled = self.text.contains("^\"");
        let mut chars = line.chars().peekable();
        let mut quoted = false;
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    let mut count = 1;
                    while chars.next_if_eq(&'\\').is_some() {
                        count += 1;
                    }
                    if chars.peek() == Some(&'"') {
                        self.push_str(&"\\".repeat(count / 2));
                        if count % 2 == 1 {
                            chars.next();
                            self.push('"');
                        }
                    } else {
                        let count = if doubled { count.div_ceil(2) } else { count };
                        self.push_str(&"\\".repeat(count));
                    }
                }
                '"' if quoted && chars.peek() == Some(&'"') => {
                    chars.next();
                    self.push('"');
                }
                '"' => {
                    quoted = !quoted;
                    self.push_str("");
                }
                c if c.is_whitespace() && !quoted => self.end_word()?,
                c => self.push(c),
            }
        }
        if quoted {
            return Err(unfinished());
        }
        self.end_word()
    }

    fn powershell(&mut self) -> Result<()> {
        while let Some(c) = self.next() {
            match c {
                '`' => {
                    if !self.line_break() {
                        self.backtick();
                    }
                }
                '\'' => loop {
                    match self.next().ok_or_else(unfinished)? {
                        '\'' if !self.eat("'") => {
                            self.push_str("");
                            break;
                        }
                        c => self.push(c),
                    }
                },
                '"' => loop {
                    match self.next().ok_or_else(unfinished)? {
                        '"' if !self.eat("\"") => {
                            self.push_str("");
                            break;
                        }
                        '`' => self.backtick(),
                        '$' => self.variable(),
                        c => self.push(c),
                    }
                },
                '$' => self.variable(),
                '\r' if self.peek() == Some('\n') => {}
                '\n' if self.goes_on() => self.end_word()?,
                '\n' | ';' | '|' => break,
                c if c.is_whitespace() => self.end_word()?,
                c => self.push(c),
            }
        }
        self.end_word()?;
        // Windows PowerShell needs `\"` for the program to see a quote.
        for arg in &mut self.command.args {
            if arg.contains("\\\"") {
                *arg = arg.replace("\\\"", "\"");
            }
        }
        Ok(())
    }

    fn backtick(&mut self) {
        match self.next() {
            Some('n') => self.push('\n'),
            Some('r') => self.push('\r'),
            Some('t') => self.push('\t'),
            Some('0') => self.push('\0'),
            Some(c) => self.push(c),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        split(text, guess(text)).unwrap().0.args
    }

    #[test]
    fn posix() {
        assert_eq!(
            args(r#"curl 'a b' "c\"d\n" e\ f ''"#),
            ["curl", "a b", "c\"d\\n", "e f", ""]
        );
        assert_eq!(args("curl \\\n  -d 'it'\\''s'"), ["curl", "-d", "it's"]);
        assert_eq!(args("curl \\\r\n  x"), ["curl", "x"]);
        assert_eq!(
            args(r"curl $'a\nb\u0021\x41\'\u00e9\101\\n'"),
            ["curl", "a\nb!A'éA\\n"]
        );
        assert_eq!(args(r"curl $'\ud83d\ude80 \xc3\xa9'"), ["curl", "🚀 é"]);
        assert_eq!(
            args("curl \"$HOST/${ID}x\" '$no' $1"),
            ["curl", "{{HOST}}/{{ID}}x", "$no", "$1"]
        );
        assert_eq!(
            args("curl http://x?a=1&b=2 -v"),
            ["curl", "http://x?a=1&b=2", "-v"]
        );
        for end in [
            "| jq .",
            "&& echo -x",
            "; ls",
            "> out.json",
            "2>/dev/null",
            "2>&1 | cat",
            "# note",
            "\nls",
            "&",
        ] {
            assert_eq!(args(&format!("curl x {end}")), ["curl", "x"], "{end}");
        }
        assert_eq!(
            args("curl x\n-H 'a: b'\n  -v"),
            ["curl", "x", "-H", "a: b", "-v"]
        );
    }

    #[test]
    fn here_documents() {
        let read = |text: &str| split(text, Shell::Posix).unwrap().0;
        let command = read("curl x -d @- <<'EOF'\n{\"a\": \"$b\"}\nEOF\nls");
        assert_eq!(command.args, ["curl", "x", "-d", "@-"]);
        assert_eq!(command.stdin.as_deref(), Some("{\"a\": \"$b\"}\n"));
        let command = read("curl x -d @- <<EOF | jq\nab\nEOF\n");
        assert_eq!(command.stdin.as_deref(), Some("ab\n"));
        assert_eq!(
            read("curl -d @- <<< 'a b' x").stdin.as_deref(),
            Some("a b\n")
        );
    }

    #[test]
    fn command_prompt() {
        // As Chrome copies it.
        let text = "curl ^\"https://x.example/a?b=1^&c=^%^20^\" ^\r\n  -H ^\"accept: */*^\" ^\r\n  --data-raw ^\"^{^\\^\"a^\\^\":1,^\\^\"b^\\^\":^\\^\"x^\\^\\n^\\^\"^}^\"";
        assert_eq!(
            args(text),
            [
                "curl",
                "https://x.example/a?b=1&c=%20",
                "-H",
                "accept: */*",
                "--data-raw",
                r#"{"a":1,"b":"x\n"}"#
            ]
        );
        assert_eq!(args("curl ^\"a^\n\nb^\""), ["curl", "a\nb"]);
        assert_eq!(
            args("curl \"a b\" ^\n -d \"{\\\"k\\\": 1}\""),
            ["curl", "a b", "-d", "{\"k\": 1}"]
        );
    }

    #[test]
    fn powershell() {
        let text = "curl.exe 'https://x' `\n  -H \"a: `\"b`\"\" `\n  -d '{\\\"it''s\\\": 1}'";
        assert_eq!(
            args(text),
            [
                "curl.exe",
                "https://x",
                "-H",
                "a: \"b\"",
                "-d",
                "{\"it's\": 1}"
            ]
        );
    }

    #[test]
    fn unfinished_quotes_are_an_error() {
        for text in [
            "curl 'a",
            "curl \"a",
            "curl $'a",
            "curl ^\"a",
            "curl `\"a` '",
        ] {
            assert!(split(text, guess(text)).is_err(), "{text}");
        }
    }
}
