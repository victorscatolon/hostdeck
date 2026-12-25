//! A folder on disk to the value of one bundled file.
use super::{bru, from_bru};
use crate::assemble::{flag, list, text};
use crate::common::MAX_FOLDER_DEPTH;
use crate::detect::{read_text, walk};
use hostdeck_core::Result;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
struct Dir {
    folders: BTreeMap<String, Dir>,
    files: Vec<(String, PathBuf)>,
}

/// Files that could not be read, relative to the root.
type Broken = Vec<String>;

fn tree(root: &Path, extensions: &[&str]) -> Result<Dir> {
    let paths = walk(root, MAX_FOLDER_DEPTH, &|p| {
        p.extension()
            .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
    })?;
    let mut out = Dir::default();
    for path in paths {
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let mut at = &mut out;
        for part in relative.parent().into_iter().flat_map(Path::components) {
            let name = part.as_os_str().to_string_lossy().into_owned();
            at = at.folders.entry(name).or_default();
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        at.files.push((stem.into_owned(), path.clone()));
    }
    Ok(out)
}

/// How the files of a kind of folder are read.
struct Kind {
    root: &'static str,
    folder: &'static str,
    item: fn(&str, &str) -> Option<Value>,
    folder_file: fn(&str) -> Option<Value>,
    environment: fn(&str, &str) -> Option<Value>,
}

fn yaml(text: &str) -> Option<Value> {
    crate::yaml::parse(text).ok().filter(Value::is_object)
}

const YAML: Kind = Kind {
    root: "opencollection",
    folder: "folder",
    item: |text, name| {
        let mut v = yaml(text)?;
        if text_of_name(&v).is_empty() && v.get("info").is_none_or(Value::is_object) {
            v["info"]["name"] = name.into();
        }
        Some(v)
    },
    folder_file: yaml,
    environment: |text, name| {
        let mut v = yaml(text)?;
        if crate::assemble::text(&v, "name").is_empty() {
            v["name"] = name.into();
        }
        Some(v)
    },
};
const BRU: Kind = Kind {
    root: "collection",
    folder: "folder",
    item: |text, name| from_bru::request(&bru::parse(text), name),
    folder_file: |text| Some(from_bru::defaults(&bru::parse(text))),
    environment: |text, name| Some(from_bru::environment(&bru::parse(text), name)),
};

fn text_of_name(v: &Value) -> &str {
    text(v.get("info").unwrap_or(&Value::Null), "name")
}
fn sequence(v: &Value) -> f64 {
    let seq = v.get("info").and_then(|i| i.get("seq"));
    seq.and_then(Value::as_f64).unwrap_or(f64::MAX)
}

struct Loader<'a> {
    kind: &'a Kind,
    root: &'a Path,
    broken: Broken,
}

impl Loader<'_> {
    fn open(&mut self, path: &Path, read: impl Fn(&str) -> Option<Value>) -> Option<Value> {
        let out = read_text(path).ok().and_then(|t| read(&t));
        if out.is_none() {
            let relative = path.strip_prefix(self.root).unwrap_or(path);
            let name = relative.to_string_lossy().replace('\\', "/");
            self.broken.push(name);
        }
        out
    }

    /// Folders and then requests, each in their own order, as Bruno shows them.
    fn items(&mut self, dir: &Dir, own: &str) -> Vec<Value> {
        let mut folders = Vec::new();
        for (name, inner) in &dir.folders {
            let file = inner
                .files
                .iter()
                .find(|(stem, _)| stem == self.kind.folder);
            let read = self.kind.folder_file;
            let found = file.and_then(|(_, path)| self.open(path, read));
            let mut v = found.unwrap_or_else(|| json!({}));
            if text_of_name(&v).is_empty() && v.get("info").is_none_or(Value::is_object) {
                v["info"]["name"] = name.as_str().into();
            }
            let items = self.items(inner, self.kind.folder);
            // Only with files of another kind, such as an `assets` folder.
            if items.is_empty() && file.is_none() {
                continue;
            }
            if let Some(info) = v.get_mut("info").and_then(Value::as_object_mut) {
                info.insert("type".into(), "folder".into());
            }
            v["items"] = items.into();
            folders.push(v);
        }
        let mut requests = Vec::new();
        for (name, path) in dir.files.iter().filter(|(stem, _)| stem != own) {
            let read = self.kind.item;
            requests.extend(self.open(path, |t| read(t, name)));
        }
        for list in [&mut folders, &mut requests] {
            list.sort_by(|a, b| sequence(a).total_cmp(&sequence(b)));
        }
        folders.append(&mut requests);
        folders
    }

    fn environments(&mut self, dir: &mut Dir) -> Vec<Value> {
        let files = dir.folders.remove("environments").unwrap_or_default().files;
        let mut out = Vec::new();
        for (name, path) in files {
            let read = self.kind.environment;
            out.extend(self.open(&path, |t| read(t, &name)));
        }
        out
    }
}

fn load(root: &Path, kind: &Kind, extensions: &[&str], ignore: &[&str]) -> Result<(Value, Broken)> {
    let mut dir = tree(root, extensions)?;
    for name in ignore {
        dir.folders.remove(*name);
    }
    let mut l = Loader {
        kind,
        root,
        broken: Vec::new(),
    };
    let own = dir
        .files
        .iter()
        .find(|(stem, _)| stem == kind.root)
        .cloned();
    let read = kind.folder_file;
    let mut out = own
        .and_then(|(_, path)| l.open(&path, read))
        .unwrap_or_else(|| json!({}));
    let environments = l.environments(&mut dir);
    if !environments.is_empty() {
        if !out.get("config").is_some_and(Value::is_object) {
            out["config"] = json!({});
        }
        out["config"]["environments"] = environments.into();
    }
    let mut items = l.items(&dir, kind.root);
    // A file may have a part of the collection inside.
    items.splice(0..0, list(&out, "items").iter().cloned());
    out["items"] = items.into();
    Ok((out, l.broken))
}

fn name_of(root: &Path) -> String {
    let name = root.file_name().unwrap_or_default().to_string_lossy();
    match name.is_empty() {
        true => "Collection".into(),
        false => name.into_owned(),
    }
}

fn set_name(out: &mut Value, name: String) {
    if !out.get("info").is_some_and(Value::is_object) {
        out["info"] = json!({});
    }
    out["info"]["name"] = name.into();
}

pub fn open_collection(root: &Path) -> Result<(Value, Broken)> {
    let (mut out, broken) = load(root, &YAML, &["yml", "yaml"], &[])?;
    if text_of_name(&out).is_empty() {
        set_name(&mut out, name_of(root));
    }
    Ok((out, broken))
}

pub fn bruno(root: &Path) -> Result<(Value, Broken)> {
    // Written by hand sometimes: comments do not make it useless.
    let own = read_text(&root.join("bruno.json"))?;
    let own: Option<Value> = serde_json::from_str(&own).ok();
    let settings = own.clone().unwrap_or_default();
    let ignore: Vec<&str> = list(&settings, "ignore")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let (mut out, mut broken) = load(root, &BRU, &["bru"], &ignore)?;
    if own.is_none() {
        broken.push("bruno.json".into());
    }
    let name = match text(&settings, "name") {
        "" => name_of(root),
        n => n.to_owned(),
    };
    set_name(&mut out, name);
    let mut config = match out.get_mut("config").map(Value::take) {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    };
    if let Some(p) = settings.get("proxy") {
        config.insert("proxy".into(), proxy(p));
    }
    let certificates = settings.get("clientCertificates").unwrap_or(&Value::Null);
    let certificates = list(certificates, "certs");
    if !certificates.is_empty() {
        config.insert("clientCertificates".into(), certificates.into());
    }
    out["config"] = config.into();
    Ok((out, broken))
}

/// Up to version 2, `enabled` and everything at the same level.
fn proxy(p: &Value) -> Value {
    if p.get("config").is_some() {
        return p.clone();
    }
    json!({
        "disabled": !flag(p, "enabled"),
        "inherit": p.get("enabled").and_then(Value::as_str) == Some("global"),
        "config": p,
    })
}
