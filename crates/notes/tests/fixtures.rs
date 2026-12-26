#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use portopus_core::notes::NoteFormat;
use portopus_notes::parse::{Link, LinkStyle, parse};
use serde_json::{Value, json};
use std::path::Path;

fn read(body: &str) -> Value {
    let parsed = parse(NoteFormat::Markdown, body);
    let line = |at: usize| body[..at].matches('\n').count() + 1;
    let is_property = |l: &&Link| matches!(l.style, LinkStyle::Property { .. });
    let link = |l: &Link| {
        json!({
            "raw": &body[l.range.clone()],
            "target": l.target(),
            "embed": l.embed,
            "line": line(l.range.start),
        })
    };
    let links = parsed.links.iter();
    let tags = |in_text: bool| -> Vec<&str> {
        let uses = parsed.tag_uses.iter();
        uses.filter(|t| t.range.is_some() == in_text)
            .map(|t| t.name.as_str())
            .collect()
    };
    json!({
        "links": links.clone().filter(|l| !is_property(l)).map(link).collect::<Vec<_>>(),
        "propertyLinks": links.filter(is_property).map(link).collect::<Vec<_>>(),
        "tags": tags(true),
        "propertyTags": tags(false),
        "headings": parsed.headings.iter()
            .map(|h| json!({ "level": h.level, "text": h.text, "line": h.line }))
            .collect::<Vec<_>>(),
        "blocks": parsed.blocks.iter()
            .map(|b| json!({ "id": b.id, "line": b.line }))
            .collect::<Vec<_>>(),
        "tasks": parsed.tasks.iter().map(|t| t.done).collect::<Vec<_>>(),
        "aliases": parsed.aliases,
    })
}

#[test]
fn fixtures_are_read_as_expected() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let update = std::env::var_os("UPDATE_FIXTURES").is_some();
    let mut count = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "md") || path.ends_with("README.md") {
            continue;
        }
        let found = read(&std::fs::read_to_string(&path).unwrap());
        let expected = path.with_extension("json");
        if update {
            let text = serde_json::to_string_pretty(&found).unwrap() + "\n";
            std::fs::write(&expected, text).unwrap();
        } else {
            let text = std::fs::read_to_string(&expected).unwrap();
            let wanted: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(found, wanted, "{}", path.display());
        }
        count += 1;
    }
    assert!(count >= 8);
}
