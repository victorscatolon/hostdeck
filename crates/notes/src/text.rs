//! Lines of a text with what was found in them.
use portopus_core::notes::NoteMatch;
use std::ops::Range;

/// Lines kept for each note; the rest is only counted.
pub const MAX_LINES: usize = 50;
/// A longer line is cut around the first match.
const MAX_LINE: usize = 600;
const BEFORE: usize = 120;

fn floor(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// `ranges` are offsets in `text`, in any order. Returns also how many lines there are in total.
pub fn lines(text: &str, mut ranges: Vec<Range<usize>>) -> (Vec<NoteMatch>, u32) {
    crate::parse::merge(&mut ranges);
    let mut out: Vec<NoteMatch> = Vec::new();
    let mut total = 0;
    let mut number = 1;
    let mut counted = 0;
    let mut i = 0;
    while let Some(first) = ranges.get(i) {
        let start = text[..first.start].rfind('\n').map_or(0, |i| i + 1);
        let end = text[first.start..]
            .find('\n')
            .map_or(text.len(), |i| first.start + i);
        let next = i + ranges[i..].partition_point(|r| r.start <= end);
        total += 1;
        if out.len() < MAX_LINES {
            number += text[counted..start].bytes().filter(|b| *b == b'\n').count();
            counted = start;
            let mut from = start;
            let mut to = start + text[start..end].trim_end_matches('\r').len();
            if to - from > MAX_LINE {
                from = floor(text, first.start.saturating_sub(BEFORE).max(start));
                to = floor(text, to.min(from + MAX_LINE));
            }
            let mut units = 0;
            let mut at = from;
            let mut unit = |to: usize| {
                units += text[at..to].encode_utf16().count() as u32;
                at = to;
                units
            };
            let found = ranges[i..next]
                .iter()
                .take_while(|r| r.start < to)
                .map(|r| (unit(r.start), unit(r.end.min(to))))
                .filter(|(a, b)| a < b)
                .collect();
            out.push(NoteMatch {
                line: number as u32,
                text: text[from..to].to_owned(),
                ranges: found,
            });
        }
        i = next.max(i + 1);
    }
    (out, total)
}

pub fn mime(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "tif" | "tiff" => "image/tiff",
        "heic" => "image/heic",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "3gp" => "audio/3gpp",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "pdf" => "application/pdf",
        "txt" | "log" | "conf" | "ini" | "env" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        "toml" => "application/toml",
        "sql" => "application/sql",
        "sh" => "application/x-sh",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "tar" => "application/x-tar",
        "7z" => "application/x-7z-compressed",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_have_utf16_ranges_and_a_limit() {
        let text = "one\r\n🎉 two two\r\n\r\nthree";
        let two = text.find("two").unwrap_or_default();
        let (found, total) = lines(text, vec![two + 4..two + 7, 0..3, two..two + 3]);
        assert_eq!(total, 2);
        assert_eq!((found[0].line, found[0].text.as_str()), (1, "one"));
        assert_eq!((found[1].line, found[1].text.as_str()), (2, "🎉 two two"));
        assert_eq!(found[1].ranges, [(3, 6), (7, 10)]);

        // A long line is cut between characters, around the match.
        let text = format!("{}needle{}", "é".repeat(1001), "é".repeat(1000));
        let (found, _) = lines(&text, std::iter::once(2002..2008).collect());
        let (a, b) = found[0].ranges[0];
        assert!(found[0].text.len() <= MAX_LINE);
        let shown: Vec<u16> = found[0].text.encode_utf16().collect();
        assert_eq!(
            String::from_utf16_lossy(&shown[a as usize..b as usize]),
            "needle"
        );
        // Past the end of the line, and empty.
        let (found, total) = lines("ab\ncd", vec![1..4, 5..5]);
        assert_eq!((found[0].ranges.as_slice(), total), (&[(1, 2)][..], 2));
    }
}
