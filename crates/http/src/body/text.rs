//! Bytes of a response as text: charset, language, and whether they are text at all.
use crate::payload::parameter;
use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use portopus_core::api::ApiLanguage;

/// Where an HTML or XML document declares its charset.
const SNIFF: usize = 1024;

/// `None` if it is not text. `cut` says the bytes may end in the middle of a character.
pub fn decode_text(data: &[u8], content_type: &str, cut: bool) -> Option<String> {
    if let Some((encoding, bom)) = Encoding::for_bom(data) {
        return Some(decode(encoding, &data[bom..], cut));
    }
    let declared = parameter(content_type, "charset")
        .or_else(|| declared_inside(data))
        .and_then(|label| Encoding::for_label(label.as_bytes()));
    let kind = mime(content_type);
    let textual = is_text(&kind);
    let unknown = kind.is_empty() || kind == "application/octet-stream";
    if !textual && !unknown && declared.is_none() {
        return None;
    }
    if let Some(encoding) = declared
        && encoding != UTF_8
        && (textual || !unknown)
    {
        return Some(decode(encoding, data, cut));
    }
    match std::str::from_utf8(data) {
        Ok(text) if textual || !text.contains('\0') => Some(text.to_owned()),
        Err(e) if cut && e.error_len().is_none() && (textual || !data.contains(&0)) => {
            Some(String::from_utf8_lossy(&data[..e.valid_up_to()]).into_owned())
        }
        // Old servers send Latin-1 without saying so.
        Err(_) if textual && declared.is_none() => Some(decode(WINDOWS_1252, data, cut)),
        Err(_) if textual => Some(String::from_utf8_lossy(data).into_owned()),
        _ => None,
    }
}

fn decode(encoding: &'static Encoding, data: &[u8], cut: bool) -> String {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut out = String::with_capacity(
        decoder
            .max_utf8_buffer_length(data.len())
            .unwrap_or(data.len()),
    );
    let _ = decoder.decode_to_string(data, &mut out, !cut);
    out.shrink_to_fit();
    out
}

/// Type without its parameters, in lowercase.
pub(crate) fn mime(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn is_text(mime: &str) -> bool {
    mime.starts_with("text/")
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
        || mime.ends_with("+yaml")
        || matches!(
            mime,
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/x-javascript"
                | "application/ecmascript"
                | "application/x-www-form-urlencoded"
                | "application/graphql"
                | "application/yaml"
                | "application/x-yaml"
                | "application/toml"
                | "application/sql"
                | "application/x-ndjson"
                | "application/ndjson"
                | "application/jsonlines"
                | "application/problem+json"
        )
}

/// `<meta charset>`, `<meta http-equiv>` or the declaration of an XML.
fn declared_inside(data: &[u8]) -> Option<String> {
    let start = String::from_utf8_lossy(&data[..data.len().min(SNIFF)]).to_ascii_lowercase();
    if !start.trim_start().starts_with('<') {
        return None;
    }
    let after = if start.trim_start().starts_with("<?xml") {
        start
            .split("?>")
            .next()?
            .split_once("encoding")?
            .1
            .to_owned()
    } else {
        start.split("<meta").skip(1).find_map(|m| {
            m.split('>')
                .next()?
                .split_once("charset")
                .map(|(_, r)| r.to_owned())
        })?
    };
    let value = after.trim_start().strip_prefix('=')?.trim_start();
    let value = value.trim_start_matches(['"', '\'']);
    let end = value.find(|c: char| !(c.is_ascii_alphanumeric() || "-_:.".contains(c)));
    Some(value[..end.unwrap_or(value.len())].to_owned()).filter(|v| !v.is_empty())
}

/// By the type; by the content when the type says nothing.
pub fn language(text: &str, content_type: &str) -> ApiLanguage {
    let mime = mime(content_type);
    match mime.as_str() {
        "text/html" | "application/xhtml+xml" => return ApiLanguage::Html,
        "text/javascript"
        | "application/javascript"
        | "application/x-javascript"
        | "application/ecmascript" => return ApiLanguage::Javascript,
        "text/xml" | "application/xml" => return ApiLanguage::Xml,
        "application/json" | "text/json" => return ApiLanguage::Json,
        _ if mime.ends_with("+json") => return ApiLanguage::Json,
        _ if mime.ends_with("+xml") => return ApiLanguage::Xml,
        "" | "text/plain" | "application/octet-stream" => {}
        _ => return ApiLanguage::Text,
    }
    let start = text.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']);
    let head = start[..start.floor_char_boundary(64)].to_ascii_lowercase();
    if head.starts_with("<!doctype html") || head.starts_with("<html") {
        ApiLanguage::Html
    } else if head.starts_with("<?xml") {
        ApiLanguage::Xml
    } else if start.starts_with(['{', '[']) && super::json::looks_like(start) {
        ApiLanguage::Json
    } else {
        ApiLanguage::Text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charsets() {
        let latin = b"caf\xe9";
        for (data, kind, text) in [
            (&latin[..], "text/plain; charset=ISO-8859-1", Some("café")),
            (latin, "text/plain", Some("café")),
            (latin, "application/octet-stream", None),
            (latin, "image/png", None),
            ("café".as_bytes(), "", Some("café")),
            (b"a\0b", "", None),
            (b"\xff\xfea\0b\0", "application/json", Some("ab")),
            (b"\xef\xbb\xbf{}", "application/json", Some("{}")),
            (
                b"<html><meta charset='windows-1251'>\xcf",
                "text/html",
                Some("<html><meta charset='windows-1251'>П"),
            ),
            (
                b"<?xml version='1.0' encoding=\"ISO-8859-1\"?><a>\xe9</a>",
                "application/xml",
                Some("<?xml version='1.0' encoding=\"ISO-8859-1\"?><a>é</a>"),
            ),
            (b"\x82\xa0", "text/plain; charset=shift_jis", Some("あ")),
        ] {
            assert_eq!(decode_text(data, kind, false).as_deref(), text, "{kind}");
        }
        assert_eq!(decode_text(b"ab\xc3", "text/plain", true).unwrap(), "ab");
        assert_eq!(decode_text(b"ab\xc3", "", true).unwrap(), "ab");
    }

    #[test]
    fn languages() {
        for (text, kind, language_) in [
            (
                "{}",
                "application/problem+json; charset=utf-8",
                ApiLanguage::Json,
            ),
            (" {\"a\": 1}", "text/plain", ApiLanguage::Json),
            ("[not json", "", ApiLanguage::Text),
            ("<!DOCTYPE HTML><p>", "", ApiLanguage::Html),
            ("<?xml?>", "", ApiLanguage::Xml),
            ("<svg/>", "image/svg+xml", ApiLanguage::Xml),
            ("{}", "text/css", ApiLanguage::Text),
        ] {
            assert_eq!(language(text, kind), language_, "{kind} {text}");
        }
    }
}
