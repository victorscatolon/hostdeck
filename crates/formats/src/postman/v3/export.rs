//! A whole document as a folder of files.
use super::write::{Out, compact, number};
use super::*;
use crate::yaml::{self, Quote};
use std::collections::BTreeMap;

/// Space between neighbours, so that one more fits without touching the others.
const STEP: f64 = 1000.0;

#[derive(Default)]
struct Children<'a> {
    folders: Vec<&'a ApiFolder>,
    requests: Vec<&'a ApiRequest>,
}

struct Exporter<'a> {
    options: &'a WriteOptions,
    children: BTreeMap<Option<&'a str>, Children<'a>>,
    examples: BTreeMap<&'a str, Vec<&'a ApiExample>>,
    notes: Notes,
    files: Vec<OutFile>,
}

fn file(path: String, value: &Value) -> OutFile {
    OutFile {
        path,
        data: yaml::write_document(value, Quote::Double).into_bytes(),
    }
}

impl<'a> Exporter<'a> {
    /// The notes of a record go under its name.
    fn write(&mut self, name: &str, make: impl FnOnce(&mut Out) -> Value) -> Value {
        let mut out = Out::export(self.options);
        self.notes.enter(name);
        let value = make(&mut out);
        for note in out.notes.into_list() {
            self.notes.add(note.level, note.code, note.detail);
        }
        self.notes.leave();
        value
    }

    fn folder(&mut self, path: &str, id: Option<&'a str>, depth: usize) {
        // Taken out, so that a cycle of folders ends.
        let Some(children) = self.children.remove(&id) else {
            return;
        };
        if depth > MAX_FOLDER_DEPTH {
            self.notes.skipped(ApiNoteCode::InvalidPart, "folder");
            return;
        }
        let folders = children
            .folders
            .into_iter()
            .map(|f| (f.sort, Some(f), None));
        let requests = children
            .requests
            .into_iter()
            .map(|r| (r.sort, None, Some(r)));
        let mut nodes: Vec<_> = folders.chain(requests).collect();
        nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut folder_names, mut request_names) = (Names::default(), Names::default());
        for (i, (_, folder, request)) in nodes.into_iter().enumerate() {
            let order = number((i as f64 + 1.0) * STEP);
            if let Some(f) = folder {
                let inner = folder_path(path, &f.name, &mut folder_names);
                let name = inner.rsplit('/').next().unwrap_or_default();
                let value = self.write(&f.name, |out| out.folder(f, name, None));
                let mut value = compact(restored(value, &f.extra), None);
                value["order"] = order;
                self.files.push(file(definition_path(&inner), &value));
                self.notes.enter(&f.name);
                self.folder(&inner, Some(&f.id), depth + 1);
                self.notes.leave();
            } else if let Some(r) = request {
                let path = request_path(path, &r.name, &mut request_names);
                self.request(r, &path, order);
            }
        }
    }

    fn request(&mut self, r: &'a ApiRequest, path: &str, order: Value) {
        let name = stem(path);
        let before = r
            .extra
            .get(EXTRA)
            .and_then(|e| e.get("kind")?.as_str())
            .and_then(Kind::named);
        let kind = Kind::of(r, before);
        let value = self.write(&r.name, |out| out.request(r, kind, name, None));
        let mut value = compact(restored(value, &r.extra), None);
        let examples = match self.options.examples {
            true => self.examples.remove(r.id.as_str()).unwrap_or_default(),
            false => Vec::new(),
        };
        if !examples.is_empty() {
            value["examples"] = format!("./.resources/{name}.resources/examples").into();
        }
        value["order"] = order;
        self.files.push(file(path.to_owned(), &value));
        let mut names = Names::default();
        for (i, e) in examples.into_iter().enumerate() {
            let path = example_path(path, &e.name, &mut names);
            let mut value = self.write(&r.name, |out| out.example(e, stem(&path)));
            if !e.extra.contains_key(EXTRA) && r.kind == ApiRequestKind::Http {
                let response = value["response"].take();
                value["request"] = Out::export(&WriteOptions::default()).original(r);
                if let Some(map) = value.as_object_mut() {
                    map.shift_remove("response");
                }
                value["response"] = response;
            }
            let mut value = compact(restored(value, &e.extra), None);
            value["order"] = number((i as f64 + 1.0) * STEP);
            self.files.push(file(path, &value));
        }
    }
}

pub fn write_document(
    doc: &Document,
    options: &WriteOptions,
) -> Result<(Vec<OutFile>, Vec<ApiConversionNote>)> {
    let ids: std::collections::HashSet<&str> = doc.folders.iter().map(|f| f.id.as_str()).collect();
    let known = |id: &'_ Option<String>| id.as_deref().is_some_and(|id| ids.contains(id));
    let mut children: BTreeMap<Option<&str>, Children<'_>> = BTreeMap::new();
    for f in &doc.folders {
        let parent = f.parent_id.as_deref().filter(|_| known(&f.parent_id));
        children.entry(parent).or_default().folders.push(f);
    }
    for r in &doc.requests {
        let parent = r.folder_id.as_deref().filter(|_| known(&r.folder_id));
        children.entry(parent).or_default().requests.push(r);
    }
    let mut examples: BTreeMap<&str, Vec<&ApiExample>> = BTreeMap::new();
    for e in &doc.examples {
        examples.entry(&e.request_id).or_default().push(e);
    }
    for list in examples.values_mut() {
        list.sort_by(|a, b| a.sort.total_cmp(&b.sort));
    }
    let mut exporter = Exporter {
        options,
        children,
        examples,
        notes: Notes::default(),
        files: Vec::new(),
    };
    let mut roots = Names::default();
    // Next to the collection.
    for reserved in ["environments", "globals"] {
        roots.taken(reserved);
    }
    if let Some(c) = &doc.collection {
        let root = roots.unique(&c.name);
        let mut out = Out::export(options);
        let value = restored(out.collection(c, "", None), &c.extra);
        exporter.notes = std::mem::take(&mut out.notes);
        exporter
            .files
            .push(file(definition_path(&root), &compact(value, None)));
        exporter.folder(&root, None, 0);
    }
    let mut names = Names::default();
    for env in &doc.environments {
        // Globals always say if they are enabled; the others, only when they are not.
        let value = exporter.write(&env.name, |out| out.environment(env, env.global));
        let folder = if env.global {
            "globals"
        } else {
            "environments"
        };
        let path = environment_path(folder, &env.name, env.global, &mut names);
        exporter
            .files
            .push(file(path, &restored(value, &env.extra)));
    }
    if exporter.files.is_empty() {
        return Err(Error::invalid("there is nothing to export"));
    }
    Ok((exporter.files, exporter.notes.into_list()))
}
