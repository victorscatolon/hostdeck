-- Commands sent in the terminals. Like `history`, only `data` is sensitive, and it is encrypted.
CREATE TABLE command_history (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL,
    host TEXT NOT NULL,
    data BLOB NOT NULL
);
CREATE INDEX command_history_host ON command_history (host, seq);
