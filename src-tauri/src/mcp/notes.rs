//! Notes, by notebook.
use super::access::find;
use super::call::Call;
use super::{Inner, cut, text};
use portopus_core::mcp::*;
use portopus_core::notes::{NoteFormat, NoteMeta};
use portopus_core::{Error, ErrorCode, Result};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;

const MAX_LISTED: usize = 1000;
const MAX_FOUND: u32 = 50;
const MAX_LINES: usize = 8;
const MAX_NOTE: usize = 200_000;

#[derive(Deserialize)]
pub struct List {
    notebook: String,
    #[serde(default)]
    folder: String,
}
#[derive(Deserialize)]
pub struct Search {
    text: String,
    notebook: Option<String>,
}
#[derive(Deserialize)]
pub struct Read {
    notebook: String,
    note: String,
}
#[derive(Deserialize, Default, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Mode {
    #[default]
    Create,
    Replace,
    Append,
}
#[derive(Deserialize)]
pub struct Write {
    notebook: String,
    note: String,
    content: String,
    #[serde(default)]
    mode: Mode,
}

/// As in `NoteMeta::path`: without the slash at the start and the extension.
fn clean(path: &str) -> &str {
    let path = path.trim().trim_matches('/');
    path.strip_suffix(".md").unwrap_or(path)
}

impl Inner {
    async fn notes_of(&self, notebook_id: &str) -> Result<Vec<NoteMeta>> {
        let mut notes = self.parts.notes.tree(notebook_id).await?.notes;
        notes.retain(|n| n.trashed_at.is_none());
        Ok(notes)
    }

    pub async fn list_notes(&self, call: &Call<'_>, config: &McpConfig, a: List) -> Result<String> {
        let notebook = self
            .notebook(call, config, &a.notebook, McpAccess::Read)
            .await?;
        let folder = a.folder.trim_matches('/');
        call.detail(folder);
        let mut notes = self.notes_of(&notebook.id).await?;
        if !folder.is_empty() {
            let inside = format!("{}/", folder.to_lowercase());
            notes.retain(|n| n.path.to_lowercase().starts_with(&inside));
        }
        notes.sort_by(|a, b| a.path.cmp(&b.path));
        let listed: Vec<_> = notes
            .iter()
            .take(MAX_LISTED)
            .map(|n| json!({ "path": n.path, "id": n.id, "tags": n.tags, "updatedAt": n.updated_at, "size": n.size }))
            .collect();
        text(&json!({ "total": notes.len(), "notes": listed }))
    }

    pub async fn search_notes(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Search,
    ) -> Result<String> {
        let notebooks = match &a.notebook {
            Some(wanted) => vec![self.notebook(call, config, wanted, McpAccess::Read).await?],
            None => {
                let mut all = self.parts.notes.notebooks().await?;
                all.retain(|n| config.access(McpArea::Notes, &n.id).is_some());
                if all.is_empty() {
                    return Err(call.denied("the user has not allowed any notebook"));
                }
                let names: Vec<_> = all.iter().map(|n| n.name.as_str()).collect();
                call.about(McpArea::Notes, &names.join(", "), false);
                all
            }
        };
        call.detail(&a.text);
        let mut out = Vec::new();
        for notebook in notebooks {
            let search = self
                .parts
                .notes
                .search(Some(&notebook.id), &a.text, MAX_FOUND);
            let found = search.await?;
            let paths: HashMap<_, _> = self
                .notes_of(&notebook.id)
                .await?
                .into_iter()
                .map(|n| (n.id, n.path))
                .collect();
            out.extend(found.iter().filter_map(|f| {
                let lines: Vec<_> = f
                    .matches
                    .iter()
                    .take(MAX_LINES)
                    .map(|m| json!({ "line": m.line, "text": cut(&m.text, 400) }))
                    .collect();
                Some(json!({
                    "notebook": notebook.name, "note": paths.get(&f.note_id)?, "id": f.note_id,
                    "matches": f.total, "lines": lines,
                }))
            }));
        }
        text(&out)
    }

    async fn note(&self, notebook_id: &str, wanted: &str) -> Result<Option<NoteMeta>> {
        let notes = self.notes_of(notebook_id).await?;
        let found = find(&notes, clean(wanted), |n| &n.id, |n| &n.path)?;
        Ok(found.cloned())
    }

    pub async fn read_note(&self, call: &Call<'_>, config: &McpConfig, a: Read) -> Result<String> {
        let notebook = self
            .notebook(call, config, &a.notebook, McpAccess::Read)
            .await?;
        let note = self.note(&notebook.id, &a.note).await?;
        let note = note.ok_or_else(|| Error::not_found(format!("note {}", a.note)))?;
        call.detail(&note.path);
        Ok(cut(&self.parts.notes.get(&note.id).await?.body, MAX_NOTE))
    }

    pub async fn write_note(
        &self,
        call: &Call<'_>,
        config: &McpConfig,
        a: Write,
    ) -> Result<String> {
        let notebook = self
            .notebook(call, config, &a.notebook, McpAccess::Write)
            .await?;
        let notes = &self.parts.notes;
        let found = self.note(&notebook.id, &a.note).await?;
        let path = found
            .as_ref()
            .map_or(clean(&a.note), |n| n.path.as_str())
            .to_owned();
        call.detail(&path);
        let ask = format!("{path}\n\n{}", a.content);
        let area = McpArea::Notes;
        let Some(note) = found else {
            if a.mode != Mode::Create {
                return Err(Error::not_found(format!("note {path}")));
            }
            let (folder, name) = path.rsplit_once('/').unwrap_or(("", &path));
            if name.trim().is_empty() {
                return Err(Error::invalid("the note has no name"));
            }
            call.approve(config, area, &notebook.id, &ask, false)
                .await?;
            let folder = notes.folder_ensure(&notebook.id, folder).await?;
            let folder = folder.map(|f| f.id);
            let made = notes
                .create(
                    &notebook.id,
                    folder.as_deref(),
                    name,
                    NoteFormat::Markdown,
                    &a.content,
                )
                .await?;
            return Ok(format!("created: {}", made.meta.path));
        };
        if a.mode == Mode::Create {
            return Err(Error::new(
                ErrorCode::AlreadyExists,
                "the note exists: use mode replace or append",
            ));
        }
        call.approve(config, area, &notebook.id, &ask, false)
            .await?;
        // Read after the wait: the user may have been writing in it.
        let doc = notes.get(&note.id).await?;
        let body = match a.mode {
            Mode::Append if !doc.body.is_empty() && !doc.body.ends_with('\n') => {
                format!("{}\n{}", doc.body, a.content)
            }
            Mode::Append => doc.body + &a.content,
            _ => a.content,
        };
        notes.keep_version(&note.id).await?;
        notes.save(&note.id, &body, &doc.revision).await?;
        Ok(format!("saved: {path}"))
    }
}
