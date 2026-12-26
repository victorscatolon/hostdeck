//! Damaged files give an error or a document, never a panic nor a long wait.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::api::ApiFormat;
use portopus_formats::postman::v3;
use portopus_formats::{Document, Input, ReadOptions, WriteOptions, curl, read, write};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Always the same sequence, so that a failure happens again.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
}

/// `PORTOPUS_ROUNDS=5000` for a longer run.
fn rounds() -> usize {
    let rounds = std::env::var("PORTOPUS_ROUNDS").ok();
    rounds.and_then(|r| r.parse().ok()).unwrap_or(60)
}

fn fixtures(folder: &str) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut left = vec![
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(folder),
    ];
    while let Some(folder) = left.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else if path.extension().is_some_and(|e| e == "json" || e == "yaml") {
                let text = std::fs::read_to_string(&path).unwrap();
                out.push((path, text));
            }
        }
    }
    out.sort();
    assert!(!out.is_empty());
    out
}

const PIECES: &[&str] = &[
    "{",
    "}",
    "[",
    "]",
    "\"",
    "'",
    "\\",
    ",",
    ":",
    "\n",
    "\n  ",
    "- ",
    "null",
    "true",
    "-1",
    "1e999",
    "{{",
    "}}",
    "{{a}}",
    "&a ",
    "*a",
    "<<: ",
    "? ",
    "|\n",
    ">-\n",
    "!!binary ",
    "%",
    "%zz",
    "$(",
    "`",
    "^",
    "--data ",
    "-F ",
    "@",
    "\u{0}",
    "\u{feff}",
    "\u{2028}",
    "é",
    "🚀",
    "../",
    "://",
    "?",
    "&",
    "=",
    "#",
    "---\n",
    "$kind: http-request\n",
    "\r\n",
];

fn damage(text: &str, random: &mut Random) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    for _ in 0..=random.below(4) {
        let at = random.below(chars.len() + 1);
        let end = (at + random.below(40)).min(chars.len());
        match random.below(5) {
            0 => drop(chars.drain(at..end)),
            1 => {
                let copy = chars[at..end].to_vec();
                let to = random.below(chars.len() + 1);
                chars.splice(to..to, copy);
            }
            2 => chars.truncate(at.max(1)),
            _ => {
                let piece = PIECES[random.below(PIECES.len())];
                chars.splice(at..at, piece.chars());
            }
        }
    }
    chars.into_iter().collect()
}

/// Valid JSON where some values are of another type.
fn confuse(value: &mut Value, random: &mut Random) {
    if random.below(25) == 0 {
        *value = match random.below(9) {
            0 => Value::Null,
            1 => json!([]),
            2 => json!({}),
            3 => json!(-1),
            4 => json!(1e300),
            5 => json!(true),
            6 => json!([[null, {"key": 1}], "a"]),
            7 => json!({"key": {"key": []}, "type": 3, "raw": [1]}),
            _ => json!("{{a}}://?&=#%"),
        };
        return;
    }
    match value {
        Value::Array(list) => list.iter_mut().for_each(|v| confuse(v, random)),
        Value::Object(map) => map.values_mut().for_each(|v| confuse(v, random)),
        _ => {}
    }
}

fn timed<T>(what: &str, input: &str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = work();
    let took = start.elapsed();
    assert!(
        took < Duration::from_secs(5),
        "{what} took {took:?}:\n{input}"
    );
    out
}

/// What was read can also be written, in every format of Postman, and read again.
fn write_all(docs: &[Document]) {
    let options = WriteOptions {
        secrets: false,
        examples: true,
    };
    for doc in docs {
        for format in [
            ApiFormat::Postman20,
            ApiFormat::Postman21,
            ApiFormat::Postman3,
        ] {
            let Ok((files, _)) = write(doc, format, &options) else {
                continue;
            };
            for file in files.iter().filter(|_| format != ApiFormat::Postman3) {
                let text = String::from_utf8(file.data.clone()).unwrap();
                let back = Input::Text {
                    name: file.path.clone(),
                    text: text.clone(),
                };
                let back = read(&back, &ReadOptions::default());
                assert!(back.is_ok(), "{:?}\n{text}", back.err());
            }
        }
    }
}

fn try_text(name: &str, text: String) {
    let input = Input::Text {
        name: name.into(),
        text: text.clone(),
    };
    timed("reading", &text, || {
        if let Ok(docs) = read(&input, &ReadOptions::default()) {
            write_all(&docs);
        }
    });
}

#[test]
fn damaged_collections() {
    let mut random = Random(0x5eed);
    for (path, text) in fixtures("postman2") {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let value: Value = serde_json::from_str(&text).unwrap();
        for _ in 0..rounds() {
            try_text(&name, damage(&text, &mut random));
            let mut other = value.clone();
            let info = other["info"].take();
            confuse(&mut other, &mut random);
            if let Some(map) = other.as_object_mut() {
                map.insert("info".into(), info);
            }
            try_text(&name, other.to_string());
        }
    }
}

#[test]
fn damaged_folders() {
    let mut random = Random(0xf01d);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/postman3/collections/WorksLocal API");
    let files: Vec<_> = fixtures("postman3")
        .into_iter()
        .filter(|f| f.0.starts_with(&root))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in &files {
        let to = dir.path().join(path.strip_prefix(&root).unwrap());
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, text).unwrap();
    }
    for (path, text) in &files {
        let to = dir.path().join(path.strip_prefix(&root).unwrap());
        for _ in 0..rounds() / 3 {
            let bad = damage(text, &mut random);
            std::fs::write(&to, &bad).unwrap();
            timed("scanning", &bad, || {
                if let Ok(scan) = v3::scan(dir.path()) {
                    write_all(&[scan.document]);
                }
                let _ = read(&Input::Path(dir.path().into()), &ReadOptions::default());
            });
        }
        std::fs::write(&to, text).unwrap();
    }
}

#[test]
fn damaged_commands() {
    let commands = [
        "curl 'https://x.y/a?b=c' -H 'Accept: */*' -b 'a=1; b=2' --data-raw $'{\"a\":\"\\u00e9\\n\"}' --compressed",
        "curl -X POST -F 'a=\"x;y\";type=text/plain' -F 'f=@a.png;type=image/png' -u ana:b https://x -sSLk <<EOF\nabc\nEOF\n",
        "curl ^\"https://x/^%^41^\" ^\n  -H ^\"A: \\^\"b\\^\"^\" ^\n  --data-raw ^\"^{^\\^\"a^\\^\":1^}^\"",
        "curl.exe `\n --url \"https://x/$a\" `\n -d '{\\\"a\\\":''1''}' --next https://z",
        "curl -G -d a=b --data-urlencode 'c d=e' https://x/?z | jq . && curl https://w",
    ];
    let mut random = Random(0xc0de);
    for command in commands {
        assert!(matches!(curl::parse(command), Some(Ok(_))), "{command}");
        for _ in 0..rounds() * 20 {
            let bad = damage(command, &mut random);
            timed("parsing", &bad, || curl::parse(&bad).map(|r| r.is_ok()));
        }
    }
    // Long inputs, where a square cost would show.
    for piece in [
        "'", "\\", "^", "`", "$'", " -", "-F a=b ", "-H a:b ", "\"$(", "@",
    ] {
        let long = format!("curl https://x {}", piece.repeat(200_000 / piece.len()));
        timed("parsing", piece, || curl::parse(&long).map(|r| r.is_ok()));
    }
}
