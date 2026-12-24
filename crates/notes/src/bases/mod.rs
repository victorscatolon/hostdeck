//! Obsidian Bases: a YAML file with filters, formulas and views over the properties of the notes.
use crate::frontmatter::Value;
use hostdeck_core::Result;
use hostdeck_core::notes::{BaseResult, NoteItemRef};
use std::collections::BTreeMap;

/// What the evaluation knows about a note or attachment.
#[derive(Debug, Clone)]
pub struct Entry {
    pub item: NoteItemRef,
    /// With `/` and extension, such as `Projects/web.md`.
    pub path: String,
    pub size: u64,
    /// Milliseconds since 1970.
    pub created_at: u64,
    pub updated_at: u64,
    /// Without `#`, from the text and from the properties.
    pub tags: Vec<String>,
    /// Targets as written, without alias or subpath.
    pub links: Vec<String>,
    /// Paths (with extension) that `links` resolve to.
    pub resolved_links: Vec<String>,
    pub embeds: Vec<String>,
    /// Paths of the notes that link here.
    pub backlinks: Vec<String>,
    pub properties: BTreeMap<String, Value>,
}

/// Evaluates one view (`None` is the first). `context` is the note where the base is embedded, or
/// the base itself. `now` is in milliseconds and `offset_minutes` is the local time zone.
pub fn evaluate(
    _source: &str,
    _view: Option<&str>,
    _entries: &[Entry],
    _context: Option<&Entry>,
    _now: u64,
    _offset_minutes: i32,
) -> Result<BaseResult> {
    Err(hostdeck_core::Error::internal("not implemented yet"))
}
