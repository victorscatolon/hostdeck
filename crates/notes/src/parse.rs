//! What the index needs from a text: links, headings, blocks, tags, aliases, tasks and properties.
//!
//! Markdown comes from `pulldown-cmark`; `#tags`, `^block-ids` and `%%comments%%` are ours. The
//! frontend has another parser, and both are tested against `tests/fixtures` (ADR 0072).
use crate::frontmatter::{self, Value};
use portopus_core::notes::NoteFormat;
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::panic::catch_unwind;

const SCHEME: &str = "portopus://";
/// Scheme of the links written before the app was renamed.
const OLD_SCHEME: &str = "hostdeck://";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkStyle {
    /// `[[path#subpath|alias]]`
    Wiki,
    /// `[text](path)`, or `[text](<path>)` with `angle`.
    Markdown { angle: bool },
    /// Wikilink in a property, with the quote of the YAML text around it.
    Property { quote: Option<char> },
    /// `file` of a canvas node.
    CanvasFile,
}

/// Link to something in the notebook.
#[derive(Clone, PartialEq, Eq)]
pub struct Link {
    pub style: LinkStyle,
    pub embed: bool,
    /// Decoded; empty for the note itself.
    pub path: String,
    /// `#heading` or `#^block`, decoded.
    pub subpath: Option<String>,
    /// The whole link, in the text shown to the user ([`Parsed::text`]).
    pub range: Range<usize>,
    /// Only the path, in the original body. Replacing it renames the destination.
    pub path_range: Range<usize>,
    /// The path is inside a JSON string (text of a canvas).
    pub json: bool,
}

impl Link {
    pub fn target(&self) -> String {
        format!("{}{}", self.path, self.subpath.as_deref().unwrap_or(""))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    /// As written, without the marks of the heading itself.
    pub text: String,
    pub line: u32,
    pub start: usize,
}

#[derive(Clone, PartialEq, Eq)]
pub struct BlockId {
    pub id: String,
    pub line: u32,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TagUse {
    /// Without the `#`.
    pub name: String,
    /// Includes the `#`; `None` when it comes from the properties.
    pub range: Option<Range<usize>>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Task {
    /// First line of the item.
    pub range: Range<usize>,
    pub done: bool,
}

#[derive(Clone, Default, PartialEq)]
pub struct Parsed {
    pub links: Vec<Link>,
    pub headings: Vec<Heading>,
    pub blocks: Vec<BlockId>,
    /// Every occurrence.
    pub tag_uses: Vec<TagUse>,
    /// Without repetition (ignoring case), as first written.
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
    pub tasks: Vec<Task>,
    pub properties: BTreeMap<String, Value>,
    /// Paragraphs, items, code blocks and tables.
    pub sections: Vec<Range<usize>>,
    /// Where names are not mentions: properties, code, formulas, comments, HTML and links.
    pub ignored: Vec<Range<usize>>,
    /// `kind/id` of `portopus://` links.
    pub entities: Vec<String>,
    /// Text of a canvas, taken out of its JSON. The ranges above refer to it.
    pub text: Option<String>,
}

pub fn parse(format: NoteFormat, body: &str) -> Parsed {
    let mut out = match format {
        NoteFormat::Markdown => markdown(body),
        NoteFormat::Canvas => crate::canvas::parse(body),
        NoteFormat::Base => Parsed::default(),
    };
    let mut seen = HashSet::new();
    out.tags = out
        .tag_uses
        .iter()
        .filter(|t| seen.insert(t.name.to_lowercase()))
        .map(|t| t.name.clone())
        .collect();
    let mut seen = HashSet::new();
    out.entities.retain(|e| seen.insert(e.clone()));
    out
}

pub(crate) fn markdown(body: &str) -> Parsed {
    let (yaml, mut start) = frontmatter::split(body);
    if start == 0 && body.starts_with('\u{feff}') {
        start = 3;
    }
    let mut out = Parsed::default();
    if let Some(yaml) = yaml {
        if let Ok(Value::Map(map)) = frontmatter::yaml(yaml) {
            out.properties = map;
        }
        // It is a slice of the body that ends before the closing line.
        let base = yaml.as_ptr() as usize - body.as_ptr() as usize;
        properties(yaml, base, &mut out);
        out.ignored.push(0..start);
    }
    let text = body.get(start..).unwrap_or_default();
    // Hostile text could find a bug in the parser; such a note is only left without links.
    if let Ok(scan) = catch_unwind(|| scan(text)) {
        scan.finish(body, start, &mut out);
    }
    out
}

// Properties

fn properties(yaml: &str, base: usize, out: &mut Parsed) {
    let mut wanted = HashSet::new();
    for (key, value) in &out.properties {
        collect_links(value, &mut wanted, &mut out.entities);
        let key = key.to_lowercase();
        if matches!(key.as_str(), "tags" | "tag") {
            for text in texts(value, |c| c == ',' || c.is_whitespace()) {
                let name = text.trim_start_matches('#').trim_end_matches('/');
                if is_tag(name) {
                    out.tag_uses.push(TagUse {
                        name: name.to_owned(),
                        range: None,
                    });
                }
            }
        } else if matches!(key.as_str(), "aliases" | "alias") {
            out.aliases.extend(texts(value, |c| c == ','));
        }
    }
    if !wanted.is_empty() {
        property_links(yaml, base, &wanted, &mut out.links);
    }
}

/// Items of a list, or the pieces of a single text.
fn texts(value: &Value, separator: fn(char) -> bool) -> Vec<String> {
    let clean = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
    match value {
        Value::Text(t) => t.split(separator).filter_map(clean).collect(),
        Value::Number(n) => vec![n.to_string()],
        Value::List(items) => items
            .iter()
            .filter_map(|v| match v {
                Value::Text(t) => clean(t),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        Value::Null | Value::Bool(_) | Value::Map(_) => Vec::new(),
    }
}

fn wikilinks(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at + text.get(at..)?.find("[[")? + 2;
        let end = start + text.get(start..)?.find("]]")?;
        at = end + 2;
        // `[[a [[b]]`: the innermost.
        let start = text[start..end]
            .rfind("[[")
            .map_or(start, |i| start + i + 2);
        Some(start..end)
    })
}

fn collect_links(value: &Value, links: &mut HashSet<String>, entities: &mut Vec<String>) {
    let mut text = |t: &str| {
        links.extend(wikilinks(t).map(|r| t[r].trim().to_owned()));
        for scheme in [SCHEME, OLD_SCHEME] {
            for (i, _) in t.match_indices(scheme) {
                entities.extend(entity(&t[i..]));
            }
        }
    };
    match value {
        Value::Text(t) => text(t),
        Value::List(items) => {
            if let Some(link) = value.unquoted_link() {
                text(&link);
            }
            for item in items {
                collect_links(item, links, entities);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_links(item, links, entities);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Finds in the YAML the links its values have, to know their position.
fn property_links(yaml: &str, base: usize, wanted: &HashSet<String>, out: &mut Vec<Link>) {
    let mut at = 0;
    for line in yaml.split_inclusive('\n') {
        let start = at;
        at += line.len();
        if !line.contains("[[") {
            continue;
        }
        let quotes = quotes(line);
        for r in wikilinks(line) {
            let before = quotes.partition_point(|(i, _)| *i <= r.start);
            let Some(&(_, quote)) = before.checked_sub(1).and_then(|i| quotes.get(i)) else {
                continue;
            };
            let Some(quote) = quote else {
                continue; // comment
            };
            let quote = Some(quote).filter(|q| *q != ' ');
            let raw = &line[r.clone()];
            let known = match quote {
                Some('\'') => wanted.contains(raw.replace("''", "'").trim()),
                _ => wanted.contains(raw.trim()),
            };
            if !known {
                continue;
            }
            let Some((path, subpath)) = wiki_target(raw) else {
                continue;
            };
            let unquote = |s: &str| match quote {
                Some('\'') => s.replace("''", "'"),
                _ => s.to_owned(),
            };
            let offset = base + start + r.start;
            out.push(Link {
                style: LinkStyle::Property { quote },
                embed: false,
                path: unquote(&raw[path.clone()]),
                subpath: subpath.map(|s| unquote(&raw[s])),
                range: offset - 2..base + start + r.end + 2,
                path_range: offset + path.start..offset + path.end,
                json: false,
            });
        }
    }
}

/// Where the quoting of a YAML line changes: the quote, a space outside quotes, `None` in a comment.
fn quotes(line: &str) -> Vec<(usize, Option<char>)> {
    let mut out = vec![(0, Some(' '))];
    let mut open = None;
    let mut previous = ' ';
    let mut chars = line.char_indices().peekable();
    // Last character that is not a space: a quote only opens where a value begins.
    let mut solid = ':';
    while let Some((i, c)) = chars.next() {
        match open {
            Some('"') if c == '\\' => {
                chars.next();
            }
            Some('\'') if c == '\'' && chars.peek().is_some_and(|(_, n)| *n == '\'') => {
                chars.next();
            }
            Some(q) if c == q => {
                open = None;
                out.push((i, Some(' ')));
            }
            None if matches!(c, '"' | '\'') && matches!(solid, ':' | '-' | ',' | '[' | '{') => {
                open = Some(c);
                out.push((i, Some(c)));
            }
            None if c == '#' && previous.is_whitespace() => {
                out.push((i, None));
                return out;
            }
            _ => {}
        }
        previous = c;
        if !c.is_whitespace() {
            solid = c;
        }
    }
    out
}

/// Ranges of the path and of the subpath inside `[[...]]`. `None` when there is nothing.
fn wiki_target(inner: &str) -> Option<(Range<usize>, Option<Range<usize>>)> {
    if inner.contains('\n') {
        return None;
    }
    let end = inner.find('|').unwrap_or(inner.len());
    // In a table, the `|` is written as `\|`.
    let target = &inner[..end];
    let target = if end < inner.len() {
        target.strip_suffix('\\').unwrap_or(target)
    } else {
        target
    };
    let start = target.len() - target.trim_start().len();
    let end = target.trim_end().len();
    if start >= end {
        return None;
    }
    let Some(hash) = target.find('#') else {
        return Some((start..end, None));
    };
    let path_end = target[..hash].trim_end().len().max(start);
    Some((start..path_end, Some(hash..end)))
}

// Text

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS
}

#[derive(Default)]
struct Scan {
    links: Vec<Link>,
    entities: Vec<(usize, String)>,
    /// Level, content and whole range.
    headings: Vec<(u8, String, Range<usize>)>,
    /// Position of the `^`.
    blocks: Vec<(usize, String)>,
    tasks: Vec<Task>,
    sections: Vec<Range<usize>>,
    /// Code, formulas and HTML.
    code: Vec<Range<usize>>,
    /// All of them, external too.
    link_ranges: Vec<Range<usize>>,
}

struct OpenLink {
    range: Range<usize>,
    kind: LinkType,
    dest: String,
    embed: bool,
    /// End of what is inside the link so far.
    inner: usize,
}

fn scan(text: &str) -> Scan {
    let mut out = Scan::default();
    let mut open: Vec<OpenLink> = Vec::new();
    // Inline content since the last block mark.
    let mut run: Option<Range<usize>> = None;
    let mut table = 0_u32;
    for (event, range) in Parser::new_ext(text, options()).into_offset_iter() {
        if let (Some(link), false) = (open.last_mut(), matches!(event, Event::End(_))) {
            link.inner = link.inner.max(range.end);
        }
        let inline = match &event {
            Event::Start(tag) => is_inline(&tag.to_end()),
            Event::End(tag) => is_inline(tag),
            Event::Html(_) | Event::Rule => false,
            _ => true,
        };
        if inline {
            let r = run.get_or_insert_with(|| range.clone());
            r.start = r.start.min(range.start);
            r.end = r.end.max(range.end);
        } else if let Some(run) = run.take()
            && table == 0
        {
            out.block_end(text, run);
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    let content = heading_text(&text[range.clone()]);
                    out.headings.push((level as u8, content, range));
                }
                Tag::CodeBlock(_) => {
                    out.sections.push(range.clone());
                    out.code.push(range);
                }
                Tag::HtmlBlock => out.code.push(range),
                Tag::Table(_) => {
                    table += 1;
                    out.sections.push(range);
                }
                Tag::Item => out.tasks.extend(task(text, range.start)),
                Tag::Link {
                    link_type,
                    dest_url,
                    ..
                } => open.push(OpenLink {
                    inner: range.start + 1,
                    range,
                    kind: link_type,
                    dest: dest_url.into_string(),
                    embed: false,
                }),
                Tag::Image {
                    link_type,
                    dest_url,
                    ..
                } => open.push(OpenLink {
                    inner: range.start + 2,
                    range,
                    kind: link_type,
                    dest: dest_url.into_string(),
                    embed: true,
                }),
                _ => {}
            },
            Event::End(TagEnd::Table) => table = table.saturating_sub(1),
            Event::End(TagEnd::Link | TagEnd::Image) => {
                if let Some(link) = open.pop() {
                    out.link_end(text, link);
                }
            }
            Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Html(_)
            | Event::InlineHtml(_) => out.code.push(range),
            _ => {}
        }
    }
    if let Some(run) = run {
        out.block_end(text, run);
    }
    out
}

fn is_inline(tag: &TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::Link
            | TagEnd::Image
    )
}

fn heading_text(raw: &str) -> String {
    let raw = raw.trim();
    if let Some((content, _underline)) = raw.rsplit_once('\n') {
        return content.trim().to_owned();
    }
    let content = raw.trim_start_matches('#').trim();
    let open = content.trim_end_matches('#');
    if open.is_empty() || open.ends_with([' ', '\t']) {
        open.trim_end().to_owned()
    } else {
        content.to_owned()
    }
}

/// `- [x] text`. Any character in the brackets is a state; only the space is to do.
fn task(text: &str, start: usize) -> Option<Task> {
    let line = text.get(start..)?.lines().next()?;
    let marker = line.trim_start();
    let rest = match marker.strip_prefix(['-', '*', '+']) {
        Some(rest) => rest,
        None => marker
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .strip_prefix(['.', ')'])?,
    };
    let mut chars = rest.trim_start().strip_prefix('[')?.chars();
    let state = chars.next()?;
    let closed = chars.next() == Some(']') && chars.next().is_none_or(char::is_whitespace);
    (closed && rest.starts_with([' ', '\t'])).then(|| Task {
        range: start..start + line.len(),
        done: state != ' ',
    })
}

impl Scan {
    fn block_end(&mut self, text: &str, run: Range<usize>) {
        let content = text[run.clone()].trim_end();
        if let Some(caret) = content.rfind('^') {
            let id = &content[caret + 1..];
            let before = content[..caret].chars().next_back();
            if !id.is_empty()
                && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && before.is_none_or(char::is_whitespace)
            {
                self.blocks.push((run.start + caret, id.to_owned()));
            }
        }
        self.sections.push(run);
    }

    fn link_end(&mut self, text: &str, link: OpenLink) {
        self.link_ranges.push(link.range.clone());
        if let Some(entity) = entity(&link.dest) {
            self.entities.push((link.range.start, entity));
            return;
        }
        let found = match link.kind {
            LinkType::WikiLink { .. } => wiki_link(text, &link),
            LinkType::Inline if !is_external(&link.dest) => inline_link(text, &link),
            _ => None,
        };
        self.links.extend(found);
    }

    /// Discards what is inside comments and fills in `out`, with offsets of the whole body.
    fn finish(self, body: &str, base: usize, out: &mut Parsed) {
        let text = &body[base..];
        let mut skip = [self.code.as_slice(), &self.link_ranges].concat();
        merge(&mut skip);
        let comments = comments(text, &skip);
        let shown = |at: usize| !contains(&comments, at);
        let lines = Lines::new(body);
        let shift = |r: &Range<usize>| r.start + base..r.end + base;

        for mut link in self.links {
            if shown(link.range.start) {
                link.range = shift(&link.range);
                link.path_range = shift(&link.path_range);
                out.links.push(link);
            }
        }
        for (at, entity) in self.entities {
            if shown(at) {
                out.entities.push(entity);
            }
        }
        for (level, content, range) in self.headings {
            if shown(range.start) {
                out.headings.push(Heading {
                    level,
                    text: content,
                    line: lines.of(range.start + base),
                    start: range.start + base,
                });
            }
        }
        for (at, id) in self.blocks {
            if shown(at) && !contains(&skip, at) {
                out.blocks.push(BlockId {
                    id,
                    line: lines.of(at + base),
                });
            }
        }
        for task in self.tasks {
            if shown(task.range.start) {
                out.tasks.push(Task {
                    range: shift(&task.range),
                    done: task.done,
                });
            }
        }
        out.sections.extend(self.sections.iter().map(shift));
        skip.extend(comments);
        merge(&mut skip);
        tags(text, base, &skip, &mut out.tag_uses);
        out.ignored.extend(skip.iter().map(shift));
    }
}

fn wiki_link(text: &str, link: &OpenLink) -> Option<Link> {
    let raw = &text[link.range.clone()];
    let mark = if link.embed { 3 } else { 2 };
    let inner = raw
        .strip_prefix(if link.embed { "![[" } else { "[[" })?
        .strip_suffix("]]")?;
    let (path, subpath) = wiki_target(inner)?;
    let offset = link.range.start + mark;
    Some(Link {
        style: LinkStyle::Wiki,
        embed: link.embed,
        path: inner[path.clone()].to_owned(),
        subpath: subpath.map(|s| inner[s].to_owned()),
        range: link.range.clone(),
        path_range: offset + path.start..offset + path.end,
        json: false,
    })
}

fn inline_link(text: &str, link: &OpenLink) -> Option<Link> {
    if link.dest.is_empty() {
        return None;
    }
    let inner = link.inner.min(link.range.end);
    let open = inner + text.get(inner..link.range.end)?.find("](")? + 2;
    let rest = &text[open..link.range.end];
    let start = open + rest.len() - rest.trim_start().len();
    let rest = &text[start..link.range.end];
    let angle = rest.starts_with('<');
    let start = start + usize::from(angle);
    let rest = &rest[usize::from(angle)..];
    let mut depth = 0_u32;
    let mut escaped = false;
    let mut end = rest.len();
    for (i, c) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '>' if angle => {
                end = i;
                break;
            }
            _ if angle => {}
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            c if c == ')' || c.is_whitespace() => {
                end = i;
                break;
            }
            _ => {}
        }
    }
    let raw = &rest[..end];
    let (path, subpath) = split_target(&link.dest);
    // `&#35;` is not the beginning of a subpath.
    let hash = raw
        .match_indices('#')
        .map(|(i, _)| i)
        .find(|i| !raw[..*i].ends_with('&'));
    let path_end = match subpath {
        Some(_) => hash?,
        None => raw.len(),
    };
    Some(Link {
        style: LinkStyle::Markdown { angle },
        embed: link.embed,
        path: percent_decode(path),
        subpath: subpath.map(percent_decode),
        range: link.range.clone(),
        path_range: start..start + path_end,
        json: false,
    })
}

/// `path#subpath`; the subpath keeps the `#`.
pub fn split_target(target: &str) -> (&str, Option<&str>) {
    match target.find('#') {
        Some(i) => (&target[..i], Some(&target[i..])),
        None => (target, None),
    }
}

fn is_external(dest: &str) -> bool {
    let scheme = dest.split_once(':').map_or("", |(s, _)| s);
    dest.starts_with("//")
        || scheme.len() > 1
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
}

/// `kind/id` of a `portopus://kind/id` link.
pub(crate) fn entity(url: &str) -> Option<String> {
    let rest = [SCHEME, OLD_SCHEME].iter().find_map(|scheme| {
        url.get(..scheme.len())
            .filter(|s| s.eq_ignore_ascii_case(scheme))
            .and_then(|_| url.get(scheme.len()..))
    })?;
    let (kind, id) = rest.split_once('/')?;
    let end = id
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(id.len());
    (matches!(kind, "host" | "database") && end > 0).then(|| format!("{kind}/{}", &id[..end]))
}

/// What is not a valid escape stays as it is.
pub(crate) fn percent_decode(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let digit = |at: usize| {
            bytes
                .get(at)
                .and_then(|b| char::from(*b).to_digit(16))
                .map(|d| d as u8)
        };
        if bytes[i] == b'%'
            && let (Some(high), Some(low)) = (digit(i + 1), digit(i + 2))
        {
            out.push(high * 16 + low);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// `%%` to `%%`. Without an end, one that begins a line goes to the end of the text.
fn comments(text: &str, skip: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut open: Option<usize> = None;
    let mut at = 0;
    while let Some(i) = text.get(at..).and_then(|t| t.find("%%")).map(|i| at + i) {
        if let Some(r) = containing(skip, i) {
            at = r.end.max(i + 2);
            continue;
        }
        at = i + 2;
        match open.take() {
            Some(start) => out.push(start..at),
            None => open = Some(i),
        }
    }
    if let Some(start) = open {
        let line = text[..start].rfind('\n').map_or(0, |i| i + 1);
        if text[line..start].trim().is_empty() {
            out.push(start..text.len());
        }
    }
    out
}

fn is_tag_char(c: char) -> bool {
    match c {
        '_' | '-' | '/' => true,
        c if c.is_ascii() => c.is_ascii_alphanumeric(),
        // Punctuation that Obsidian leaves out.
        '\u{2000}'..='\u{206f}' | '\u{2e00}'..='\u{2e7f}' => false,
        c => !c.is_whitespace() && !c.is_control(),
    }
}

/// Purely numeric ones are not tags.
fn is_tag(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(is_tag_char)
        && name.chars().any(|c| !c.is_ascii_digit() && c != '/')
}

fn tags(text: &str, base: usize, skip: &[Range<usize>], out: &mut Vec<TagUse>) {
    for (i, _) in text.match_indices('#') {
        if !text[..i]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace)
            || contains(skip, i)
        {
            continue;
        }
        let rest = &text[i + 1..];
        let end = rest.find(|c| !is_tag_char(c)).unwrap_or(rest.len());
        let name = rest[..end].trim_end_matches('/');
        if is_tag(name) {
            out.push(TagUse {
                name: name.to_owned(),
                range: Some(base + i..base + i + 1 + name.len()),
            });
        }
    }
}

/// Sorts and joins the ones that overlap.
pub(crate) fn merge(ranges: &mut Vec<Range<usize>>) {
    ranges.sort_unstable_by_key(|r| r.start);
    ranges.dedup_by(|next, kept| {
        let joined = next.start <= kept.end;
        if joined {
            kept.end = kept.end.max(next.end);
        }
        joined
    });
}

/// `ranges` must be sorted and not overlap.
fn containing(ranges: &[Range<usize>], at: usize) -> Option<&Range<usize>> {
    let i = ranges.partition_point(|r| r.end <= at);
    ranges.get(i).filter(|r| r.start <= at)
}

pub(crate) fn contains(ranges: &[Range<usize>], at: usize) -> bool {
    containing(ranges, at).is_some()
}

struct Lines(Vec<usize>);

impl Lines {
    fn new(text: &str) -> Self {
        Self(text.match_indices('\n').map(|(i, _)| i).collect())
    }
    /// Starts at 1.
    fn of(&self, offset: usize) -> u32 {
        self.0.partition_point(|i| *i < offset) as u32 + 1
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    #[test]
    fn reads_what_was_written_before_the_rename() {
        for scheme in ["portopus", "hostdeck", "HostDeck"] {
            assert_eq!(
                entity(&format!("{scheme}://host/a-1")).as_deref(),
                Some("host/a-1")
            );
        }
        assert_eq!(entity("other://host/a-1"), None);
    }
}
