//! The syntax of `.bru`: blocks that close with a bracket at the start of a line, with pairs or
//! free text inside. Reading never fails; what is not understood is left out.

/// Content of a file, or of a block with others inside, as an example has.
#[derive(Debug, Default)]
pub struct File {
    blocks: Vec<(String, Vec<String>)>,
    /// `name: value` outside a block.
    pub pairs: Vec<Pair>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pair {
    pub name: String,
    pub value: String,
    /// Items of a value between square brackets.
    pub list: Vec<String>,
    pub enabled: bool,
    /// Marked with `@`: only for the request.
    pub local: bool,
    pub description: String,
}

impl File {
    pub fn block(&self, tag: &str) -> Option<&[String]> {
        let found = self.blocks.iter().find(|(t, _)| t == tag);
        found.map(|(_, lines)| lines.as_slice())
    }
    /// Every block with this tag, as a request may have several examples.
    pub fn all<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a [String]> {
        let same = self.blocks.iter().filter(move |(t, _)| t == tag);
        same.map(|(_, lines)| lines.as_slice())
    }
    pub fn tags(&self) -> impl Iterator<Item = &str> {
        self.blocks.iter().map(|(t, _)| t.as_str())
    }
    pub fn pairs(&self, tag: &str) -> Vec<Pair> {
        self.all(tag).flat_map(pairs).collect()
    }
    /// Text of a block, without its indentation.
    pub fn text(&self, tag: &str) -> Option<String> {
        self.block(tag).map(|lines| outdent(lines).join("\n"))
    }
    /// The blocks inside each block with this tag.
    pub fn inner(&self, tag: &str) -> Vec<File> {
        self.all(tag).map(|l| lines(&outdent(l))).collect()
    }
}

pub fn value<'a>(pairs: &'a [Pair], name: &str) -> &'a str {
    let found = pairs.iter().find(|p| p.name == name);
    found.map(|p| p.value.as_str()).unwrap_or_default()
}

pub fn parse(text: &str) -> File {
    let all: Vec<String> = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::to_owned)
        .collect();
    lines(&all)
}

fn lines(all: &[String]) -> File {
    let mut out = File::default();
    let mut at = 0;
    while let Some(line) = all.get(at) {
        let line = line.trim_end();
        let tag = |t: &str| {
            let t = t.trim_end().trim_end_matches(':').trim_end();
            let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_');
            (!t.is_empty() && t.chars().all(valid)).then(|| t.to_owned())
        };
        // `vars:secret [a, b]` and `vars { }`.
        let inline = [('[', ']'), ('{', '}')].iter().find_map(|(open, close)| {
            let (t, rest) = line.strip_suffix(*close)?.split_once(*open)?;
            Some((tag(t)?, vec![rest.to_owned()]))
        });
        if let Some(block) = inline {
            out.blocks.push(block);
            at += 1;
            continue;
        }
        let opened = line
            .strip_suffix('{')
            .map(|t| (t, '}'))
            .or_else(|| line.strip_suffix('[').map(|t| (t, ']')))
            .and_then(|(t, close)| Some((tag(t)?, close)));
        if let Some((name, close)) = opened {
            let from = at + 1;
            at = from;
            while all.get(at).is_some_and(|l| !l.starts_with(close)) {
                at += 1;
            }
            out.blocks.push((name, all[from..at].to_vec()));
            at += 1;
            continue;
        }
        match pair(all, &mut at, &mut String::new()) {
            Some(p) => out.pairs.push(p),
            None => at += 1,
        }
    }
    out
}

/// Without the smallest indentation, up to the two spaces of the format, and without empty lines
/// around.
fn outdent(all: &[String]) -> Vec<String> {
    let strip = |l: &String| {
        let cut = l.bytes().take(2).take_while(|b| *b == b' ').count();
        match l.strip_prefix('\t') {
            Some(rest) => rest.to_owned(),
            None => l[cut..].to_owned(),
        }
    };
    let blank = |l: &&String| l.trim().is_empty();
    let start = all.iter().take_while(blank).count();
    let end = all.len() - all[start..].iter().rev().take_while(blank).count();
    all[start..end].iter().map(strip).collect()
}

/// Items of a list, one per line or with commas.
pub fn items(block: &[String]) -> Vec<String> {
    let parts = block.iter().flat_map(|l| l.split(','));
    let parts = parts.map(|p| p.trim().trim_matches('"').to_owned());
    // `@description(...)` over an item.
    parts
        .filter(|p| !p.is_empty() && !p.starts_with('@'))
        .collect()
}

pub fn pairs(block: &[String]) -> Vec<Pair> {
    let mut out = Vec::new();
    let mut description = String::new();
    let mut at = 0;
    while at < block.len() {
        match pair(block, &mut at, &mut description) {
            Some(p) => {
                out.push(p);
                description.clear();
            }
            None => at += 1,
        }
    }
    out
}

/// The text from an opening `'''` to the closing one, and what is after it. Leaves `at` on the last
/// line.
fn long_text(all: &[String], at: &mut usize, first: &str) -> (String, String) {
    if let Some((inside, after)) = first.split_once("'''") {
        return (inside.to_owned(), after.to_owned());
    }
    let from = *at + 1;
    let mut to = from;
    while all.get(to).is_some_and(|l| !l.contains("'''")) {
        to += 1;
    }
    let after = all.get(to).and_then(|l| l.split_once("'''"));
    let (last, after) = after.unwrap_or_default();
    let mut inside: Vec<&str> = all[from.min(to)..to].iter().map(String::as_str).collect();
    if !last.trim().is_empty() {
        inside.push(last);
    }
    let indent = |l: &&str| l.len() - l.trim_start_matches([' ', '\t']).len();
    let common = inside.iter().filter(|l| !l.trim().is_empty());
    let common = common.map(indent).min().unwrap_or_default();
    let inside: Vec<&str> = inside
        .iter()
        .map(|l| l.get(common..).unwrap_or_default())
        .collect();
    *at = to.min(all.len().saturating_sub(1));
    (inside.join("\n"), after.to_owned())
}

/// The pair at a line, which may continue in the next ones. Leaves `at` after it. An annotation is
/// not a pair: it stays in `description`.
fn pair(all: &[String], at: &mut usize, description: &mut String) -> Option<Pair> {
    let line = all.get(*at)?.trim();
    if let Some(a) = line.strip_prefix('@') {
        let end = a.find(['(', ' ', '\t', ':']).unwrap_or(a.len());
        let (name, rest) = a.split_at(end);
        if rest.is_empty() || rest.starts_with('(') {
            let arg = rest.trim_start_matches('(');
            let text = match arg.strip_prefix("'''") {
                Some(first) => long_text(all, at, first).0,
                None => {
                    let arg = arg.strip_suffix(')').unwrap_or(arg);
                    match arg.strip_prefix('"').and_then(|a| a.strip_suffix('"')) {
                        Some(a) => unescape(a),
                        None => arg.trim_matches('\'').to_owned(),
                    }
                }
            };
            if name == "description" {
                *description = text;
            }
            return None;
        }
    }
    let (enabled, rest) = match line.strip_prefix('~') {
        Some(r) => (false, r),
        None => (true, line),
    };
    let (local, rest) = match rest.strip_prefix('@') {
        Some(r) => (true, r),
        None => (false, rest),
    };
    let (name, rest) = match rest.strip_prefix('"').and_then(quoted) {
        Some((name, rest)) => (name, rest.trim_start().strip_prefix(':')?),
        None => {
            let (name, rest) = rest.split_once(':')?;
            (name.trim().to_owned(), rest)
        }
    };
    let mut out = Pair {
        name,
        enabled,
        local,
        description: description.clone(),
        ..Pair::default()
    };
    let rest = rest.trim();
    if let Some(first) = rest.strip_prefix("'''") {
        let (text, after) = long_text(all, at, first);
        out.value = match after.trim() {
            "" => text,
            a => format!("{text} {a}"),
        };
    } else if rest == "[" {
        let from = *at + 1;
        let mut to = from;
        while all.get(to).is_some_and(|l| l.trim() != "]") {
            to += 1;
        }
        out.list = items(&all[from.min(to)..to]);
        *at = to;
    } else {
        out.value = rest.to_owned();
    }
    *at += 1;
    Some(out)
}

/// Text until the closing quote, and what is after it.
fn quoted(text: &str) -> Option<(String, &str)> {
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        match c {
            '\\' if !escaped => escaped = true,
            '"' if !escaped => return Some((unescape(&text[..i]), &text[i + 1..])),
            _ => escaped = false,
        }
    }
    None
}
fn unescape(text: &str) -> String {
    text.replace("\\\"", "\"")
}
