//! Graph of links, tags and properties of a notebook.
use crate::frontmatter::Value;
use crate::index::Index;
use crate::links::ItemId;
use crate::search::Query;
use portopus_core::notes::*;
use portopus_core::{Error, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Property values offered as suggestions.
const MAX_VALUES: usize = 1000;

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Item(ItemId),
    /// In lowercase.
    Tag(String),
    Unresolved(String),
}

#[derive(Default)]
struct Builder {
    nodes: Vec<NoteGraphNode>,
    positions: HashMap<Key, u32>,
    edges: BTreeSet<(u32, u32)>,
}

impl Builder {
    fn node(&mut self, key: Key, new: impl FnOnce() -> NoteGraphNode) -> u32 {
        *self.positions.entry(key).or_insert_with(|| {
            self.nodes.push(new());
            self.nodes.len() as u32 - 1
        })
    }
    fn edge(&mut self, a: u32, b: u32) {
        if a != b {
            self.edges.insert((a.min(b), a.max(b)));
        }
    }
    /// Keeps only the marked nodes, with new positions.
    fn retain(self, keep: &[bool]) -> NoteGraph {
        let mut positions = Vec::with_capacity(keep.len());
        let mut next = 0;
        for keep in keep {
            positions.push(keep.then_some(next));
            next += u32::from(*keep);
        }
        let at = |i: u32| positions.get(i as usize).copied().flatten();
        NoteGraph {
            nodes: self
                .nodes
                .into_iter()
                .zip(keep)
                .filter(|(_, keep)| **keep)
                .map(|(node, _)| node)
                .collect(),
            edges: self
                .edges
                .into_iter()
                .filter_map(|(a, b)| Some((at(a)?, at(b)?)))
                .collect(),
        }
    }
}

pub fn graph(index: &Index, notebook: &str, options: &NoteGraphOptions) -> Result<NoteGraph> {
    index.notebook(notebook)?;
    let query = Query::parse(&options.query)?;
    let names = index.names(notebook);
    let center = options.center.as_deref();
    if center.is_some_and(|c| names.get(&ItemId::note(c)).is_none()) {
        return Err(Error::not_found("note"));
    }

    let mut notes: Vec<_> = index
        .notes_of(notebook)
        .map(|n| (names.path(&ItemId::note(&n.note.id)), n))
        .filter(|(path, n)| {
            center == Some(&n.note.id) || query.as_ref().is_none_or(|q| q.matches(n, path))
        })
        .collect();
    notes.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = Builder::default();
    for (path, data) in &notes {
        let id = ItemId::note(&data.note.id);
        out.node(Key::Item(id), || NoteGraphNode {
            id: data.note.id.clone(),
            kind: NoteGraphKind::Note,
            label: data.note.name.clone(),
            path: path.clone(),
        });
    }
    if options.files {
        let mut files: Vec<_> = names
            .items()
            .filter(|(id, _)| id.file)
            .map(|(id, item)| (names.path(id), id, item))
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        for (path, id, item) in files {
            out.node(Key::Item(id.clone()), || NoteGraphNode {
                id: id.id.to_string(),
                kind: NoteGraphKind::File,
                label: item.file_name.clone(),
                path,
            });
        }
    }
    for (_, data) in &notes {
        let id = ItemId::note(&data.note.id);
        let Some(&from) = out.positions.get(&Key::Item(id)) else {
            continue;
        };
        for link in data.parsed.links.iter().filter(|l| !l.path.is_empty()) {
            let to = match names.resolve(data.note.folder_id.as_deref(), &link.path) {
                Some(id) => out.positions.get(&Key::Item(id.clone())).copied(),
                None if options.unresolved => {
                    let key = Key::Unresolved(link.path.to_lowercase());
                    Some(out.node(key, || NoteGraphNode {
                        id: link.path.clone(),
                        kind: NoteGraphKind::Unresolved,
                        label: link.path.clone(),
                        path: link.path.clone(),
                    }))
                }
                None => None,
            };
            if let Some(to) = to {
                out.edge(from, to);
            }
        }
        if options.tags {
            for tag in &data.parsed.tags {
                let to = out.node(Key::Tag(tag.to_lowercase()), || NoteGraphNode {
                    id: tag.clone(),
                    kind: NoteGraphKind::Tag,
                    label: format!("#{tag}"),
                    path: String::new(),
                });
                out.edge(from, to);
            }
        }
    }

    let center = center
        .and_then(|c| out.positions.get(&Key::Item(ItemId::note(c))))
        .copied();
    let keep = match center {
        Some(center) => near(&out, center, options.depth),
        None if options.orphans => vec![true; out.nodes.len()],
        None => {
            let mut linked = vec![false; out.nodes.len()];
            for (a, b) in &out.edges {
                for i in [a, b] {
                    if let Some(linked) = linked.get_mut(*i as usize) {
                        *linked = true;
                    }
                }
            }
            linked
        }
    };
    Ok(out.retain(&keep))
}

/// Up to `depth` links away, in any direction.
fn near(graph: &Builder, center: u32, depth: u32) -> Vec<bool> {
    let mut neighbours: HashMap<u32, Vec<u32>> = HashMap::new();
    for (a, b) in &graph.edges {
        neighbours.entry(*a).or_default().push(*b);
        neighbours.entry(*b).or_default().push(*a);
    }
    let mut keep = vec![false; graph.nodes.len()];
    let mut frontier = vec![center];
    for step in 0..=depth {
        let mut next = Vec::new();
        for node in frontier {
            let Some(seen) = keep.get_mut(node as usize).filter(|k| !**k) else {
                continue;
            };
            *seen = true;
            if step < depth {
                next.extend(neighbours.get(&node).into_iter().flatten());
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    keep
}

/// Notes of each tag; a nested one counts also for the tags above it.
pub fn tags(index: &Index, notebook: &str) -> Vec<NoteTag> {
    let mut counts: BTreeMap<String, NoteTag> = BTreeMap::new();
    let mut notes: Vec<_> = index.notes_of(notebook).collect();
    // The spelling shown must not depend on the order of the map.
    notes.sort_by(|a, b| a.note.id.cmp(&b.note.id));
    for data in notes {
        let mut seen = HashSet::new();
        for tag in &data.parsed.tags {
            let ends = tag.match_indices('/').map(|(i, _)| i).chain([tag.len()]);
            for name in ends.filter(|end| *end > 0).map(|end| &tag[..end]) {
                let key = name.to_lowercase();
                if seen.insert(key.clone()) {
                    counts
                        .entry(key)
                        .or_insert_with(|| NoteTag {
                            name: name.to_owned(),
                            count: 0,
                        })
                        .count += 1;
                }
            }
        }
    }
    counts.into_values().collect()
}

/// Same names as `Notebook::property_types`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    List,
    Number,
    Checkbox,
    Date,
    DateTime,
}

fn guess(value: &Value) -> Option<Kind> {
    match value {
        Value::Null => None,
        Value::Bool(_) => Some(Kind::Checkbox),
        Value::Number(_) => Some(Kind::Number),
        Value::List(_) => Some(Kind::List),
        Value::Map(_) => Some(Kind::Text),
        Value::Text(text) => Some(match text.split_once(['T', ' ']) {
            Some((date, time)) if is_date(date) && is_time(time) => Kind::DateTime,
            None if is_date(text) => Kind::Date,
            _ => Kind::Text,
        }),
    }
}

fn is_date(text: &str) -> bool {
    matches!(text.as_bytes(), [a, b, c, d, b'-', e, f, b'-', g, h]
        if [a, b, c, d, e, f, g, h].iter().all(|b| b.is_ascii_digit()))
}

fn is_time(text: &str) -> bool {
    matches!(text.as_bytes(), [a, b, b':', c, d, ..]
        if [a, b, c, d].iter().all(|b| b.is_ascii_digit()))
}

pub fn properties(index: &Index, notebook: &str) -> Result<Vec<NoteProperty>> {
    let declared: HashMap<String, &String> = index
        .notebook(notebook)?
        .property_types
        .iter()
        .map(|(k, v)| (k.to_lowercase(), v))
        .collect();
    let mut found: BTreeMap<String, (NoteProperty, Option<Kind>)> = BTreeMap::new();
    let mut notes: Vec<_> = index.notes_of(notebook).collect();
    notes.sort_by(|a, b| a.note.id.cmp(&b.note.id));
    for (name, value) in notes.iter().flat_map(|n| &n.parsed.properties) {
        let (property, kind) = found.entry(name.to_lowercase()).or_insert_with(|| {
            let property = NoteProperty {
                name: name.clone(),
                kind: String::new(),
                count: 0,
            };
            (property, None)
        });
        property.count += 1;
        *kind = match (*kind, guess(value)) {
            (old, None) => old,
            (None, new) => new,
            (Some(a), Some(b)) if a == b => Some(a),
            (Some(Kind::Date | Kind::DateTime), Some(Kind::Date | Kind::DateTime)) => {
                Some(Kind::DateTime)
            }
            (Some(Kind::List), _) | (_, Some(Kind::List)) => Some(Kind::List),
            _ => Some(Kind::Text),
        };
    }
    Ok(found
        .into_iter()
        .map(|(key, (mut property, kind))| {
            property.kind = match (declared.get(&key), key.as_str()) {
                (Some(kind), _) => (*kind).clone(),
                (None, "tags" | "tag") => "tags".into(),
                (None, "aliases" | "alias" | "cssclasses") => "list".into(),
                _ => match kind {
                    Some(Kind::List) => "list",
                    Some(Kind::Number) => "number",
                    Some(Kind::Checkbox) => "checkbox",
                    Some(Kind::Date) => "date",
                    Some(Kind::DateTime) => "datetime",
                    Some(Kind::Text) | None => "text",
                }
                .into(),
            };
            property
        })
        .collect())
}

/// The most used first.
pub fn property_values(index: &Index, notebook: &str, name: &str) -> Vec<String> {
    fn add(value: &Value, counts: &mut HashMap<String, u32>) {
        let text = match value {
            Value::Text(t) => t.trim().to_owned(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::List(items) => return items.iter().for_each(|v| add(v, counts)),
            Value::Null | Value::Map(_) => return,
        };
        if !text.is_empty() {
            *counts.entry(text).or_default() += 1;
        }
    }
    let name = name.to_lowercase();
    if matches!(name.as_str(), "tags" | "tag") {
        return tags(index, notebook).into_iter().map(|t| t.name).collect();
    }
    let mut counts = HashMap::new();
    for data in index.notes_of(notebook) {
        if let Some(value) = crate::search::find_property(&data.parsed.properties, &name) {
            add(value, &mut counts);
        }
    }
    let mut out: Vec<_> = counts.into_iter().collect();
    out.sort_by(|(a, m), (b, n)| n.cmp(m).then_with(|| a.cmp(b)));
    out.truncate(MAX_VALUES);
    out.into_iter().map(|(text, _)| text).collect()
}
