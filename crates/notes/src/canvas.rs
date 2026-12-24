//! JSON Canvas: file nodes are links and text nodes are Markdown.
use crate::parse::{Link, LinkStyle, Parsed, markdown};
use serde::Deserialize;
use serde_json::value::RawValue;

#[derive(Deserialize)]
struct Canvas<'a> {
    #[serde(borrow, default)]
    nodes: Vec<&'a RawValue>,
    #[serde(borrow, default)]
    edges: Vec<&'a RawValue>,
}

/// Strings stay raw, because a rename needs their position.
#[derive(Deserialize)]
struct Element<'a> {
    #[serde(borrow, default)]
    file: Option<&'a RawValue>,
    #[serde(borrow, default)]
    text: Option<&'a RawValue>,
    #[serde(borrow, default)]
    url: Option<&'a RawValue>,
    #[serde(borrow, default)]
    label: Option<&'a RawValue>,
    #[serde(borrow, default)]
    subpath: Option<&'a RawValue>,
}

/// Decoded JSON string that knows where each part came from.
struct Decoded {
    text: String,
    /// Offset of the content in the file.
    start: usize,
    /// After each escape: position in `text` and in the raw content.
    steps: Vec<(usize, usize)>,
}

impl Decoded {
    fn new(body: &str, value: &RawValue) -> Option<Self> {
        let raw = value.get().strip_prefix('"')?.strip_suffix('"')?;
        let start = (raw.as_ptr() as usize).checked_sub(body.as_ptr() as usize)?;
        let text: String = serde_json::from_str(value.get()).ok()?;
        let mut steps = Vec::new();
        let bytes = raw.as_bytes();
        let (mut from, mut to) = (0, 0);
        while let Some(i) = bytes
            .get(from..)
            .and_then(|b| b.iter().position(|b| *b == b'\\'))
        {
            to += i;
            from += i;
            let (len, size) = escape(bytes.get(from..)?);
            from += len;
            to += size;
            steps.push((to, from));
        }
        Some(Self { text, start, steps })
    }

    fn position(&self, at: usize) -> usize {
        let i = self.steps.partition_point(|(to, _)| *to <= at);
        let (to, from) = i
            .checked_sub(1)
            .and_then(|i| self.steps.get(i))
            .copied()
            .unwrap_or_default();
        self.start + from + (at - to)
    }
}

/// Length of the escape and of what it produces in UTF-8.
fn escape(raw: &[u8]) -> (usize, usize) {
    let unit = |at: usize| {
        let digits = std::str::from_utf8(raw.get(at..at + 4)?).ok()?;
        u32::from_str_radix(digits, 16).ok()
    };
    match (raw.get(1), unit(2)) {
        (Some(b'u'), Some(0xD800..=0xDFFF)) => (12, 4),
        (Some(b'u'), Some(c)) => (6, char::from_u32(c).map_or(3, char::len_utf8)),
        _ => (2, 1),
    }
}

pub(crate) fn parse(body: &str) -> Parsed {
    let json = body.strip_prefix('\u{feff}').unwrap_or(body);
    let mut out = Parsed::default();
    let mut shown = String::new();
    let canvas = serde_json::from_str(json).unwrap_or(Canvas {
        nodes: Vec::new(),
        edges: Vec::new(),
    });
    for raw in canvas.nodes.iter().chain(&canvas.edges) {
        let Ok(node) = serde_json::from_str::<Element>(raw.get()) else {
            continue;
        };
        let read = |value: Option<&RawValue>| value.and_then(|v| Decoded::new(body, v));
        if let Some(file) = read(node.file).filter(|f| !f.text.is_empty()) {
            let start = begin(&mut shown);
            shown.push_str(&file.text);
            let subpath = read(node.subpath).map(|s| s.text);
            let subpath = subpath.filter(|s| s.starts_with('#'));
            shown.push_str(subpath.as_deref().unwrap_or(""));
            out.ignored.push(start..shown.len());
            out.links.push(Link {
                style: LinkStyle::CanvasFile,
                embed: true,
                range: start..shown.len(),
                path_range: file.start..file.position(file.text.len()),
                path: file.text,
                subpath,
                json: true,
            });
        }
        if let Some(text) = read(node.text) {
            let start = begin(&mut shown);
            shown.push_str(&text.text);
            add(&mut out, markdown(&text.text), &text, start);
        }
        for text in [read(node.url), read(node.label)].into_iter().flatten() {
            begin(&mut shown);
            out.entities.extend(crate::parse::entity(&text.text));
            shown.push_str(&text.text);
        }
    }
    out.text = Some(shown);
    out
}

fn begin(shown: &mut String) -> usize {
    if !shown.is_empty() {
        shown.push_str("\n\n");
    }
    shown.len()
}

fn add(out: &mut Parsed, node: Parsed, source: &Decoded, start: usize) {
    let shift = |r: std::ops::Range<usize>| r.start + start..r.end + start;
    out.links.extend(node.links.into_iter().map(|link| Link {
        range: shift(link.range),
        path_range: source.position(link.path_range.start)..source.position(link.path_range.end),
        json: true,
        ..link
    }));
    out.tag_uses
        .extend(node.tag_uses.into_iter().map(|mut tag| {
            tag.range = tag.range.map(shift);
            tag
        }));
    out.tasks.extend(node.tasks.into_iter().map(|mut task| {
        task.range = shift(task.range);
        task
    }));
    out.sections.extend(node.sections.into_iter().map(shift));
    out.ignored.extend(node.ignored.into_iter().map(shift));
    out.entities.extend(node.entities);
}
