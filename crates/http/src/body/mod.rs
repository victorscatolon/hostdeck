//! What is shown of a body: formatted, filtered and cut. Pure functions over bytes.
mod json;
mod jsonpath;
mod markup;
mod text;
mod xpath;

pub(crate) use text::mime;
pub use text::{decode_text, language};

use hostdeck_core::api::{ApiBodyText, ApiLanguage};
use hostdeck_core::{Error, ErrorCode, Result};

/// Text of a body, for the screen.
///
/// `filter` is a JSONPath (RFC 9535; the initial "$" may be missing) in JSON, and an XPath 1.0 in
/// XML and HTML. `limit` is in characters.
pub fn render(
    data: &[u8],
    content_type: &str,
    pretty: bool,
    filter: &str,
    limit: usize,
) -> Result<ApiBodyText> {
    let text = decode_text(data, content_type, false)
        .ok_or_else(|| Error::new(ErrorCode::Unsupported, "the body is not text"))?;
    let kind = language(&text, content_type);
    let mut out = Out::new(limit);
    let mut shown = kind;
    let filter = filter.trim();
    match kind {
        ApiLanguage::Json if !filter.is_empty() => {
            jsonpath::filter(&text, filter, pretty, &mut out)?;
        }
        ApiLanguage::Xml | ApiLanguage::Html if !filter.is_empty() => {
            shown = xpath::filter(&text, kind, filter, pretty, &mut out)?;
        }
        _ if !filter.is_empty() => {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "only JSON, XML and HTML can be filtered",
            ));
        }
        ApiLanguage::Json if pretty => {
            if !json::pretty(&text, &mut out) {
                out = Out::new(limit);
                out.push(&text);
            }
        }
        ApiLanguage::Xml | ApiLanguage::Html if pretty => {
            if !markup::pretty(&text, kind == ApiLanguage::Html, &mut out) {
                out = Out::new(limit);
                out.push(&text);
            }
        }
        _ => out.push(&text),
    }
    let (text, truncated) = out.finish();
    Ok(ApiBodyText {
        text,
        language: shown,
        truncated,
    })
}

/// Indents a JSON without touching the text of numbers and strings, nor the order of the keys.
/// `None` if it is not valid.
pub fn pretty_json(text: &str) -> Option<String> {
    let mut out = Out::new(usize::MAX);
    json::pretty(text, &mut out).then(|| out.finish().0)
}

/// Deeper than this, everything has the same indentation.
const MAX_INDENT: usize = 64;

/// Text that stops growing at a limit: indentation can multiply the size of a hostile body.
struct Out {
    text: String,
    limit: usize,
}

impl Out {
    fn new(limit: usize) -> Self {
        Self {
            text: String::new(),
            limit,
        }
    }
    /// There is certainly more than the limit.
    fn full(&self) -> bool {
        self.text.len() / 4 > self.limit
    }
    fn push(&mut self, text: &str) {
        if !self.full() {
            let room = self
                .limit
                .saturating_add(1)
                .saturating_mul(4)
                .min(text.len());
            self.text.push_str(&text[..text.floor_char_boundary(room)]);
        }
    }
    fn line(&mut self, depth: usize) {
        self.push("\n");
        self.push(&" ".repeat(depth.min(MAX_INDENT) * 2));
    }
    fn finish(mut self) -> (String, bool) {
        let end = self.text.char_indices().nth(self.limit).map(|(i, _)| i);
        if let Some(end) = end {
            self.text.truncate(end);
        }
        (self.text, end.is_some())
    }
}

/// Work a filter may do, so that a large body cannot hold the app.
struct Budget(std::cell::Cell<u32>);

impl Budget {
    fn new() -> Self {
        Self(std::cell::Cell::new(200_000_000))
    }
    fn spend(&self, steps: usize) -> Result<()> {
        let left = self
            .0
            .get()
            .checked_sub(u32::try_from(steps).unwrap_or(u32::MAX))
            .ok_or_else(|| {
                Error::new(
                    ErrorCode::Timeout,
                    "the filter needs too much work on this body",
                )
            })?;
        self.0.set(left);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_by_language() {
        let show = |data: &str, kind: &str, pretty, filter: &str, limit| {
            render(data.as_bytes(), kind, pretty, filter, limit).unwrap()
        };
        let body = show(
            r#"{"b":12345678901234567890.10,"a":[1]}"#,
            "",
            true,
            "",
            1000,
        );
        assert_eq!(
            body.text,
            "{\n  \"b\": 12345678901234567890.10,\n  \"a\": [\n    1\n  ]\n}"
        );
        assert_eq!((body.language, body.truncated), (ApiLanguage::Json, false));
        let body = show("{bad", "application/json", true, "", 1000);
        assert_eq!(body.text, "{bad");
        let body = show("çãé", "text/plain", true, "", 2);
        assert_eq!((body.text.as_str(), body.truncated), ("çã", true));
        assert!(!show("ab", "text/plain", true, "", 2).truncated);
        let body = show("<a><b x='1'/></a>", "text/xml", true, "//b/@x", 100);
        assert_eq!(body.text, "1");
        assert!(render(b"abc", "text/plain", true, "$", 10).is_err());
        assert!(render(b"\xff\0", "image/png", true, "", 10).is_err());
    }

    #[test]
    fn a_deep_body_does_not_explode() {
        for (body, kind) in [
            (
                "[".repeat(500_000) + &"]".repeat(500_000),
                "application/json",
            ),
            ("<a>".repeat(200_000) + &"</a>".repeat(200_000), "text/xml"),
            ("<a>".repeat(200_000), "text/html"),
        ] {
            let shown = render(body.as_bytes(), kind, true, "", 10_000).unwrap();
            assert_eq!(shown.text.chars().count(), 10_000, "{kind}");
            let filter = if kind.ends_with("json") {
                "$..*"
            } else {
                "//a"
            };
            let _ = render(body.as_bytes(), kind, true, filter, 10_000);
        }
    }
}
