//! Streaming CSV. Our own reader because the import needs to know whether an empty field was quoted
//! (empty string) or not (NULL).
use portopus_core::db::CsvPreview;
use portopus_core::{Error, ErrorCode, Result};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

const PREVIEW_ROWS: usize = 50;
const SAMPLE_BYTES: usize = 256 * 1024;
/// A stray quote would swallow the whole file.
const MAX_RECORD: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Field {
    pub text: String,
    pub quoted: bool,
}

#[derive(Debug)]
pub(crate) struct Record {
    /// Line of the file where the record starts, from 1.
    pub line: u64,
    pub fields: Vec<Field>,
}

pub(crate) struct Reader<R> {
    input: BufReader<R>,
    delimiter: u8,
    line: u64,
    pub bytes: u64,
    /// In single-column files, a blank line is an empty value.
    pub keep_blank: bool,
    started: bool,
}

/// UTF-8 or, failing that, Windows-1252, which Excel still writes.
fn decode(bytes: Vec<u8>) -> String {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    String::from_utf8(bytes).unwrap_or_else(|e| {
        e.as_bytes()
            .iter()
            .map(|b| {
                if (0x80..0xa0).contains(b) {
                    HIGH[usize::from(b - 0x80)]
                } else {
                    char::from(*b)
                }
            })
            .collect()
    })
}

impl<R: Read> Reader<R> {
    pub fn new(input: R, delimiter: u8) -> Self {
        Self {
            input: BufReader::with_capacity(64 * 1024, input),
            delimiter,
            line: 1,
            bytes: 0,
            keep_blank: false,
            started: false,
        }
    }

    fn peek(&mut self) -> Result<Option<u8>> {
        Ok(self.input.fill_buf()?.first().copied())
    }

    fn take(&mut self) {
        self.input.consume(1);
        self.bytes += 1;
    }

    fn start(&mut self) -> Result<()> {
        let head = self.input.fill_buf()?;
        if head.starts_with(&[0xff, 0xfe]) || head.starts_with(&[0xfe, 0xff]) {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "UTF-16 file; save it as UTF-8 and try again",
            ));
        }
        if head.starts_with(&[0xef, 0xbb, 0xbf]) {
            self.input.consume(3);
            self.bytes += 3;
        }
        self.started = true;
        Ok(())
    }

    /// Next record; blank lines are skipped, except with `keep_blank`.
    pub fn next(&mut self) -> Result<Option<Record>> {
        if !self.started {
            self.start()?;
        }
        loop {
            if self.peek()?.is_none() {
                return Ok(None);
            }
            let line = self.line;
            let mut fields = Vec::new();
            let mut size = 0;
            loop {
                let (field, more) = self.field(line, &mut size)?;
                fields.push(field);
                if !more {
                    break;
                }
            }
            let blank = matches!(fields.as_slice(), [f] if f.text.is_empty() && !f.quoted);
            if !blank || self.keep_blank {
                return Ok(Some(Record { line, fields }));
            }
        }
    }

    /// Reads a field and tells whether there is another one in the same record.
    fn field(&mut self, line: u64, size: &mut usize) -> Result<(Field, bool)> {
        let mut raw = Vec::new();
        let quoted = self.peek()? == Some(b'"');
        let mut inside = quoted;
        if quoted {
            self.take();
        }
        let more = loop {
            // Stretch without special characters, copied at once.
            let buf = self.input.fill_buf()?;
            let d = self.delimiter;
            let plain = buf
                .iter()
                .position(|b| {
                    if inside {
                        matches!(b, b'"' | b'\n')
                    } else {
                        *b == d || matches!(b, b'\n' | b'\r')
                    }
                })
                .unwrap_or(buf.len());
            if plain > 0 {
                raw.extend_from_slice(&buf[..plain]);
                self.input.consume(plain);
                self.bytes += plain as u64;
                *size += plain;
                if *size > MAX_RECORD {
                    return Err(Error::invalid(format!(
                        "line {line}: record too large; check for an unclosed quote"
                    )));
                }
                continue;
            }
            match self.peek()? {
                None if inside => {
                    return Err(Error::invalid(format!("line {line}: unclosed quote")));
                }
                None => break false,
                Some(b'"') if inside => {
                    self.take();
                    if self.peek()? == Some(b'"') {
                        self.take();
                        raw.push(b'"');
                    } else {
                        inside = false;
                    }
                }
                Some(b'\n') => {
                    self.take();
                    self.line += 1;
                    if !inside {
                        break false;
                    }
                    raw.push(b'\n');
                }
                Some(b'\r') => {
                    self.take();
                    if self.peek()? == Some(b'\n') {
                        self.take();
                    }
                    self.line += 1;
                    break false;
                }
                Some(_) => {
                    self.take();
                    break true;
                }
            }
        };
        Ok((
            Field {
                text: decode(raw),
                quoted,
            },
            more,
        ))
    }
}

pub(crate) fn delimiter_byte(text: &str) -> Result<u8> {
    match text.as_bytes() {
        _ if text == "\\t" => Ok(b'\t'),
        [b] if b.is_ascii() && !matches!(b, b'"' | b'\n' | b'\r') => Ok(*b),
        _ => Err(Error::invalid(
            "the CSV delimiter must be a single ASCII character",
        )),
    }
}

/// Complete records from the start of the file.
fn sample(bytes: &[u8], whole: bool, delimiter: u8) -> Result<Vec<Record>> {
    let mut reader = Reader::new(bytes, delimiter);
    let mut out = Vec::new();
    while out.len() <= PREVIEW_ROWS {
        match reader.next() {
            Ok(Some(r)) => out.push(r),
            Ok(None) => {
                // The last record of the sample may be cut off.
                if !whole && out.len() > 1 {
                    out.pop();
                }
                break;
            }
            Err(_) if !whole && !out.is_empty() => break,
            Err(e) => return Err(e),
        }
    }
    out.truncate(PREVIEW_ROWS);
    Ok(out)
}

fn detect(bytes: &[u8], whole: bool) -> u8 {
    let score = |d: u8| {
        let Ok(records) = sample(bytes, whole, d) else {
            return (0, 0);
        };
        let width = records.first().map_or(0, |r| r.fields.len());
        if width < 2 {
            return (0, 0);
        }
        // Consistency first; then, more columns.
        let same = records.iter().filter(|r| r.fields.len() == width).count();
        (same * 100 / records.len(), width)
    };
    let mut best = (b',', (0, 0));
    for d in *b",;\t|" {
        let s = score(d);
        if s > best.1 {
            best = (d, s);
        }
    }
    best.0
}

/// First lines of the file, with the given or detected delimiter.
pub async fn preview(path: &Path, delimiter: Option<&str>) -> Result<CsvPreview> {
    let path = path.to_owned();
    let delimiter = delimiter.map(delimiter_byte).transpose()?;
    let work = move || {
        let file = std::fs::File::open(&path)?;
        let whole = file.metadata()?.len() <= SAMPLE_BYTES as u64;
        let mut bytes = Vec::new();
        file.take(SAMPLE_BYTES as u64).read_to_end(&mut bytes)?;
        let delimiter = delimiter.unwrap_or_else(|| detect(&bytes, whole));
        let rows = sample(&bytes, whole, delimiter)?;
        Ok(CsvPreview {
            delimiter: char::from(delimiter).to_string(),
            rows: rows
                .into_iter()
                .map(|r| r.fields.into_iter().map(|f| f.text).collect())
                .collect(),
        })
    };
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| Error::internal("CSV reader stopped"))?
}

/// Writes a field: NULL is left empty and an empty string is quoted, so that the round trip is
/// exact.
pub(crate) fn write_field(out: &mut String, value: Option<&str>) {
    let Some(v) = value else { return };
    let edge = v.starts_with([' ', '\t']) || v.ends_with([' ', '\t']);
    if v.is_empty() || edge || v.contains([',', ';', '"', '\n', '\r', '\t']) {
        out.push('"');
        out.push_str(&v.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &[u8], d: u8) -> Result<Vec<Vec<(String, bool)>>> {
        let mut r = Reader::new(s, d);
        let mut out = Vec::new();
        while let Some(x) = r.next()? {
            out.push(x.fields.into_iter().map(|f| (f.text, f.quoted)).collect());
        }
        Ok(out)
    }
    fn texts(s: &str, d: u8) -> Vec<Vec<String>> {
        read(s.as_bytes(), d)
            .unwrap()
            .into_iter()
            .map(|r| r.into_iter().map(|f| f.0).collect())
            .collect()
    }

    #[test]
    fn parses_the_usual_shapes() {
        assert_eq!(texts("a,b\n1,2", b','), [["a", "b"], ["1", "2"]]);
        assert_eq!(texts("a,b\r\n1,2\r\n", b','), [["a", "b"], ["1", "2"]]);
        assert_eq!(texts("a,b\r1,2\r", b','), [["a", "b"], ["1", "2"]]);
        assert_eq!(
            texts("\"x\"\"y\",\"l1\nl2,\"\n\n,", b','),
            [["x\"y", "l1\nl2,"], ["", ""]]
        );
        assert_eq!(texts("\u{feff}é;b", b';'), [["é", "b"]]);
        assert_eq!(texts("a\"b,c", b','), [["a\"b", "c"]]);
        assert!(texts("", b',').is_empty());
    }

    #[test]
    fn keeps_quoting_lines_and_errors() {
        let r = read(b"\"\",,x", b',').unwrap();
        assert_eq!(
            r[0],
            [
                (String::new(), true),
                (String::new(), false),
                ("x".into(), false)
            ]
        );
        let mut reader = Reader::new(&b"\"a\nb\"\n\nc"[..], b',');
        assert_eq!(reader.next().unwrap().unwrap().line, 1);
        assert_eq!(reader.next().unwrap().unwrap().line, 4);
        let e = read(b"a\n\"b", b',').unwrap_err();
        assert!(e.message.contains("line 2"), "{e}");
        assert!(read(&[0xff, 0xfe, b'a', 0], b',').is_err());
    }

    #[test]
    fn windows_1252() {
        assert_eq!(read(b"a\xe7\xe3o,\x80", b',').unwrap()[0][0].0, "ação");
        assert_eq!(read(b"a\xe7\xe3o,\x80", b',').unwrap()[0][1].0, "€");
    }

    #[test]
    fn detects_delimiters() {
        assert_eq!(detect(b"a;b;c\n1,5;2;3\n", true), b';');
        assert_eq!(detect(b"a,b\n1,2\n", true), b',');
        assert_eq!(detect(b"a\tb\n1\t2\n", true), b'\t');
        assert_eq!(detect(b"a|b\n1|2\n", true), b'|');
        assert_eq!(detect(b"single\n1\n", true), b',');
        assert_eq!(detect(b"\"a;b;c\",d\n\"x;y\",z\n", true), b',');
        assert!(delimiter_byte("ab").is_err() && delimiter_byte("\"").is_err());
    }

    #[test]
    fn writer_round_trips() {
        for v in [
            Some(""),
            None,
            Some("a,b"),
            Some("a\"b"),
            Some("x\r\ny"),
            Some(" x "),
            Some("é"),
        ] {
            let mut s = String::new();
            write_field(&mut s, v);
            s.push_str(",end\n");
            let f = &read(s.as_bytes(), b',').unwrap()[0][0];
            let back = if f.0.is_empty() && !f.1 {
                None
            } else {
                Some(f.0.as_str())
            };
            assert_eq!(back, v);
        }
    }
}
