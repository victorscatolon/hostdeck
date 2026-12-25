-- Requests sent by the API client. Local: never synced. `item` is what the list shows and `data` has the request and
-- the response, both encrypted; `size` counts the two.
CREATE TABLE api_history (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    collection TEXT NOT NULL,
    size INTEGER NOT NULL,
    item BLOB NOT NULL,
    data BLOB NOT NULL
);
CREATE INDEX api_history_collection ON api_history (collection, seq);

-- Cookies of each collection, encrypted. Local as well.
CREATE TABLE api_cookies (
    collection TEXT PRIMARY KEY,
    data BLOB NOT NULL
) WITHOUT ROWID;
