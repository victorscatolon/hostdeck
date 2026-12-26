//! Rewrites the links that a rename or a move would break or lead to another item. Only the path of
//! each link changes; the rest of the text stays byte for byte.
use crate::index::Index;
use crate::links::{Item, ItemId, Names, key, link_key};
use crate::parse::{Link, LinkStyle};
use portopus_core::notes::Note;
use std::collections::HashSet;
use std::fmt::Write;

/// Notes with new texts, given where everything will be.
pub fn relink(index: &Index, notebook: &str, new: &Names) -> Vec<Note> {
    let old = index.names(notebook);
    // Moved or renamed, directly or with a folder above.
    let changed: HashSet<&ItemId> = old
        .items()
        .filter(|(id, _)| old.path(id) != new.path(id))
        .map(|(id, _)| id)
        .collect();
    if changed.is_empty() {
        return Vec::new();
    }
    // A link only sees the items with its last part, so the others lead where they did.
    let keys: HashSet<String> = changed
        .iter()
        .flat_map(|id| [old.get(id), new.get(id)])
        .flatten()
        .map(|item| key(&item.file_name))
        .collect();
    let mut out = Vec::new();
    for data in index.notes_of(notebook) {
        let id = ItemId::note(&data.note.id);
        let source_changed = changed.contains(&id);
        let from = Side {
            old: data.note.folder_id.as_deref(),
            new: new.get(&id).and_then(|i| i.folder.as_deref()),
        };
        let mut edits: Vec<_> = data
            .parsed
            .links
            .iter()
            .filter(|l| !l.path.is_empty())
            .filter(|l| source_changed || keys.contains(&link_key(&l.path)))
            .filter_map(|link| {
                let target = old.resolve(from.old, &link.path)?;
                let path = new_path(&old, new, &from, link, target)?;
                let raw = data.note.body.get(link.path_range.clone())?;
                Some((link.path_range.clone(), encode(link, raw, &path)?))
            })
            .collect();
        if edits.is_empty() {
            continue;
        }
        edits.sort_by_key(|(range, _)| range.start);
        let body = &data.note.body;
        let mut text = String::with_capacity(body.len() + 64);
        let mut at = 0;
        for (range, path) in edits {
            let (Some(before), true) = (body.get(at..range.start), range.end >= range.start) else {
                continue;
            };
            text.push_str(before);
            text.push_str(&path);
            at = range.end;
        }
        text.push_str(body.get(at..).unwrap_or(""));
        if text != *body {
            out.push(Note {
                body: text,
                ..data.note.clone()
            });
        }
    }
    out
}

struct Side<'a> {
    old: Option<&'a str>,
    new: Option<&'a str>,
}

/// `None` when the link can stay as it is.
fn new_path(old: &Names, new: &Names, from: &Side, link: &Link, target: &ItemId) -> Option<String> {
    let (was, is): (&Item, &Item) = (old.get(target)?, new.get(target)?);
    let path = link.path.trim();
    let renamed = was.file_name != is.file_name;
    if !renamed && new.resolve(from.new, path) == Some(target) {
        return None;
    }
    let extension = path.to_lowercase().ends_with(".md");
    let name = if extension {
        &is.file_name
    } else {
        is.link_name()
    };
    let folder = new.folder_path(is.folder.as_deref());
    let full = if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    };
    let first = path.split('/').next().unwrap_or("");
    let folders = path.split('/').filter(|s| !s.is_empty()).count();
    let folders = folders.saturating_sub(1);
    let old_folder = old.folder_path(was.folder.as_deref());
    let whole = folders > 0 && old_folder.split('/').count() == folders;
    let keep = if whole { usize::MAX } else { folders };
    let written = if link.style == LinkStyle::CanvasFile {
        Some(full.clone())
    } else if path.starts_with('/') {
        Some(format!("/{full}"))
    } else if matches!(first, "." | "..") {
        new.relative_text(from.new, target, extension)
    } else {
        None
    };
    let text = written
        .filter(|text| new.resolve(from.new, text) == Some(target))
        .or_else(|| new.link_text(from.new, target, keep, extension))
        // A note called `a.canvas` next to a canvas `a` needs the extension.
        .or_else(|| new.link_text(from.new, target, keep, true))
        // Two items with the same path, which only the sync can create.
        .unwrap_or_else(|| format!("/{full}"));
    (text != path).then_some(text)
}

/// As the path has to be written in that kind of link. `None` when it cannot be.
fn encode(link: &Link, raw: &str, path: &str) -> Option<String> {
    let wiki = || (!path.contains(['[', ']', '|', '#', '^', '\n'])).then(|| path.to_owned());
    let text = match link.style {
        LinkStyle::Wiki => wiki()?,
        LinkStyle::Property { quote } => match quote {
            Some('\'') => wiki()?.replace('\'', "''"),
            Some(_) => wiki()?.replace('\\', "\\\\").replace('"', "\\\""),
            None => wiki()?,
        },
        LinkStyle::Markdown { angle } => {
            let ascii = !link.path.is_ascii() && raw.is_ascii();
            encode_url(path, angle, ascii)
        }
        LinkStyle::CanvasFile => path.to_owned(),
    };
    if !link.json {
        return Some(text);
    }
    let json = serde_json::to_string(&text).ok()?;
    Some(json.strip_prefix('"')?.strip_suffix('"')?.to_owned())
}

/// Escapes what would end the link or be read as something else, and what is not ASCII if the link
/// already did.
fn encode_url(path: &str, angle: bool, ascii: bool) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        let escape = match c {
            '%' | '<' | '>' | '\\' | '#' | '?' | '&' => true,
            ' ' | '(' | ')' => !angle,
            c if c.is_ascii() => c.is_ascii_control(),
            _ => ascii,
        };
        if escape {
            for byte in c.encode_utf8(&mut [0; 4]).bytes() {
                let _ = write!(out, "%{byte:02X}");
            }
        } else {
            out.push(c);
        }
    }
    out
}
