//! HTML of Azure DevOps to and from Markdown. It goes through the same tree as the text of Jira, so
//! that what cannot be written back is found in the same way.
use super::{Builder, from_markdown, kind, list, read, safe};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use portopus_core::boards::CardText;
use serde_json::{Value, json};
use std::cell::RefCell;

/// `data-vss-mention="version:2.0,{id}"`.
const MENTION: &str = "data-vss-mention";
/// Enough for any text of a person, and little for the stack of whoever walks the tree.
const MAX_DEPTH: usize = 60;

pub fn from_html(html: &str) -> CardText {
    read(&tree(html))
}

fn tree(html: &str) -> Value {
    let mut reader = Reader {
        space: true,
        ..Reader::default()
    };
    reader.builder.open("doc", None);
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let tokenizer = Tokenizer::new(Sink(RefCell::new(reader)), TokenizerOpts::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let reader = tokenizer.sink.0.into_inner();
    let lost = reader.lost || reader.hidden();
    let mut document = reader.builder.finish();
    trim(&mut document);
    if lost && let Some(content) = document["content"].as_array_mut() {
        // Shows nothing, but keeps the text from being edited.
        content.push(json!({ "type": "lost" }));
    }
    document
}

struct Sink(RefCell<Reader>);

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut reader = self.0.borrow_mut();
        match token {
            Token::TagToken(tag) if tag.kind == TagKind::StartTag => reader.start(&tag),
            Token::TagToken(tag) => reader.end(&tag.name),
            Token::CharacterTokens(text) => reader.text(&text),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

/// An element still open, and how things were before it.
struct Element {
    name: String,
    nodes: usize,
    marks: usize,
}

#[derive(Default)]
struct Reader {
    builder: Builder,
    elements: Vec<Element>,
    /// The last character was a space, or there was none in this block.
    space: bool,
    /// Some of the structure was left out.
    lost: bool,
}

fn is_inline(name: &str) -> bool {
    matches!(
        name,
        "a" | "b"
            | "strong"
            | "i"
            | "em"
            | "s"
            | "strike"
            | "del"
            | "u"
            | "ins"
            | "code"
            | "span"
            | "font"
            | "sub"
            | "sup"
            | "mark"
            | "small"
            | "big"
            | "kbd"
            | "tt"
            | "label"
            | "abbr"
    )
}

fn hides(name: &str) -> bool {
    matches!(name, "script" | "style" | "head" | "title" | "template")
}

fn attribute<'a>(tag: &'a Tag, name: &str) -> Option<&'a str> {
    let found = tag.attrs.iter().find(|a| &*a.name.local == name)?;
    Some(&found.value)
}

/// Marks of a `style`. Sizes and fonts say nothing; a colour does, and Markdown has none.
fn styled(style: &str) -> Vec<Value> {
    let mut marks = Vec::new();
    for (name, value) in style.split(';').filter_map(|rule| rule.split_once(':')) {
        let value = value.trim().to_lowercase();
        let mark = match name.trim().to_lowercase().as_str() {
            "font-weight" if matches!(value.as_str(), "bold" | "600" | "700" | "800" | "900") => {
                "strong"
            }
            "font-style" if value == "italic" => "em",
            "text-decoration" | "text-decoration-line" if value.contains("line-through") => {
                "strike"
            }
            "text-decoration" | "text-decoration-line" if value.contains("underline") => {
                "underline"
            }
            "color" | "background" | "background-color"
                if !matches!(
                    value.as_str(),
                    "" | "inherit" | "initial" | "transparent" | "windowtext"
                ) =>
            {
                "textColor"
            }
            _ => continue,
        };
        marks.push(json!({ "type": mark }));
    }
    marks
}

impl Reader {
    fn hidden(&self) -> bool {
        self.elements.iter().any(|e| hides(&e.name))
    }

    fn enter(&mut self, name: &str) {
        self.elements.push(Element {
            name: name.to_owned(),
            nodes: self.builder.open.len(),
            marks: self.builder.marks.len(),
        });
    }

    /// Closes the nearest `name` and whatever was left open inside it, without leaving `limits`.
    fn leave(&mut self, name: &str, limits: &[&str]) {
        let found = self
            .elements
            .iter()
            .rposition(|e| e.name == name || limits.contains(&e.name.as_str()));
        let Some(at) = found.filter(|at| self.elements[*at].name == name) else {
            return;
        };
        let element = self.elements.swap_remove(at);
        self.elements.truncate(at);
        self.builder.marks.truncate(element.marks);
        if is_inline(name) || hides(name) {
            return;
        }
        while self.builder.open.len() > element.nodes {
            self.builder.close();
        }
        self.space = true;
    }

    fn mark(&mut self, mark: Value) {
        if !self.builder.marks.contains(&mark) {
            self.builder.marks.push(mark);
        }
    }

    /// A list or a row only has items, but pages forget them.
    fn wrap(&mut self) {
        let inner = match self.builder.top() {
            "bulletList" | "orderedList" => &["listItem"][..],
            "table" => &["tableRow", "tableCell"],
            "tableRow" => &["tableCell"],
            _ => return,
        };
        for kind in inner {
            self.builder.open(kind, None);
        }
    }

    fn start(&mut self, tag: &Tag) {
        let name: &str = &tag.name;
        if self.hidden() {
            return;
        }
        if hides(name) {
            return self.enter(name);
        }
        if self.elements.len() >= MAX_DEPTH {
            self.lost = true;
            return;
        }
        match name {
            "br" => return self.line_break(),
            "img" => return self.image(tag),
            "hr" => {
                self.builder.end_inline();
                self.wrap();
                self.builder.push(json!({ "type": "rule" }));
                self.space = true;
                return;
            }
            "input" | "meta" | "link" | "wbr" | "col" | "base" => return,
            _ => {}
        }
        if is_inline(name) {
            self.enter(name);
            return self.start_inline(tag);
        }
        match name {
            "li" => self.leave("li", &["ul", "ol"]),
            "tr" => self.leave("tr", &["table"]),
            "td" | "th" => {
                self.leave("td", &["tr", "table"]);
                self.leave("th", &["tr", "table"]);
            }
            _ => {}
        }
        // Inside a block of code only the text counts.
        if self.builder.top() == "codeBlock" {
            return self.enter(name);
        }
        self.builder.end_inline();
        self.space = true;
        self.enter(name);
        self.open_block(tag);
        for mark in attribute(tag, "style").map(styled).unwrap_or_default() {
            self.mark(mark);
        }
    }

    fn open_block(&mut self, tag: &Tag) {
        let name: &str = &tag.name;
        match name {
            "ul" | "ol" => {
                self.reopen_item();
                let first = attribute(tag, "start").and_then(|n| n.parse::<u64>().ok());
                let attrs = first.map(|n| json!({ "order": n }));
                if name == "ul" {
                    self.builder.open("bulletList", None);
                } else {
                    self.builder.open("orderedList", attrs);
                }
            }
            "li" => {
                if !matches!(self.builder.top(), "bulletList" | "orderedList") {
                    self.builder.open("bulletList", None);
                }
                self.builder.open("listItem", None);
            }
            "tr" if self.builder.top() == "table" => self.builder.open("tableRow", None),
            "td" | "th" if self.builder.top() == "tableRow" => {
                let kind = if name == "th" {
                    "tableHeader"
                } else {
                    "tableCell"
                };
                let spans = ["colspan", "rowspan"].iter().filter_map(|span| {
                    let n: u32 = attribute(tag, span)?.parse().ok()?;
                    Some(((*span).to_owned(), n.into()))
                });
                self.builder
                    .open(kind, Some(Value::Object(spans.collect())));
            }
            "tbody" | "thead" | "tfoot" | "colgroup" | "caption" => {}
            _ => {
                self.wrap();
                match name {
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        let level = name[1..].parse::<u8>().unwrap_or(1);
                        self.builder
                            .open("heading", Some(json!({ "level": level })));
                    }
                    "blockquote" => self.builder.open("blockquote", None),
                    "pre" => self.builder.open("codeBlock", None),
                    "table" => self.builder.open("table", None),
                    _ => {}
                }
            }
        }
    }

    /// `<ul><li>a</li><ul>…` is how some editors write a list inside another.
    fn reopen_item(&mut self) {
        if !matches!(self.builder.top(), "bulletList" | "orderedList") {
            return self.wrap();
        }
        let last = self
            .builder
            .open
            .last_mut()
            .and_then(|l| l.get_mut("content"))
            .and_then(Value::as_array_mut)
            .and_then(Vec::pop);
        self.builder
            .open
            .push(last.unwrap_or_else(|| json!({ "type": "listItem" })));
    }

    fn start_inline(&mut self, tag: &Tag) {
        let name: &str = &tag.name;
        if name == "a" {
            if let Some(mention) = attribute(tag, MENTION) {
                let id = mention.rsplit(',').next().unwrap_or_default();
                self.builder.mention = Some((id.trim().to_owned(), String::new()));
            } else if let Some(href) = attribute(tag, "href").filter(|h| safe(h)) {
                self.mark(json!({ "type": "link", "attrs": { "href": href } }));
            }
        } else if self.builder.top() == "codeBlock" {
            // `<pre><code class="language-rust">`.
            let language = attribute(tag, "class")
                .and_then(|c| c.split(' ').find_map(|c| c.strip_prefix("language-")));
            if let (Some(language), Some(code)) = (language, self.builder.open.last_mut()) {
                code["attrs"] = json!({ "language": language });
            }
            return;
        }
        let mark = match name {
            "b" | "strong" => "strong",
            "i" | "em" => "em",
            "s" | "strike" | "del" => "strike",
            "u" | "ins" => "underline",
            "code" | "kbd" | "tt" => "code",
            "sub" | "sup" => "subsup",
            "mark" => "textColor",
            _ => "",
        };
        if !mark.is_empty() {
            self.mark(json!({ "type": mark }));
        }
        // The colour of a link is the one every link has.
        if name != "a" {
            for mark in attribute(tag, "style").map(styled).unwrap_or_default() {
                self.mark(mark);
            }
            if attribute(tag, "color").is_some() {
                self.mark(json!({ "type": "textColor" }));
            }
        }
    }

    fn line_break(&mut self) {
        if self.builder.top() == "codeBlock" {
            self.builder.push(json!({ "type": "text", "text": "\n" }));
        } else {
            self.wrap();
            self.builder.inline(json!({ "type": "hardBreak" }));
            self.space = true;
        }
    }

    fn image(&mut self, tag: &Tag) {
        // An attachment has its name in the address, and `alt` is almost always "Image".
        let source = attribute(tag, "src").unwrap_or_default();
        let name = source
            .split_once("fileName=")
            .map(|(_, name)| name.split('&').next().unwrap_or(name))
            .map(decoded)
            .or_else(|| attribute(tag, "alt").map(str::to_owned))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "image".into());
        self.builder.end_inline();
        self.wrap();
        self.builder.push(json!({
            "type": "mediaSingle",
            "content": [{ "type": "media", "attrs": { "alt": name, "url": source } }],
        }));
        self.space = true;
    }

    fn end(&mut self, name: &str) {
        if self.hidden() && !hides(name) {
            return;
        }
        if name == "a"
            && let Some((id, text)) = self.builder.mention.take()
        {
            self.wrap();
            let attrs = json!({ "id": id, "text": text });
            self.builder
                .inline(json!({ "type": "mention", "attrs": attrs }));
            self.space = false;
        }
        if name == "p" && !self.elements.iter().any(|e| e.name == "p") {
            return;
        }
        let limits: &[&str] = match name {
            "li" => &["ul", "ol"],
            "tr" | "td" | "th" => &["table"],
            _ => &[],
        };
        if name == "pre" {
            self.builder.trim_code();
        }
        self.leave(name, limits);
    }

    fn text(&mut self, text: &str) {
        if self.hidden() {
            return;
        }
        if self.builder.top() == "codeBlock" {
            let text = text.replace('\r', "").replace('\u{a0}', " ");
            // The first line break after `<pre>` is not part of the text.
            let first = self
                .builder
                .open
                .last()
                .is_some_and(|c| c.get("content").is_none());
            let text = text.strip_prefix('\n').filter(|_| first).unwrap_or(&text);
            if !text.is_empty() {
                self.builder.push(json!({ "type": "text", "text": text }));
            }
            return;
        }
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if c.is_whitespace() {
                if !self.space {
                    out.push(' ');
                }
                self.space = true;
            } else if !matches!(c, '\u{200b}' | '\u{feff}') {
                out.push(c);
                self.space = false;
            }
        }
        if !out.is_empty() {
            self.wrap();
            self.builder.text(&out);
        }
    }
}

/// `%20` and the like, in the name of a file.
fn decoded(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(b) = rest.next() {
        let mut ahead = rest.clone();
        let pair = (ahead.next(), ahead.next());
        let digit = |b: Option<u8>| char::from(b?).to_digit(16);
        match (b, digit(pair.0), digit(pair.1)) {
            (b'%', Some(high), Some(low)) => {
                bytes.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
                rest = ahead;
            }
            _ => bytes.push(b),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The tokenizer cuts the text at each `&`, and what has to be escaped depends on what comes next.
fn join(content: &mut Vec<Value>) {
    content.dedup_by(|node, last| {
        let same = kind(node) == "text" && kind(last) == "text" && node["marks"] == last["marks"];
        if same {
            let text = [&*last, &*node].map(|n| n["text"].as_str().unwrap_or_default());
            last["text"] = text.concat().into();
        }
        same
    });
}

/// Takes off the spaces and the line breaks at the end of each block: `<div>a<br></div>` is one line.
fn trim(node: &mut Value) {
    let name = kind(node).to_owned();
    let Some(content) = node.get_mut("content").and_then(Value::as_array_mut) else {
        return;
    };
    if name == "codeBlock" {
        return;
    }
    join(content);
    content.iter_mut().for_each(trim);
    if !matches!(name.as_str(), "paragraph" | "heading") {
        return;
    }
    while let Some(last) = content.last_mut() {
        if kind(last) == "text" {
            let text = last["text"].as_str().unwrap_or_default();
            let kept = text.trim_end();
            if !kept.is_empty() {
                last["text"] = kept.into();
                break;
            }
        } else if kind(last) != "hardBreak" {
            break;
        }
        content.pop();
    }
    if content.is_empty()
        && let Some(node) = node.as_object_mut()
    {
        node.remove("content");
    }
}

pub fn to_html(markdown: &str) -> String {
    let mut out = String::new();
    write(&from_markdown(markdown)["content"], &mut out);
    out
}

fn escaped(text: &str) -> String {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    text.replace('>', "&gt;").replace('"', "&quot;")
}

fn write(content: &Value, out: &mut String) {
    for node in list(content) {
        write_node(node, out);
    }
}

fn write_node(node: &Value, out: &mut String) {
    let (content, attrs) = (&node["content"], &node["attrs"]);
    let mut around = |start: &str, end: &str| {
        out.push_str(start);
        write(content, out);
        out.push_str(end);
    };
    match kind(node) {
        "paragraph" => around("<p>", "</p>"),
        "heading" => {
            let level = attrs["level"].as_u64().unwrap_or(1);
            around(&format!("<h{level}>"), &format!("</h{level}>"));
        }
        "bulletList" | "taskList" => around("<ul>", "</ul>"),
        "orderedList" => match attrs["order"].as_u64() {
            Some(first) => around(&format!("<ol start=\"{first}\">"), "</ol>"),
            None => around("<ol>", "</ol>"),
        },
        "listItem" => {
            // The editor of Azure shows a paragraph inside an item with a blank line around it.
            out.push_str("<li>");
            match list(content) {
                [first, rest @ ..] if kind(first) == "paragraph" => {
                    write(&first["content"], out);
                    rest.iter().for_each(|node| write_node(node, out));
                }
                _ => write(content, out),
            }
            out.push_str("</li>");
        }
        "taskItem" if attrs["state"] == "DONE" => around("<li>[x] ", "</li>"),
        "taskItem" => around("<li>[ ] ", "</li>"),
        "blockquote" => around("<blockquote>", "</blockquote>"),
        "codeBlock" => match attrs["language"].as_str() {
            Some(name) => around(
                &format!("<pre><code class=\"language-{}\">", escaped(name)),
                "</code></pre>",
            ),
            None => around("<pre><code>", "</code></pre>"),
        },
        "table" => around("<table>", "</table>"),
        "tableRow" => around("<tr>", "</tr>"),
        "tableHeader" => around("<th>", "</th>"),
        "tableCell" => around("<td>", "</td>"),
        "rule" => out.push_str("<hr>"),
        "hardBreak" => out.push_str("<br>"),
        "mention" => {
            let id = escaped(attrs["id"].as_str().unwrap_or_default());
            let name = escaped(attrs["text"].as_str().unwrap_or_default());
            out.push_str(&format!(
                "<a href=\"#\" {MENTION}=\"version:2.0,{id}\">{name}</a>"
            ));
        }
        _ => write_text(node, out),
    }
}

fn write_text(node: &Value, out: &mut String) {
    let mut text = escaped(node["text"].as_str().unwrap_or_default());
    for mark in list(&node["marks"]) {
        text = match kind(mark) {
            "strong" => format!("<strong>{text}</strong>"),
            "em" => format!("<em>{text}</em>"),
            "strike" => format!("<s>{text}</s>"),
            "code" => format!("<code>{text}</code>"),
            _ => text,
        };
    }
    let link = list(&node["marks"]).iter().find(|m| kind(m) == "link");
    if let Some(href) = link.and_then(|m| m["attrs"]["href"].as_str()) {
        text = format!("<a href=\"{}\">{text}</a>", escaped(href));
    }
    out.push_str(&text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(html: &str, markdown: &str) {
        let read = from_html(html);
        assert_eq!(read.markdown, markdown);
        assert!(
            read.editable,
            "{:#}\n{:#}",
            tree(html),
            from_markdown(markdown)
        );
        let again = from_html(&to_html(markdown));
        assert_eq!(again.markdown, markdown, "{}", to_html(markdown));
        assert!(again.editable);
    }

    #[track_caller]
    fn shown(html: &str, markdown: &str) {
        let read = from_html(html);
        assert_eq!(read.markdown, markdown);
        assert!(!read.editable, "{html}");
    }

    #[test]
    fn lines_as_the_editor_of_azure_writes_them() {
        check(
            "<div>First&nbsp;line </div><div><br></div>\n<div><span style=\"font-size:14px;\">Second</span><br> third<br> </div>",
            "First line\n\nSecond\nthird",
        );
        check(
            "plain text &lt;b&gt; &amp;amp; 1 * 2",
            "plain text \\<b> \\&amp; 1 \\* 2",
        );
        check("", "");
    }

    #[test]
    fn marks_links_and_mentions() {
        check(
            "<p><b>very </b><span style=\"font-style:italic\">slow</span> <code>a_b()</code> <a href=\"https://e.test/?a=1&amp;b=2\" style=\"color:blue\">docs</a></p>",
            "**very** *slow* `a_b()` [docs](<https://e.test/?a=1&b=2>)",
        );
        check(
            "<div><a href=\"#\" data-vss-mention=\"version:2.0,9d3f-1\">@Ana Lima</a>&nbsp;look</div>",
            "[@Ana Lima](mention:9d3f-1) look",
        );
    }

    #[test]
    fn lists_code_quotes_and_tables() {
        check(
            "<h2>Why</h2><ul><li>one<ol start=3><li>three<li>four</ol></li><li><p>two</p></li></ul><pre><code class=\"language-rust\">let a = 1;\n\n// &lt;b&gt;\n</code></pre><blockquote>said</blockquote><hr>",
            "## Why\n\n- one\n\n  3. three\n  4. four\n- two\n\n```rust\nlet a = 1;\n\n// <b>\n```\n\n> said\n\n---",
        );
        // A list right inside another, without an item.
        check(
            "<ul><li>a</li><ul><li>b</li></ul><li>c</li></ul>",
            "- a\n  - b\n- c",
        );
        check(
            "<table><tbody><tr><th>a</th><th>b</th></tr>\n<tr><td><div>1|2</div></td><td>3</td></tr></tbody></table>",
            "| a | b |\n| --- | --- |\n| 1\\|2 | 3 |",
        );
    }

    #[test]
    fn what_markdown_cannot_say_is_shown_but_not_edited() {
        shown("<p><u>u</u></p>", "u");
        shown("<p style=\"color:red\">alert</p>", "alert");
        shown("<table><tr><td>a</td></tr></table>", "| a |\n| --- |");
        shown(
            "<div>see<img src=\"https://dev.azure.test/o/_apis/wit/attachments/1?fileName=a%20b.png\" alt=Image></div>",
            "see\n\n![a b.png](<attachment:a b.png>)",
        );
    }

    #[test]
    fn what_is_not_text_does_not_get_in() {
        check(
            "<style>p{}</style><p>a<script>x()</script>b<!-- c --></p>",
            "ab",
        );
        check("<a href=\"javascript:x()\">go</a>", "go");
        check("</p></div>a<b>b", "a**b**");
        assert_eq!(
            to_html("<script>x</script>"),
            "<p>&lt;script&gt;x&lt;/script&gt;</p>"
        );
        assert_eq!(to_html("[x](javascript:a)"), "<p>x</p>");
        let deep = "<ul><li>".repeat(50_000);
        assert!(!from_html(&deep).editable);
    }
}
