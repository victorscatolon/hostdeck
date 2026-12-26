//! Atlassian Document Format, the rich text of Jira, to and from Markdown.
pub mod html;

use hostdeck_core::boards::CardText;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde_json::{Map, Value, json};
use time::OffsetDateTime;

/// Address of a mention in Markdown: `[@Ana](mention:account-id)`.
const MENTION: &str = "mention:";
/// A mention, to go in the text of a comment.
pub fn mention(id: &str, name: &str) -> String {
    format!("[@{}]({MENTION}{id})", escape(name, false))
}

/// Marks that Markdown cannot have next to a space.
const TIGHT: [&str; 3] = ["strong", "em", "strike"];

/// What Markdown cannot express is still shown, but then the text is not editable: converting it
/// back gives another document.
pub fn read(document: &Value) -> CardText {
    if document.is_null() {
        return CardText {
            markdown: String::new(),
            editable: true,
        };
    }
    let markdown = blocks(&document["content"], "\n\n");
    let editable = normal(&from_markdown(&markdown)) == normal(document);
    CardText { markdown, editable }
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn kind(node: &Value) -> &str {
    node["type"].as_str().unwrap_or_default()
}

fn blocks(content: &Value, separator: &str) -> String {
    let parts: Vec<_> = list(content)
        .iter()
        .map(block)
        .filter(|text| !text.is_empty())
        .collect();
    parts.join(separator)
}

fn block(node: &Value) -> String {
    let content = &node["content"];
    let attrs = &node["attrs"];
    match kind(node) {
        "paragraph" => inline(content),
        "heading" => {
            let level = attrs["level"].as_u64().unwrap_or(1).clamp(1, 6);
            let hashes = "#".repeat(usize::try_from(level).unwrap_or(1));
            format!("{hashes} {}", inline(content).replace('\n', " "))
        }
        "bulletList" => items(content, |_| "- ".to_owned()),
        "orderedList" => {
            let first = attrs["order"].as_u64().unwrap_or(1);
            items(content, |i| format!("{}. ", first + i))
        }
        "taskList" => {
            let lines = list(content).iter().map(|item| match kind(item) {
                "taskItem" => {
                    let mark = if item["attrs"]["state"] == "DONE" {
                        "x"
                    } else {
                        " "
                    };
                    format!("- [{mark}] {}", indent(&inline(&item["content"]), 2))
                }
                _ => format!("  {}", indent(&block(item), 2)),
            });
            lines.collect::<Vec<_>>().join("\n")
        }
        "codeBlock" => {
            let text: String = list(content)
                .iter()
                .filter_map(|n| n["text"].as_str())
                .collect();
            let fence = "`".repeat(longest_run(&text, '`').max(2) + 1);
            let language = attrs["language"].as_str().unwrap_or_default();
            format!("{fence}{language}\n{text}\n{fence}")
        }
        "blockquote" | "panel" => quote(&blocks(content, "\n\n")),
        "expand" | "nestedExpand" => {
            let title = escape(attrs["title"].as_str().unwrap_or_default(), true);
            let body = blocks(content, "\n\n");
            if title.is_empty() {
                body
            } else {
                format!("**{title}**\n\n{body}")
            }
        }
        "rule" => "---".to_owned(),
        "table" => table(content),
        "mediaSingle" | "mediaGroup" | "layoutSection" | "layoutColumn" | "bodiedExtension" => {
            blocks(content, "\n\n")
        }
        "media" => {
            // The id is of another service; the name is what matches the attachments of the card.
            let name = attrs["alt"]
                .as_str()
                .or(attrs["url"].as_str())
                .unwrap_or("file");
            format!(
                "![{}](<attachment:{}>)",
                escape(name, true),
                name.replace(['<', '>', '\n'], "")
            )
        }
        "blockCard" | "embedCard" => attrs["url"].as_str().map(address).unwrap_or_default(),
        _ if content.is_array() => blocks(content, "\n\n"),
        _ => inline(&Value::Array(vec![node.clone()])),
    }
}

fn items(content: &Value, marker: impl Fn(u64) -> String) -> String {
    let items: Vec<_> = (0..)
        .zip(list(content))
        .map(|(i, item)| {
            let marker = marker(i);
            let children = list(&item["content"]);
            // A nested list follows its text without a blank line, which would make the list loose.
            // One that does not start at 1 needs it, or it would be read as more text.
            let loose = children.iter().filter(|c| kind(c) == "paragraph").count() > 1
                || children.iter().any(|c| {
                    kind(c) == "orderedList" && c["attrs"]["order"].as_u64().unwrap_or(1) != 1
                });
            let body = blocks(&item["content"], if loose { "\n\n" } else { "\n" });
            format!("{marker}{}", indent(&body, marker.len()))
        })
        .collect();
    items.join("\n")
}

fn indent(text: &str, by: usize) -> String {
    let spaces = " ".repeat(by);
    let mut lines = text.split('\n');
    let mut out = lines.next().unwrap_or_default().to_owned();
    for line in lines {
        out.push('\n');
        if !line.is_empty() {
            out.push_str(&spaces);
            out.push_str(line);
        }
    }
    out
}

fn quote(text: &str) -> String {
    let lines = text.split('\n').map(|line| format!("> {line}"));
    lines
        .map(|l| l.trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

fn table(content: &Value) -> String {
    let cell = |cell: &Value| {
        let text = blocks(&cell["content"], " ").replace('\n', " ");
        text.replace('|', "\\|")
    };
    let mut lines = Vec::new();
    for (i, row) in list(content).iter().enumerate() {
        let cells: Vec<_> = list(&row["content"]).iter().map(cell).collect();
        lines.push(format!("| {} |", cells.join(" | ")));
        if i == 0 {
            lines.push(format!("|{}", " --- |".repeat(cells.len())));
        }
    }
    lines.join("\n")
}

fn inline(content: &Value) -> String {
    let nodes = list(content);
    let is_break = |i: Option<usize>| {
        i.and_then(|i| nodes.get(i))
            .is_some_and(|n| kind(n) == "hardBreak")
    };
    let mut out = String::new();
    for (i, node) in nodes.iter().enumerate() {
        let attrs = &node["attrs"];
        match kind(node) {
            "text" => {
                let start = out.is_empty() || out.ends_with('\n');
                out.push_str(&marked(node, start));
            }
            "hardBreak" if is_break(i.checked_sub(1)) || is_break(Some(i + 1)) => {
                out.push_str("\\\n");
            }
            "hardBreak" => out.push('\n'),
            "mention" => {
                let name = attrs["text"].as_str().unwrap_or_default();
                let name = escape(name.trim_start_matches('@'), false);
                let id = attrs["id"].as_str().unwrap_or_default();
                out.push_str(&format!("[@{name}]({MENTION}{id})"));
            }
            "inlineCard" => out.push_str(&attrs["url"].as_str().map(address).unwrap_or_default()),
            "emoji" => {
                let text = attrs["text"].as_str().or(attrs["shortName"].as_str());
                out.push_str(&escape(text.unwrap_or_default(), false));
            }
            "date" => out.push_str(&date(attrs)),
            "status" => {
                out.push_str(&escape(attrs["text"].as_str().unwrap_or_default(), false));
            }
            _ => out.push_str(&inline(&node["content"])),
        }
    }
    out
}

fn date(attrs: &Value) -> String {
    let stamp = &attrs["timestamp"];
    stamp
        .as_i64()
        .or_else(|| stamp.as_str()?.parse().ok())
        .and_then(|ms| OffsetDateTime::from_unix_timestamp(ms / 1000).ok())
        .map(|at| at.date().to_string())
        .unwrap_or_default()
}

fn address(url: &str) -> String {
    format!("<{}>", url.replace(['<', '>', ' ', '\n'], ""))
}

fn marked(node: &Value, line_start: bool) -> String {
    let text = node["text"].as_str().unwrap_or_default();
    let marks: Vec<_> = list(&node["marks"]).iter().collect();
    let has = |name: &str| marks.iter().any(|m| kind(m) == name);
    let link = marks
        .iter()
        .find(|m| kind(m) == "link")
        .and_then(|m| m["attrs"]["href"].as_str());
    let core = text.trim();
    if core.is_empty() || marks.is_empty() {
        return escape(text, line_start);
    }
    let mut out = if has("code") {
        let ticks = "`".repeat(longest_run(core, '`') + 1);
        if ticks.len() > 1 {
            format!("{ticks} {core} {ticks}")
        } else {
            format!("`{core}`")
        }
    } else {
        escape(core, false)
    };
    for (name, sign) in [("strike", "~~"), ("em", "*"), ("strong", "**")] {
        if has(name) {
            out = format!("{sign}{out}{sign}");
        }
    }
    if let Some(href) = link {
        out = if href == core && marks.len() == 1 {
            format!("[{}](<{href}>)", escape(core, false))
        } else {
            format!("[{out}](<{}>)", href.replace(['<', '>', '\n'], ""))
        };
    }
    let start = text.len() - text.trim_start().len();
    let end = text.trim_end().len();
    format!("{}{out}{}", &text[..start], &text[end..])
}

fn longest_run(text: &str, of: char) -> usize {
    text.split(|c| c != of).map(str::len).max().unwrap_or(0)
}

/// Keeps text from being read as Markdown. Only what would be is escaped, because people edit this.
fn escape(text: &str, line_start: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut previous = if line_start { '\n' } else { 'a' };
    let mut chars = text.chars().peekable();
    // What comes before the first character is unknown, so there an underscore is always escaped.
    let mut first = true;
    while let Some(c) = chars.next() {
        let next = chars.peek().copied().unwrap_or('\n');
        let needed = match c {
            '\\' | '`' | '*' | '[' | ']' | '<' => true,
            '_' => first || !previous.is_alphanumeric() || !next.is_alphanumeric(),
            '~' => previous == '~' || next == '~',
            '&' => next == '#' || next.is_alphabetic(),
            '#' | '>' => previous == '\n',
            '-' | '+' | '=' => previous == '\n',
            '.' | ')' => {
                let line = out.rsplit('\n').next().unwrap_or_default();
                let number = !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit());
                number && (line_start || out.contains('\n'))
            }
            _ => false,
        };
        if needed {
            out.push('\\');
        }
        out.push(c);
        previous = c;
        first = false;
    }
    out
}

/// Drops what has no meaning for the reader, so that two documents that look the same are equal.
fn normal(node: &Value) -> Value {
    let mut out = Map::new();
    let name = kind(node);
    if name == "emoji" {
        let attrs = &node["attrs"];
        let text = attrs["text"].as_str().or(attrs["shortName"].as_str());
        return json!({ "type": "text", "text": text.unwrap_or_default() });
    }
    out.insert("type".into(), name.into());
    if let Some(text) = node["text"].as_str() {
        out.insert("text".into(), text.into());
    }
    let mut attrs = Map::new();
    for (key, value) in node["attrs"].as_object().into_iter().flatten() {
        let default = match key.as_str() {
            "localId" | "width" => true,
            "layout" => value == "default",
            "order" | "colspan" | "rowspan" => value.as_f64() == Some(1.0),
            "text" | "accessLevel" | "userType" => name == "mention",
            _ => value.is_null() || value == false || value == "",
        };
        if !default {
            attrs.insert(key.clone(), value.clone());
        }
    }
    if !attrs.is_empty() {
        out.insert("attrs".into(), attrs.into());
    }
    let mut marks: Vec<_> = list(&node["marks"]).iter().map(normal).collect();
    if !marks.is_empty() {
        marks.sort_by_key(|m| kind(m).to_owned());
        out.insert("marks".into(), marks.into());
    }
    let mut content: Vec<Value> = Vec::new();
    for child in list(&node["content"]).iter().map(normal).flat_map(loosen) {
        let empty = kind(&child) == "paragraph" && child.get("content").is_none();
        // A list item or a cell needs its paragraph, even if it is empty.
        if empty && !matches!(name, "listItem" | "tableCell" | "tableHeader") {
            continue;
        }
        match content.last_mut() {
            Some(last)
                if kind(last) == "text"
                    && kind(&child) == "text"
                    && last.get("marks") == child.get("marks") =>
            {
                let joined = [last, &child]
                    .map(|n| n["text"].as_str().unwrap_or_default())
                    .concat();
                last["text"] = joined.into();
            }
            _ => content.push(child),
        }
    }
    if !content.is_empty() {
        out.insert("content".into(), content.into());
    }
    Value::Object(out)
}

/// Takes the spaces at the ends of a bold text out of it.
fn loosen(node: Value) -> Vec<Value> {
    let marks = list(&node["marks"]);
    let Some(text) = node["text"].as_str().filter(|_| !marks.is_empty()) else {
        return vec![node];
    };
    let start = text.len() - text.trim_start().len();
    let end = text.trim_end().len().max(start);
    let others: Vec<_> = marks
        .iter()
        .filter(|m| !TIGHT.contains(&kind(m)) && kind(m) != "link")
        .cloned()
        .collect();
    let piece = |text: &str, marks: &[Value]| {
        let mut piece = json!({ "type": "text", "text": text });
        if !marks.is_empty() {
            piece["marks"] = marks.to_vec().into();
        }
        piece
    };
    [
        piece(&text[..start], &others),
        piece(&text[start..end], marks),
        piece(&text[end..], &others),
    ]
    .into_iter()
    .filter(|p| p["text"] != "")
    .collect()
}

/// Markdown written by the user to a whole document. A single line break is kept as a break, which
/// is what someone typing a comment expects.
pub fn from_markdown(markdown: &str) -> Value {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut builder = Builder::default();
    builder.open("doc", None);
    for event in Parser::new_ext(markdown, options) {
        builder.event(event);
    }
    let mut document = builder.finish();
    document["version"] = 1.into();
    if document.get("content").is_none() {
        document["content"] = json!([]);
    }
    document
}

#[derive(Default)]
struct Builder {
    open: Vec<Value>,
    marks: Vec<Value>,
    /// Mention being read: its id and its text.
    mention: Option<(String, String)>,
    in_header: bool,
}

impl Builder {
    fn open(&mut self, kind: &str, attrs: Option<Value>) {
        let mut node = json!({ "type": kind });
        if let Some(attrs) = attrs {
            node["attrs"] = attrs;
        }
        self.open.push(node);
    }

    fn push(&mut self, node: Value) {
        if let Some(parent) = self.open.last_mut() {
            match parent.get_mut("content").and_then(Value::as_array_mut) {
                Some(content) => content.push(node),
                None => parent["content"] = json!([node]),
            }
        }
    }

    fn close(&mut self) {
        if self.open.len() > 1
            && let Some(node) = self.open.pop()
        {
            self.push(node);
        }
    }

    fn top(&self) -> &str {
        self.open.last().map(kind).unwrap_or_default()
    }

    /// Text directly in a list item or a cell has a paragraph of its own in ADF.
    fn inline(&mut self, node: Value) {
        if matches!(
            self.top(),
            "listItem" | "tableCell" | "tableHeader" | "doc" | "blockquote"
        ) {
            self.open("paragraph", None);
        }
        self.push(node);
    }

    /// Ends the paragraph that `inline` opened.
    fn end_inline(&mut self) {
        if self.top() == "paragraph" {
            self.close();
        }
    }

    fn text(&mut self, text: &str) {
        if let Some((_, name)) = &mut self.mention {
            name.push_str(text);
            return;
        }
        if text.is_empty() {
            return;
        }
        let mut node = json!({ "type": "text", "text": text });
        if !self.marks.is_empty() {
            node["marks"] = self.marks.clone().into();
        }
        self.inline(node);
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) if self.top() == "codeBlock" => {
                self.push(json!({ "type": "text", "text": &*text }));
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => self.text(&text),
            Event::Code(text) => {
                // Jira only accepts a link along with code.
                let mut marks = self.marks.clone();
                marks.retain(|m| kind(m) == "link");
                marks.push(json!({ "type": "code" }));
                self.inline(json!({ "type": "text", "text": &*text, "marks": marks }));
            }
            Event::SoftBreak | Event::HardBreak => self.inline(json!({ "type": "hardBreak" })),
            Event::Rule => self.push(json!({ "type": "rule" })),
            Event::TaskListMarker(done) => self.task(done),
            _ => {}
        }
    }

    /// The parser only tells that the list has tasks when it gets to the first one.
    fn task(&mut self, done: bool) {
        self.end_inline_if_empty();
        let state = if done { "DONE" } else { "TODO" };
        if let Some(item) = self.open.last_mut() {
            *item = json!({
                "type": "taskItem",
                "attrs": { "localId": hostdeck_core::new_id(), "state": state },
            });
        }
        let parent = self
            .open
            .len()
            .checked_sub(2)
            .and_then(|i| self.open.get_mut(i));
        if let Some(parent) = parent.filter(|p| kind(p) == "bulletList") {
            parent["type"] = "taskList".into();
            parent["attrs"] = json!({ "localId": hostdeck_core::new_id() });
        }
    }

    fn end_inline_if_empty(&mut self) {
        if self.top() == "paragraph" && self.open.last().is_some_and(|p| p.get("content").is_none())
        {
            self.open.pop();
        }
    }

    fn start(&mut self, tag: Tag) {
        let block = !matches!(
            tag,
            Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. }
        );
        if block && !matches!(tag, Tag::Paragraph) {
            self.end_inline();
        }
        match tag {
            // The text of a task goes straight into it.
            Tag::Paragraph if self.top() == "taskItem" => {}
            Tag::Paragraph | Tag::HtmlBlock => self.open("paragraph", None),
            Tag::Heading { level, .. } => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                self.open("heading", Some(json!({ "level": level })));
            }
            Tag::BlockQuote(_) => self.open("blockquote", None),
            Tag::CodeBlock(kind) => {
                let language = match &kind {
                    CodeBlockKind::Fenced(name) => name.split_whitespace().next(),
                    CodeBlockKind::Indented => None,
                };
                self.open(
                    "codeBlock",
                    language.map(|name| json!({ "language": name })),
                );
            }
            Tag::List(None) => self.open("bulletList", None),
            Tag::List(Some(first)) => {
                self.open(
                    "orderedList",
                    (first != 1).then(|| json!({ "order": first })),
                );
            }
            Tag::Item => self.open("listItem", None),
            Tag::Table(_) => self.open("table", None),
            Tag::TableHead => {
                self.in_header = true;
                self.open("tableRow", None);
            }
            Tag::TableRow => self.open("tableRow", None),
            Tag::TableCell => {
                self.open(
                    if self.in_header {
                        "tableHeader"
                    } else {
                        "tableCell"
                    },
                    None,
                );
            }
            Tag::Emphasis => self.marks.push(json!({ "type": "em" })),
            Tag::Strong => self.marks.push(json!({ "type": "strong" })),
            Tag::Strikethrough => self.marks.push(json!({ "type": "strike" })),
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                if let Some(id) = dest_url.strip_prefix(MENTION) {
                    self.mention = Some((id.to_owned(), String::new()));
                } else {
                    let href = if safe(&dest_url) { &*dest_url } else { "" };
                    self.marks
                        .push(json!({ "type": "link", "attrs": { "href": href } }));
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph if self.top() == "taskItem" => {}
            TagEnd::Paragraph | TagEnd::HtmlBlock => self.end_inline(),
            TagEnd::CodeBlock => {
                self.trim_code();
                self.close();
            }
            TagEnd::Item | TagEnd::TableCell => {
                self.end_inline();
                if self.top() != "taskItem"
                    && self.open.last().is_some_and(|n| n.get("content").is_none())
                {
                    self.push(json!({ "type": "paragraph" }));
                }
                self.close();
            }
            TagEnd::TableHead => {
                self.in_header = false;
                self.close();
            }
            TagEnd::BlockQuote(_) => {
                self.end_inline();
                self.close();
            }
            TagEnd::Heading(_) | TagEnd::List(_) | TagEnd::Table | TagEnd::TableRow => self.close(),
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.marks.pop();
            }
            TagEnd::Link | TagEnd::Image => match self.mention.take() {
                Some((id, text)) => {
                    self.inline(json!({ "type": "mention", "attrs": { "id": id, "text": text } }));
                }
                None => self.end_link(),
            },
            _ => {}
        }
    }

    /// `<address>` is a card of Jira, and a link that is not to the web loses the address.
    fn end_link(&mut self) {
        let Some(link) = self.marks.pop() else { return };
        let href = link["attrs"]["href"].as_str().unwrap_or_default();
        let Some(content) = self
            .open
            .last_mut()
            .and_then(|n| n["content"].as_array_mut())
        else {
            return;
        };
        if href.is_empty() {
            for node in content {
                if let Some(marks) = node.get_mut("marks").and_then(Value::as_array_mut) {
                    marks.retain(|m| *m != link);
                    if marks.is_empty()
                        && let Some(node) = node.as_object_mut()
                    {
                        node.remove("marks");
                    }
                }
            }
        }
    }

    /// The parser gives code with the last line break, which is of the fence.
    fn trim_code(&mut self) {
        let Some(code) = self.open.last_mut() else {
            return;
        };
        let text: String = list(&code["content"])
            .iter()
            .filter_map(|n| n["text"].as_str())
            .collect();
        let text = text.strip_suffix('\n').unwrap_or(&text);
        if text.is_empty() {
            if let Some(code) = code.as_object_mut() {
                code.remove("content");
            }
        } else {
            code["content"] = json!([{ "type": "text", "text": text }]);
        }
    }

    fn finish(mut self) -> Value {
        while self.open.len() > 1 {
            self.close();
        }
        self.open.pop().unwrap_or_default()
    }
}

fn safe(url: &str) -> bool {
    ["http://", "https://", "mailto:"].iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(content: Value) -> Value {
        json!({ "type": "doc", "version": 1, "content": content })
    }

    fn paragraph(content: Value) -> Value {
        json!({ "type": "paragraph", "content": content })
    }

    fn text(text: &str, marks: &[&str]) -> Value {
        let mut node = json!({ "type": "text", "text": text });
        if !marks.is_empty() {
            node["marks"] = marks.iter().map(|m| json!({ "type": m })).collect();
        }
        node
    }

    #[track_caller]
    fn check(content: Value, markdown: &str) {
        let read = read(&doc(content));
        assert_eq!(read.markdown, markdown);
        assert!(read.editable, "{:#}", from_markdown(markdown));
    }

    #[track_caller]
    fn shown(content: Value, markdown: &str) {
        let read = read(&doc(content));
        assert_eq!(read.markdown, markdown);
        assert!(!read.editable);
    }

    #[test]
    fn text_with_marks() {
        check(
            json!([
                { "type": "heading", "attrs": { "level": 2 }, "content": [text("Why", &[])] },
                paragraph(json!([
                    text("very ", &["strong"]),
                    text("slow", &["em"]),
                    text(" in ", &[]),
                    text("a_b()", &["code"]),
                    { "type": "hardBreak" },
                    text("gone", &["strike"]),
                ])),
                { "type": "rule" },
            ]),
            "## Why\n\n**very** *slow* in `a_b()`\n~~gone~~\n\n---",
        );
    }

    #[test]
    fn links_and_mentions() {
        let link = json!({ "type": "text", "text": "docs",
            "marks": [{ "type": "link", "attrs": { "href": "https://e.test/a_(b)" } }] });
        check(
            json!([paragraph(json!([
                { "type": "mention", "attrs": { "id": "712020:ab", "text": "@Ana Lima", "accessLevel": "" } },
                text(" see ", &[]),
                link,
            ]))]),
            "[@Ana Lima](mention:712020:ab) see [docs](<https://e.test/a_(b)>)",
        );
    }

    #[test]
    fn lists_tasks_code_and_quotes() {
        let item = |content: Value| json!({ "type": "listItem", "content": content });
        let line = |t: &str| paragraph(json!([text(t, &[])]));
        check(
            json!([
                { "type": "bulletList", "content": [
                    item(json!([line("one"), { "type": "orderedList", "attrs": { "order": 3 },
                        "content": [item(json!([line("three")])), item(json!([line("four")]))] }])),
                    item(json!([line("two")])),
                ] },
                { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [text("let a = 1;\n\n// *", &[])] },
                { "type": "blockquote", "content": [line("a"), line("b")] },
                { "type": "taskList", "attrs": { "localId": "x" }, "content": [
                    { "type": "taskItem", "attrs": { "localId": "y", "state": "DONE" }, "content": [text("ship", &[])] },
                    { "type": "taskItem", "attrs": { "localId": "z", "state": "TODO" }, "content": [text("rest", &[])] },
                ] },
            ]),
            "- one\n\n  3. three\n  4. four\n- two\n\n```rust\nlet a = 1;\n\n// *\n```\n\n> a\n>\n> b\n\n- [x] ship\n- [ ] rest",
        );
    }

    #[test]
    fn tables() {
        let cell = |kind: &str, t: &str| json!({ "type": kind, "attrs": {}, "content": [paragraph(json!([text(t, &[])]))] });
        check(
            json!([{ "type": "table", "attrs": { "layout": "default", "isNumberColumnEnabled": false }, "content": [
                { "type": "tableRow", "content": [cell("tableHeader", "a"), cell("tableHeader", "b")] },
                { "type": "tableRow", "content": [cell("tableCell", "1|2"), cell("tableCell", "3")] },
            ] }]),
            "| a | b |\n| --- | --- |\n| 1\\|2 | 3 |",
        );
    }

    #[test]
    fn plain_text_is_not_read_as_markdown() {
        for line in [
            "# not a title",
            "- not a list",
            "1. nor this",
            "a*b*c _d_ snake_case [x](y) <b>",
            "~~x~~ `y` \\ &amp; 5 > 3 | 2",
        ] {
            let source = doc(json!([paragraph(json!([text(line, &[])]))]));
            let read = read(&source);
            assert!(read.editable, "{line} → {}", read.markdown);
        }
        assert_eq!(escape("snake_case - 1.5 a.b", true), "snake_case - 1.5 a.b");
    }

    #[test]
    fn what_markdown_cannot_say_is_shown_but_not_edited() {
        shown(
            json!([{ "type": "panel", "attrs": { "panelType": "info" }, "content": [paragraph(json!([text("note", &[])]))] }]),
            "> note",
        );
        shown(json!([paragraph(json!([text("u", &["underline"])]))]), "u");
        shown(
            json!([{ "type": "mediaSingle", "content": [{ "type": "media", "attrs": { "id": "1", "type": "file", "alt": "a b.png" } }] }]),
            "![a b.png](<attachment:a b.png>)",
        );
        shown(
            json!([paragraph(
                json!([{ "type": "date", "attrs": { "timestamp": "1767225600000" } }])
            )]),
            "2026-01-01",
        );
        shown(
            json!([{ "type": "brandNew", "content": [paragraph(json!([text("x", &[])]))] }]),
            "x",
        );
    }

    #[test]
    fn empty_documents() {
        assert_eq!(
            read(&Value::Null),
            CardText {
                markdown: String::new(),
                editable: true
            }
        );
        assert!(read(&doc(json!([{ "type": "paragraph" }]))).editable);
        assert_eq!(from_markdown(""), doc(json!([])));
    }

    #[test]
    fn dangerous_addresses_become_text() {
        let made = from_markdown("[go](javascript:alert(1)) **[x](file:///etc)**");
        assert_eq!(
            normal(&made),
            normal(&doc(json!([paragraph(json!([
                text("go ", &[]),
                text("x", &["strong"])
            ]))])))
        );
    }
}
