//! `$ref`: other files are brought into the document first, so everything later is a pointer in it.
use crate::assemble::{Assembly, text};
use portopus_core::api::{ApiNoteCode, ApiNoteLevel};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::Path;

/// Where the documents of other files are kept inside the main one.
pub(super) const FILES: &str = "x-portopus-files";
const MAX_FILES: usize = 500;
const MAX_CHAIN: usize = 32;
/// Deeper than any document that can be read from a file.
const MAX_DEPTH: usize = 512;

pub(super) fn escape(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

pub(crate) fn percent_decode(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(a), Some(b)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            )
        {
            out.push((a * 16 + b) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// Follows pointers of a document that is already complete.
pub(crate) struct Resolver<'a> {
    pub root: &'a Value,
    anchors: HashMap<String, &'a Value>,
}

impl<'a> Resolver<'a> {
    pub fn new(root: &'a Value) -> Self {
        let mut anchors = HashMap::new();
        collect_anchors(root, 0, &mut anchors);
        Self { root, anchors }
    }

    pub fn find(&self, reference: &str) -> Option<&'a Value> {
        let fragment = reference.strip_prefix('#')?;
        if fragment.is_empty() {
            return Some(self.root);
        }
        if !fragment.starts_with('/') {
            return self.anchors.get(fragment).copied();
        }
        self.root
            .pointer(&percent_decode(fragment))
            .or_else(|| self.root.pointer(fragment))
    }

    /// Follows `$ref` up to something that is not one. `None` if it leads nowhere.
    pub fn resolve(&self, value: &'a Value) -> Option<&'a Value> {
        let mut at = value;
        for _ in 0..MAX_CHAIN {
            match reference(at) {
                Some(r) => at = self.find(r)?,
                None => return Some(at),
            }
        }
        None
    }

    /// As [`Self::at`], for a copy of a part of the document.
    pub fn at_loose(&self, value: &Value) -> &'a Value {
        reference(value)
            .and_then(|r| self.resolve(self.find(r)?))
            .unwrap_or(&Value::Null)
    }

    /// The value with its `$ref` followed, or nothing at all.
    pub fn at(&self, value: &'a Value) -> &'a Value {
        self.resolve(value).unwrap_or(&Value::Null)
    }
}

pub(crate) fn reference(value: &Value) -> Option<&str> {
    let o = value.as_object()?;
    o.get("$ref")
        .or_else(|| o.get("$dynamicRef"))
        .and_then(Value::as_str)
}

fn collect_anchors<'a>(value: &'a Value, depth: usize, out: &mut HashMap<String, &'a Value>) {
    if depth > MAX_DEPTH {
        return;
    }
    match value {
        Value::Object(o) => {
            for key in ["$anchor", "$dynamicAnchor"] {
                if let Some(name) = o.get(key).and_then(Value::as_str) {
                    out.entry(name.to_owned()).or_insert(value);
                }
            }
            o.values().for_each(|v| collect_anchors(v, depth + 1, out));
        }
        Value::Array(a) => a.iter().for_each(|v| collect_anchors(v, depth + 1, out)),
        _ => {}
    }
}

/// Pointer to the schema with an `$anchor`.
fn anchor_pointer(value: &Value, name: &str, depth: usize) -> Option<String> {
    if depth > MAX_DEPTH {
        return None;
    }
    match value {
        Value::Object(o) => {
            if ["$anchor", "$dynamicAnchor"]
                .iter()
                .any(|k| o.get(*k).and_then(Value::as_str) == Some(name))
            {
                return Some(String::new());
            }
            o.iter().find_map(|(k, v)| {
                anchor_pointer(v, name, depth + 1).map(|p| format!("/{}{p}", escape(k)))
            })
        }
        Value::Array(a) => a
            .iter()
            .enumerate()
            .find_map(|(i, v)| anchor_pointer(v, name, depth + 1).map(|p| format!("/{i}{p}"))),
        _ => None,
    }
}

/// Where the document is, to find its neighbours.
pub(super) struct Origin<'a> {
    pub path: Option<&'a Path>,
    pub follow: bool,
}

struct Loader {
    dir: Option<std::path::PathBuf>,
    follow: bool,
    main: String,
    own: String,
    files: BTreeMap<String, Value>,
    queue: Vec<String>,
    bytes: u64,
    notes: Vec<String>,
}

/// Brings the referenced files into `root`. True if it changed.
pub(super) fn bundle(root: &mut Value, origin: &Origin, out: &mut Assembly) -> bool {
    let dir = origin
        .path
        .and_then(Path::parent)
        .map(|p| {
            if p.as_os_str().is_empty() {
                Path::new(".")
            } else {
                p
            }
        })
        .and_then(|p| std::fs::canonicalize(p).ok());
    let mut l = Loader {
        dir,
        follow: origin.follow,
        main: origin
            .path
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        own: text(root, "$self").to_owned(),
        files: BTreeMap::new(),
        queue: Vec::new(),
        bytes: 0,
        notes: Vec::new(),
    };
    let mut changed = l.rewrite(root, None, 0);
    while let Some(name) = l.queue.pop() {
        if let Some(mut value) = l.files.remove(&name) {
            // Present while it is rewritten, so that a cycle does not load it again.
            l.files.insert(name.clone(), Value::Null);
            l.rewrite(&mut value, Some(&name), 0);
            l.files.insert(name, value);
        }
    }
    let files: Map<String, Value> = l.files.into_iter().collect();
    if !files.is_empty() {
        changed = true;
        // Anchors of other files could only be looked up now.
        let mut anchored = Vec::new();
        find_anchored(root, 0, &mut anchored);
        files
            .values()
            .for_each(|v| find_anchored(v, 0, &mut anchored));
        let mut to = HashMap::new();
        for r in anchored {
            if let Some((file, name)) = split_anchor(&r)
                && let Some(value) = files.get(&file)
                && let Some(p) = anchor_pointer(value, &name, 0)
            {
                to.insert(r, format!("#/{FILES}/{}{p}", escape(&file)));
            }
        }
        let mut files = Value::Object(files);
        if !to.is_empty() {
            replace_refs(root, &to, 0);
            replace_refs(&mut files, &to, 0);
        }
        if let Some(o) = root.as_object_mut() {
            o.insert(FILES.into(), files);
        }
    }
    for n in l.notes {
        out.note(ApiNoteLevel::Lossy, ApiNoteCode::ExternalRef, "", n);
    }
    changed
}

/// `#/x-portopus-files/<file>#<anchor>`, which only exists while bundling.
fn split_anchor(reference: &str) -> Option<(String, String)> {
    let rest = reference.strip_prefix("#/")?.strip_prefix(FILES)?;
    let (file, anchor) = rest.strip_prefix('/')?.split_once('#')?;
    Some((
        file.replace("~1", "/").replace("~0", "~"),
        anchor.to_owned(),
    ))
}

fn find_anchored(value: &Value, depth: usize, out: &mut Vec<String>) {
    if depth > MAX_DEPTH {
        return;
    }
    match value {
        Value::Object(o) => {
            if let Some(Value::String(r)) = o.get("$ref")
                && split_anchor(r).is_some()
            {
                out.push(r.clone());
            }
            o.values().for_each(|v| find_anchored(v, depth + 1, out));
        }
        Value::Array(a) => a.iter().for_each(|v| find_anchored(v, depth + 1, out)),
        _ => {}
    }
}
fn replace_refs(value: &mut Value, to: &HashMap<String, String>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    match value {
        Value::Object(o) => {
            if let Some(Value::String(r)) = o.get_mut("$ref")
                && let Some(new) = to.get(r)
            {
                *r = new.clone();
            }
            o.values_mut().for_each(|v| replace_refs(v, to, depth + 1));
        }
        Value::Array(a) => a.iter_mut().for_each(|v| replace_refs(v, to, depth + 1)),
        _ => {}
    }
}

impl Loader {
    /// `file` is the one `value` came from; `None` is the main document.
    fn rewrite(&mut self, value: &mut Value, file: Option<&str>, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        match value {
            Value::Object(o) => {
                let mut changed = false;
                if let Some(Value::String(r)) = o.get_mut("$ref")
                    && let Some(new) = self.target(r, file)
                {
                    changed = new != *r;
                    *r = new;
                }
                for v in o.values_mut() {
                    changed |= self.rewrite(v, file, depth + 1);
                }
                changed
            }
            Value::Array(a) => {
                let mut changed = false;
                for v in a {
                    changed |= self.rewrite(v, file, depth + 1);
                }
                changed
            }
            _ => false,
        }
    }

    fn target(&mut self, reference: &str, file: Option<&str>) -> Option<String> {
        let (address, fragment) = reference.split_once('#').unwrap_or((reference, ""));
        let inside = |name: Option<&str>| match name {
            None => format!("#{fragment}"),
            // An anchor is found later, when every file is here.
            Some(f) if !fragment.is_empty() && !fragment.starts_with('/') => {
                format!("#/{FILES}/{}#{fragment}", escape(f))
            }
            Some(f) => format!("#/{FILES}/{}{fragment}", escape(f)),
        };
        if address.is_empty() || (!self.own.is_empty() && address == self.own) {
            return Some(inside(if address.is_empty() { file } else { None }));
        }
        let address = percent_decode(address);
        // The name in the notes says what is missing, without the fragment.
        let Some(name) = neighbour(&address, file) else {
            self.notes.push(address);
            return None;
        };
        if name == self.main {
            return Some(inside(None));
        }
        if !self.files.contains_key(&name) {
            match self.load(&name) {
                Some(v) => {
                    self.files.insert(name.clone(), v);
                    self.queue.push(name.clone());
                }
                None => {
                    self.notes.push(name);
                    return None;
                }
            }
        }
        Some(inside(Some(&name)))
    }

    fn load(&mut self, name: &str) -> Option<Value> {
        let dir = self.dir.as_ref().filter(|_| self.follow)?;
        if self.files.len() >= MAX_FILES {
            return None;
        }
        // A link must not lead out of the folder either.
        let path = std::fs::canonicalize(dir.join(name)).ok()?;
        if !path.starts_with(dir) || !path.is_file() {
            return None;
        }
        let left = crate::MAX_FILE.saturating_sub(self.bytes);
        let mut text = String::new();
        std::fs::File::open(&path)
            .ok()?
            .take(left + 1)
            .read_to_string(&mut text)
            .ok()?;
        self.bytes += text.len() as u64;
        if text.len() as u64 > left {
            return None;
        }
        super::parse(&text).ok()
    }
}

/// Path of a neighbouring file relative to the folder of the main document, or `None` if it leaves
/// it, is absolute or is an address. Nothing is read to find out: on Windows, only looking at
/// `\\server\share` already sends credentials.
fn neighbour(address: &str, from: Option<&str>) -> Option<String> {
    if address.contains([':', '\\', '\0', '?', '*']) || address.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = from
        .and_then(|f| f.rsplit_once('/'))
        .map(|(dir, _)| dir.split('/').collect())
        .unwrap_or_default();
    for p in address.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}
