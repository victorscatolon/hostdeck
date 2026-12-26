//! What Portopus understands of the `.obsidian` folder, in both directions.
use super::{Issues, REGISTRY_LIMIT, join, read_json};
use portopus_core::notes::{Notebook, ObsidianIssueKind};
use serde_json::{Map, Value, json};
use std::path::Path;

#[derive(Default)]
pub struct Settings {
    attachments: Option<String>,
    daily_folder: Option<String>,
    daily_format: Option<String>,
    daily_template: Option<String>,
    templates: Option<String>,
    types: Vec<(String, String)>,
    pub bookmarks: Vec<Mark>,
}

pub enum Mark {
    File {
        path: String,
        subpath: Option<String>,
        title: Option<String>,
    },
    Folder {
        path: String,
    },
    Search {
        query: String,
    },
}

/// Without `/` at the ends. `None` if it leaves the vault.
fn clean(path: &str) -> Option<String> {
    let parts: Vec<_> = path.split('/').filter(|p| !p.is_empty()).collect();
    (!parts.iter().any(|p| matches!(*p, "." | ".."))).then(|| parts.join("/"))
}

/// `./` is the folder of the note.
fn attachments(path: &str) -> Option<String> {
    match path.strip_prefix("./") {
        Some(sub) => clean(sub).map(|sub| format!("./{sub}")),
        None if path == "." => Some("./".into()),
        None => clean(path),
    }
}

struct Reader<'a> {
    dir: std::path::PathBuf,
    issues: &'a mut Issues,
}

impl Reader<'_> {
    fn issue(&mut self, file: &str, detail: &str) {
        self.issues
            .add(ObsidianIssueKind::Setting, &join(".obsidian", file), detail);
    }

    fn file(&mut self, name: &str) -> Map<String, Value> {
        let path = self.dir.join(name);
        if std::fs::symlink_metadata(&path).is_err() {
            return Map::new();
        }
        match read_json(&path, REGISTRY_LIMIT) {
            Some(Value::Object(map)) => map,
            _ => {
                self.issue(name, "");
                Map::new()
            }
        }
    }

    /// Text of a field, through `parse`. Empty counts as missing.
    fn text(
        &mut self,
        file: &str,
        map: &Map<String, Value>,
        field: &str,
        parse: impl Fn(&str) -> Option<String>,
    ) -> Option<String> {
        let value = map.get(field)?;
        if value.is_null() || value.as_str() == Some("") {
            return None;
        }
        let parsed = value.as_str().and_then(parse);
        if parsed.is_none() {
            self.issue(file, field);
        }
        parsed
    }

    /// Groups are flattened: Portopus has a single list. Bounded by the depth JSON accepts.
    fn bookmarks(&mut self, items: Option<&Value>, out: &mut Vec<Mark>) {
        const FILE: &str = "bookmarks.json";
        let Some(items) = items.and_then(Value::as_array) else {
            if items.is_some() {
                self.issue(FILE, "items");
            }
            return;
        };
        for item in items {
            let text = |field: &str| {
                let value = item.get(field).and_then(Value::as_str);
                value.filter(|v| !v.is_empty()).map(str::to_owned)
            };
            let kind = text("type").unwrap_or_default();
            let mark = match kind.as_str() {
                "group" => {
                    self.bookmarks(item.get("items"), out);
                    continue;
                }
                "file" => text("path").map(|path| Mark::File {
                    path,
                    subpath: text("subpath").filter(|s| s.starts_with('#')),
                    title: text("title"),
                }),
                "folder" => text("path").map(|path| Mark::Folder { path }),
                "search" => text("query").map(|query| Mark::Search { query }),
                _ => None,
            };
            match mark {
                Some(mark) => out.push(mark),
                None => self.issue(FILE, &text("title").or(text("path")).unwrap_or(kind)),
            }
        }
    }
}

pub fn read(root: &Path, issues: &mut Issues) -> Settings {
    let dir = root.join(".obsidian");
    if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Settings::default();
    }
    let mut r = Reader { dir, issues };
    let mut out = Settings::default();

    let app = r.file("app.json");
    out.attachments = r.text("app.json", &app, "attachmentFolderPath", attachments);

    let daily = r.file("daily-notes.json");
    out.daily_folder = r.text("daily-notes.json", &daily, "folder", clean);
    out.daily_format = r.text("daily-notes.json", &daily, "format", |v| Some(v.into()));
    out.daily_template = r.text("daily-notes.json", &daily, "template", |v| {
        let path = clean(v)?;
        let bare = path.strip_suffix(".md").map(str::to_owned);
        Some(bare.unwrap_or(path)).filter(|p| !p.is_empty())
    });

    let templates = r.file("templates.json");
    out.templates = r.text("templates.json", &templates, "folder", clean);
    for field in ["dateFormat", "timeFormat"] {
        if templates
            .get(field)
            .and_then(Value::as_str)
            .is_some_and(|v| !v.is_empty())
        {
            r.issue("templates.json", field);
        }
    }

    let types = r.file("types.json");
    match types.get("types") {
        Some(Value::Object(map)) => {
            for (name, kind) in map {
                match kind.as_str().and_then(from_obsidian) {
                    Some(kind) => out.types.push((name.clone(), kind.into())),
                    None => r.issue("types.json", name),
                }
            }
        }
        Some(_) => r.issue("types.json", "types"),
        None => {}
    }

    let marks = r.file("bookmarks.json");
    let mut list = Vec::new();
    r.bookmarks(marks.get("items"), &mut list);
    out.bookmarks = list;
    out
}

fn from_obsidian(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "text" => "text",
        "multitext" | "aliases" => "list",
        "number" => "number",
        "checkbox" => "checkbox",
        "date" => "date",
        "datetime" => "datetime",
        "tags" => "tags",
        _ => return None,
    })
}

fn to_obsidian<'a>(name: &str, kind: &'a str) -> &'a str {
    match kind {
        "list" if name == "aliases" => "aliases",
        "list" => "multitext",
        kind => kind,
    }
}

impl Settings {
    /// Only what the vault defines. The bookmarks need the ids and are left to the caller.
    pub fn apply(&self, notebook: &mut Notebook) {
        let set = |target: &mut String, value: &Option<String>| {
            if let Some(value) = value {
                target.clone_from(value);
            }
        };
        set(&mut notebook.attachments_folder, &self.attachments);
        set(&mut notebook.daily_folder, &self.daily_folder);
        set(&mut notebook.daily_format, &self.daily_format);
        set(&mut notebook.templates_folder, &self.templates);
        if self.daily_template.is_some() {
            notebook.daily_template.clone_from(&self.daily_template);
        }
        notebook.property_types.extend(self.types.iter().cloned());
    }
}

/// Name and content of each file of `.obsidian`. `path` gives the exported path of a folder and
/// `note` that of a note; both return what they receive when it does not exist.
pub fn files(
    notebook: &Notebook,
    folder: impl Fn(&str) -> String,
    note: impl Fn(&str) -> String,
    bookmarks: Vec<Value>,
) -> [(&'static str, Value); 5] {
    let attachments = match notebook.attachments_folder.as_str() {
        "" => "/".to_owned(),
        "." => "./".to_owned(),
        path if path.starts_with("./") => path.to_owned(),
        path => folder(path),
    };
    let mut daily = json!({
        "folder": folder(&notebook.daily_folder),
        "format": notebook.daily_format,
    });
    if let (Some(template), Some(map)) = (&notebook.daily_template, daily.as_object_mut()) {
        map.insert("template".into(), note(template).into());
    }
    let types: Map<String, Value> = notebook
        .property_types
        .iter()
        .map(|(name, kind)| (name.clone(), to_obsidian(name, kind).into()))
        .collect();
    [
        ("app.json", json!({ "attachmentFolderPath": attachments })),
        ("daily-notes.json", daily),
        (
            "templates.json",
            json!({ "folder": folder(&notebook.templates_folder) }),
        ),
        ("types.json", json!({ "types": types })),
        ("bookmarks.json", json!({ "items": bookmarks })),
    ]
}
