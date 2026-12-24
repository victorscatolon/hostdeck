use hostdeck_core::notes::*;
use hostdeck_core::{Error, Result};
use hostdeck_store::Store;
use tokio::sync::broadcast;

fn todo<T>() -> Result<T> {
    Err(Error::internal("not implemented yet"))
}

#[derive(Clone)]
pub struct Notes {
    store: Store,
    events: broadcast::Sender<NotesChanged>,
}

#[allow(unused_variables, clippy::unused_async)]
impl Notes {
    /// Starts following the store: builds the index on unlocking, drops it on locking and applies
    /// what arrives from the sync. Must be called inside a Tokio runtime.
    pub fn start(store: Store) -> Self {
        Self {
            store,
            events: broadcast::channel(256).0,
        }
    }
    /// Changes already applied to the index, from here or from the sync.
    pub fn subscribe(&self) -> broadcast::Receiver<NotesChanged> {
        self.events.subscribe()
    }

    pub async fn notebooks(&self) -> Result<Vec<Notebook>> {
        todo()
    }
    /// An empty id creates.
    pub async fn notebook_save(&self, value: Notebook) -> Result<Notebook> {
        todo()
    }
    /// With everything in it, permanently.
    pub async fn notebook_delete(&self, id: &str) -> Result<()> {
        todo()
    }
    pub async fn tree(&self, notebook_id: &str) -> Result<NotesTree> {
        todo()
    }

    pub async fn get(&self, id: &str) -> Result<NoteDoc> {
        todo()
    }
    /// A name already in use in the folder gets a number.
    pub async fn create(
        &self,
        notebook_id: &str,
        folder_id: Option<&str>,
        name: &str,
        format: NoteFormat,
        body: &str,
    ) -> Result<NoteDoc> {
        todo()
    }
    /// `RemoteChanged` if the text is no longer that of `revision`.
    pub async fn save(&self, id: &str, body: &str, revision: &str) -> Result<NoteSaved> {
        todo()
    }
    /// Creates the folders of the path that are missing. An empty path is the root (`None`).
    pub async fn folder_ensure(&self, notebook_id: &str, path: &str) -> Result<Option<NoteFolder>> {
        todo()
    }
    /// Changes the name and, if asked, the links that point to it. Returns how many notes had
    /// links rewritten. `AlreadyExists` if the name is taken.
    pub async fn rename(&self, item: &NoteItemRef, name: &str, update_links: bool) -> Result<u32> {
        todo()
    }
    /// Links that would stop resolving are rewritten. Returns how many notes changed.
    pub async fn move_items(&self, items: &[NoteItemRef], folder_id: Option<&str>) -> Result<u32> {
        todo()
    }
    /// A folder takes what is in it to the trash, and the folder itself is deleted.
    pub async fn trash(&self, items: &[NoteItemRef]) -> Result<()> {
        todo()
    }
    /// To the original folder, or to the root if it no longer exists.
    pub async fn restore(&self, items: &[NoteItemRef]) -> Result<()> {
        todo()
    }
    /// Permanently deletes items of the trash.
    pub async fn purge(&self, items: &[NoteItemRef]) -> Result<()> {
        todo()
    }

    pub async fn links(&self, id: &str) -> Result<NoteLinks> {
        todo()
    }
    /// Mentions of the name or of an alias that are not links.
    pub async fn unlinked(&self, id: &str) -> Result<Vec<NoteMatches>> {
        todo()
    }
    pub async fn anchors(&self, id: &str) -> Result<NoteAnchors> {
        todo()
    }
    /// Resolves link targets (`path#subpath`, without alias) as seen from a note.
    pub async fn resolve(
        &self,
        notebook_id: &str,
        from: Option<&str>,
        targets: &[String],
    ) -> Result<Vec<Option<NoteTarget>>> {
        todo()
    }
    /// Shortest link text that resolves to the item from `from`.
    pub async fn link_text(&self, from: Option<&str>, item: &NoteItemRef) -> Result<String> {
        todo()
    }
    pub async fn tags(&self, notebook_id: &str) -> Result<Vec<NoteTag>> {
        todo()
    }
    pub async fn properties(&self, notebook_id: &str) -> Result<Vec<NoteProperty>> {
        todo()
    }
    pub async fn property_values(&self, notebook_id: &str, name: &str) -> Result<Vec<String>> {
        todo()
    }
    /// Obsidian's search syntax. `InvalidInput` when it cannot be parsed.
    pub async fn search(
        &self,
        notebook_id: Option<&str>,
        query: &str,
        limit: u32,
    ) -> Result<Vec<NoteMatches>> {
        todo()
    }
    pub async fn graph(&self, notebook_id: &str, options: &NoteGraphOptions) -> Result<NoteGraph> {
        todo()
    }
    /// Notes with a `hostdeck://host/<id>` or `hostdeck://database/<id>` link.
    pub async fn for_entity(&self, kind: &str, id: &str) -> Result<Vec<NoteMeta>> {
        todo()
    }
    /// `context` is the note where the base is shown.
    pub async fn base_query(
        &self,
        notebook_id: &str,
        source: &str,
        view: Option<&str>,
        context: Option<&str>,
        offset_minutes: i32,
    ) -> Result<BaseResult> {
        todo()
    }

    /// The type comes from the extension. A name in use gets a number.
    pub async fn file_add(
        &self,
        notebook_id: &str,
        folder_id: Option<&str>,
        name: &str,
        data: &[u8],
    ) -> Result<NoteFile> {
        todo()
    }
    /// `NotFound` with detail `contentPending` when the content has not been synced yet.
    pub async fn file_read(&self, id: &str) -> Result<Vec<u8>> {
        todo()
    }

    pub async fn versions(&self, id: &str) -> Result<Vec<NoteVersion>> {
        self.store.note_versions(id).await
    }
    pub async fn version(&self, version_id: &str) -> Result<String> {
        self.store.note_version(version_id).await
    }
}
