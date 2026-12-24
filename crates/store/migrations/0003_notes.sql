-- Content of the attachments, in encrypted chunks. The metadata is in `records`.
CREATE TABLE blobs (
    id TEXT NOT NULL,
    chunk INTEGER NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (id, chunk)
);

-- Earlier texts of the notes, encrypted. Local: never synced.
CREATE TABLE note_versions (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    note TEXT NOT NULL,
    at INTEGER NOT NULL,
    size INTEGER NOT NULL,
    data BLOB NOT NULL
);
CREATE INDEX note_versions_note ON note_versions (note, seq);

-- State of each attachment in the sync repository in use.
CREATE TABLE blob_sync (
    id TEXT PRIMARY KEY,
    state TEXT NOT NULL,
    at INTEGER NOT NULL
) WITHOUT ROWID;
