//! XML and HTML as a tree over the original text. Tolerant: servers send incomplete pages. Entities
//! declared by the document are not expanded.
use super::Out;
use std::ops::Range;

const MAX_NODES: usize = 3_000_000;

#[derive(Debug, PartialEq, Clone, Copy)]
pub(super) enum Kind {
    Root,
    Element,
    Attribute,
    Text,
    Comment,
    Instruction,
    /// Document type.
    Other,
}

#[derive(Debug)]
pub(super) struct Node {
    pub kind: Kind,
    /// Of an element, attribute or instruction, with the prefix.
    pub name: Range<usize>,
    /// Of an attribute, text or comment, not decoded.
    pub content: Range<usize>,
    /// Everything, tags included.
    pub range: Range<usize>,
    pub parent: u32,
    /// First node after this one and everything inside it.
    pub end: u32,
    /// End of the opening tag.
    open: usize,
    /// Entities do not count, as in CDATA.
    literal: bool,
}

/// Nodes in document order; the first is the root.
pub(super) struct Tree<'a> {
    pub text: &'a str,
    pub nodes: Vec<Node>,
    pub html: bool,
    /// Every tag was closed in the right order.
    pub well_formed: bool,
}

const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
/// Their content is not markup.
const RAW: [&str; 4] = ["script", "style", "textarea", "title"];
/// One right after another closes the first.
const SIBLINGS: [&str; 9] = [
    "li", "dt", "dd", "tr", "td", "th", "option", "p", "optgroup",
];

impl<'a> Tree<'a> {
    /// `None` if it is too large.
    pub fn parse(text: &'a str, html: bool) -> Option<Self> {
        let mut tree = Self {
            text,
            nodes: Vec::new(),
            html,
            well_formed: true,
        };
        tree.add(Kind::Root, 0..0, 0..0, 0..text.len(), 0);
        let mut open: Vec<u32> = vec![0];
        let mut at = 0;
        let bytes = text.as_bytes();
        while at < text.len() {
            if tree.nodes.len() > MAX_NODES {
                return None;
            }
            let parent = open.last().copied().unwrap_or(0);
            let rest = &text[at..];
            let until = |mark: &str, skip: usize| {
                rest.get(skip..)
                    .and_then(|r| r.find(mark))
                    .map(|i| at + skip + i)
            };
            if !rest.starts_with('<')
                || !matches!(
                    bytes.get(at + 1),
                    Some(b'/' | b'!' | b'?' | b'a'..=b'z' | b'A'..=b'Z' | b'_' | 0x80..)
                )
            {
                let end = until("<", 1).unwrap_or(text.len());
                if !rest.starts_with('<') || html {
                    tree.add(Kind::Text, 0..0, at..end, at..end, parent);
                } else {
                    tree.well_formed = false;
                }
                at = end;
                continue;
            }
            if rest.starts_with("<!--") {
                let end = until("-->", 4);
                tree.well_formed &= end.is_some();
                let end = end.unwrap_or(text.len());
                let close = (end + 3).min(text.len());
                tree.add(Kind::Comment, 0..0, at + 4..end, at..close, parent);
                at = close;
            } else if rest.starts_with("<![CDATA[") {
                let end = until("]]>", 9);
                tree.well_formed &= end.is_some();
                let end = end.unwrap_or(text.len());
                let close = (end + 3).min(text.len());
                let id = tree.add(Kind::Text, 0..0, at + 9..end, at..close, parent);
                tree.nodes[id as usize].literal = true;
                at = close;
            } else if rest.starts_with("<!") {
                let close = doctype_end(rest).map_or(text.len(), |i| at + i);
                tree.add(Kind::Other, 0..0, 0..0, at..close, parent);
                at = close;
            } else if rest.starts_with("<?") {
                let end = until("?>", 2);
                tree.well_formed &= end.is_some();
                let end = end.unwrap_or(text.len());
                let close = (end + 2).min(text.len());
                let name = at + 2..name_end(text, at + 2).min(end);
                tree.add(
                    Kind::Instruction,
                    name.clone(),
                    name.end..end,
                    at..close,
                    parent,
                );
                at = close;
            } else if rest.starts_with("</") {
                let name = at + 2..name_end(text, at + 2);
                let end = until(">", 2);
                tree.well_formed &= end.is_some();
                let close = end.map_or(text.len(), |i| i + 1);
                let found = open
                    .iter()
                    .skip(1)
                    .rposition(|i| tree.same_name(&tree.nodes[*i as usize].name, &name));
                match found {
                    Some(i) => {
                        tree.well_formed &= i + 2 == open.len();
                        let next = tree.nodes.len() as u32;
                        for (n, id) in open.drain(i + 1..).enumerate() {
                            let node = &mut tree.nodes[id as usize];
                            node.end = next;
                            node.range.end = if n == 0 { close } else { at };
                        }
                    }
                    None => tree.well_formed = false,
                }
                at = close;
            } else {
                at = tree.element(&mut open, at);
            }
        }
        tree.well_formed &= open.len() == 1;
        let end = tree.nodes.len() as u32;
        for id in open {
            tree.nodes[id as usize].end = end;
            tree.nodes[id as usize].range.end = text.len();
        }
        Some(tree)
    }

    fn add(
        &mut self,
        kind: Kind,
        name: Range<usize>,
        content: Range<usize>,
        range: Range<usize>,
        parent: u32,
    ) -> u32 {
        let id = self.nodes.len() as u32;
        self.nodes.push(Node {
            kind,
            name,
            content,
            open: range.end,
            range,
            parent,
            end: id + 1,
            literal: false,
        });
        id
    }

    fn same_name(&self, a: &Range<usize>, b: &Range<usize>) -> bool {
        let (a, b) = (&self.text[a.clone()], &self.text[b.clone()]);
        a == b || (self.html && a.eq_ignore_ascii_case(b))
    }

    /// Opening tag at `at`. Returns where the text continues.
    fn element(&mut self, open: &mut Vec<u32>, start: usize) -> usize {
        let text = self.text;
        let bytes = text.as_bytes();
        let name = start + 1..name_end(text, start + 1);
        if self.html
            && open.len() > 1
            && let Some(last) = open.last().copied()
            && SIBLINGS
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&text[name.clone()]))
            && self.same_name(&self.nodes[last as usize].name, &name)
        {
            open.pop();
            let next = self.nodes.len() as u32;
            self.nodes[last as usize].end = next;
            self.nodes[last as usize].range.end = start;
        }
        let parent = open.last().copied().unwrap_or(0);
        let id = self.add(Kind::Element, name.clone(), 0..0, start..start, parent);
        let mut at = name.end;
        let mut empty = false;
        loop {
            while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
                at += 1;
            }
            match bytes.get(at) {
                None => {
                    self.well_formed = false;
                    break;
                }
                Some(b'>') => {
                    at += 1;
                    break;
                }
                Some(b'/') => {
                    empty = bytes.get(at + 1) == Some(&b'>');
                    at += 1;
                    continue;
                }
                Some(_) => {}
            }
            let key = at..attribute_end(text, at);
            // A character that cannot start a name.
            let key = if key.is_empty() {
                self.well_formed = false;
                at..at + text[at..].chars().next().map_or(1, char::len_utf8)
            } else {
                key
            };
            at = key.end;
            let mut value = key.end..key.end;
            let mut next = at;
            while bytes.get(next).is_some_and(u8::is_ascii_whitespace) {
                next += 1;
            }
            if bytes.get(next) == Some(&b'=') {
                next += 1;
                while bytes.get(next).is_some_and(u8::is_ascii_whitespace) {
                    next += 1;
                }
                if let Some(&quote @ (b'"' | b'\'')) = bytes.get(next) {
                    let end = text[next + 1..].find(quote as char);
                    self.well_formed &= end.is_some();
                    value = next + 1..end.map_or(text.len(), |i| next + 1 + i);
                    at = (value.end + 1).min(text.len());
                } else {
                    self.well_formed &= self.html;
                    let end = text[next..].find(|c: char| c.is_ascii_whitespace() || c == '>');
                    value = next..end.map_or(text.len(), |i| next + i);
                    at = value.end;
                }
            } else {
                self.well_formed &= self.html;
            }
            self.add(Kind::Attribute, key.clone(), value, key.start..at, id);
        }
        let next = self.nodes.len() as u32;
        let node = &mut self.nodes[id as usize];
        node.open = at;
        node.range.end = at;
        node.end = next;
        let lower = |list: &[&str]| {
            list.iter()
                .any(|n| n.eq_ignore_ascii_case(&text[name.clone()]))
        };
        if (empty && !self.html) || (self.html && (empty || lower(&VOID))) {
            return at;
        }
        open.push(id);
        if self.html && lower(&RAW) {
            // Up to its own closing tag, whatever is inside.
            let close = format!("</{}", &text[name]).into_bytes();
            let end = bytes[at..]
                .windows(close.len())
                .position(|w| w.eq_ignore_ascii_case(&close))
                .map_or(text.len(), |i| at + i);
            if end > at {
                let text = self.add(Kind::Text, 0..0, at..end, at..end, id);
                self.nodes[text as usize].literal = true;
            }
            return end;
        }
        at
    }

    pub fn name(&self, node: u32) -> &'a str {
        &self.text[self.nodes[node as usize].name.clone()]
    }

    /// Text of a node by itself, with the entities replaced.
    pub fn content(&self, node: u32) -> String {
        let node = &self.nodes[node as usize];
        let raw = &self.text[node.content.clone()];
        if node.literal || !matches!(node.kind, Kind::Text | Kind::Attribute) {
            raw.to_owned()
        } else {
            decode(raw, self.html)
        }
    }

    fn is_blank(&self, node: &Node) -> bool {
        node.kind == Kind::Text
            && !node.literal
            && self.text[node.content.clone()].trim().is_empty()
    }

    fn children(&self, node: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut next = node + 1;
        while next < self.nodes[node as usize].end {
            let child = &self.nodes[next as usize];
            if child.kind != Kind::Attribute && !self.is_blank(child) {
                out.push(next);
            }
            next = child.end;
        }
        out
    }

    /// One element per line. What has text next to tags stays as it was: there, spaces matter.
    pub fn write(&self, node: u32, out: &mut Out) {
        enum Step {
            Node(u32, usize),
            Close(Range<usize>, usize),
        }
        let mut first = out.text.is_empty();
        let mut steps = vec![Step::Node(node, 0)];
        while let Some(step) = steps.pop() {
            if out.full() {
                return;
            }
            let (id, depth) = match step {
                Step::Close(range, depth) => {
                    out.line(depth);
                    out.push(&self.text[range]);
                    continue;
                }
                Step::Node(id, depth) => (id, depth),
            };
            let node = &self.nodes[id as usize];
            let children = self.children(id);
            if node.kind == Kind::Root {
                steps.extend(children.iter().rev().map(|c| Step::Node(*c, depth)));
                continue;
            }
            if !std::mem::take(&mut first) {
                out.line(depth);
            }
            let verbatim = children.is_empty()
                || self.keeps_space(id)
                || children
                    .iter()
                    .any(|c| self.nodes[*c as usize].kind == Kind::Text);
            if node.kind != Kind::Element || verbatim {
                let source = &self.text[node.range.clone()];
                out.push(source.trim());
                continue;
            }
            out.push(&self.text[node.range.start..node.open]);
            // Without a closing tag of its own, nothing is written.
            let inside = &self.text[node.open..node.range.end];
            if let Some(at) = inside.rfind("</").filter(|at| {
                let name = node.open + at + 2..name_end(self.text, node.open + at + 2);
                self.same_name(&node.name, &name)
            }) {
                steps.push(Step::Close(node.open + at..node.range.end, depth));
            }
            steps.extend(children.iter().rev().map(|c| Step::Node(*c, depth + 1)));
        }
    }

    fn keeps_space(&self, id: u32) -> bool {
        let name = self.name(id);
        if self.html {
            return ["pre", "textarea", "script", "style"]
                .iter()
                .any(|n| n.eq_ignore_ascii_case(name));
        }
        (id + 1..self.nodes.len() as u32)
            .take_while(|i| self.nodes[*i as usize].kind == Kind::Attribute)
            .any(|i| self.name(i) == "xml:space" && self.content(i) == "preserve")
    }
}

/// `false` if it is not well formed, in XML.
pub(super) fn pretty(text: &str, html: bool, out: &mut Out) -> bool {
    match Tree::parse(text, html) {
        Some(tree) if html || tree.well_formed => {
            tree.write(0, out);
            true
        }
        _ => false,
    }
}

fn name_end(text: &str, from: usize) -> usize {
    let rest = text.get(from..).unwrap_or_default();
    rest.find(|c: char| c.is_ascii_whitespace() || "/><?=\"'".contains(c))
        .map_or(text.len(), |i| from + i)
}

fn attribute_end(text: &str, from: usize) -> usize {
    text[from..]
        .find(|c: char| c.is_ascii_whitespace() || "/>=\"'<".contains(c))
        .map_or(text.len(), |i| from + i)
}

/// `<!DOCTYPE a [ <!ENTITY b "c>"> ]>`
fn doctype_end(text: &str) -> Option<usize> {
    let (mut depth, mut quote) = (0u32, None);
    for (i, b) in text.bytes().enumerate() {
        match (quote, b) {
            (Some(q), _) if q == b => quote = None,
            (Some(_), _) => {}
            // In the page of a server, an apostrophe alone is not a quote.
            (None, b'"' | b'\'') if depth > 0 => quote = Some(b),
            (None, b'[') => depth += 1,
            (None, b']') => depth = depth.saturating_sub(1),
            (None, b'>') if depth == 0 => return Some(i + 1),
            _ => {}
        }
    }
    None
}

pub(super) fn decode(text: &str, html: bool) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut parts = text.split('&');
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        let found = part.split_once(';').and_then(|(name, rest)| {
            let c = if let Some(number) = name.strip_prefix('#') {
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => number.parse(),
                };
                char::from_u32(code.ok()?)?
            } else {
                match name {
                    "lt" => '<',
                    "gt" => '>',
                    "amp" => '&',
                    "quot" => '"',
                    "apos" => '\'',
                    "nbsp" if html => '\u{a0}',
                    "copy" if html => '©',
                    _ => return None,
                }
            };
            Some((c, rest))
        });
        match found {
            Some((c, rest)) => {
                out.push(c);
                out.push_str(rest);
            }
            None => {
                out.push('&');
                out.push_str(part);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(text: &str, html: bool) -> Option<String> {
        let mut out = Out::new(1 << 20);
        pretty(text, html, &mut out).then(|| out.finish().0)
    }

    #[test]
    fn indents_xml() {
        let text = "<?xml version=\"1.0\"?><!DOCTYPE a [<!ENTITY x \"]>\">]><a k='1 > 0'><b/><c>x &amp; y</c><!-- z --><d><e></e>\n\n<f><![CDATA[ <g> ]]></f></d><m>one <i>two</i> three</m></a>";
        assert_eq!(
            show(text, false).unwrap(),
            "<?xml version=\"1.0\"?>\n<!DOCTYPE a [<!ENTITY x \"]>\">]>\n<a k='1 > 0'>\n  <b/>\n  <c>x &amp; y</c>\n  <!-- z -->\n  <d>\n    <e></e>\n    <f><![CDATA[ <g> ]]></f>\n  </d>\n  <m>one <i>two</i> three</m>\n</a>"
        );
        for text in ["<a><b></a>", "<a>", "<a b></a>", "</a>", "<a><", "<!-- a"] {
            assert!(show(text, false).is_none(), "{text}");
        }
    }

    #[test]
    fn indents_html() {
        let text = "<!DOCTYPE html><HTML><head><meta charset=utf-8><script>if (a < b && '</p>') {}</script></head><body><ul><li><a href=x>1</a><li><b>2</b></ul><br><pre>\n  a\n</pre></body></html>";
        assert_eq!(
            show(text, true).unwrap(),
            "<!DOCTYPE html>\n<HTML>\n  <head>\n    <meta charset=utf-8>\n    <script>if (a < b && '</p>') {}</script>\n  </head>\n  <body>\n    <ul>\n      <li>\n        <a href=x>1</a>\n      <li>\n        <b>2</b>\n    </ul>\n    <br>\n    <pre>\n  a\n</pre>\n  </body>\n</html>"
        );
        // Broken pages are shown anyway, whole.
        for text in [
            "<p>a<b>c",
            "a < b",
            "<a href=\"x",
            "</x><p>1",
            "<",
            "<!",
            "<a \"é='1'>",
        ] {
            assert!(show(text, true).is_some(), "{text}");
        }
    }

    #[test]
    fn entities() {
        assert_eq!(
            decode("a&lt;&#233;&#xe9;&unknown;&amp;lt; & b", false),
            "a<éé&unknown;&lt; & b"
        );
    }
}
