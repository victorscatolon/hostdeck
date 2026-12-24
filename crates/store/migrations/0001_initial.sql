-- Conteúdo sensível só existe nas colunas `data`, cifradas pelo cofre.
CREATE TABLE meta (
    key TEXT PRIMARY KEY,
    value BLOB NOT NULL
) WITHOUT ROWID;

CREATE TABLE records (
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (kind, id)
);

CREATE TABLE outbox (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    uid TEXT NOT NULL,
    kind TEXT NOT NULL,
    data BLOB NOT NULL
);

-- Maior instante já incorporado de cada dispositivo (vetor de versões).
CREATE TABLE seen (
    device TEXT PRIMARY KEY,
    ms INTEGER NOT NULL,
    counter INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE conflicts (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    dismissed INTEGER NOT NULL DEFAULT 0,
    data BLOB NOT NULL
);
CREATE INDEX conflicts_entity ON conflicts (kind, entity_id);

-- Até onde cada log remoto já foi aplicado.
CREATE TABLE cursors (
    stream TEXT PRIMARY KEY,
    seq INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE state (
    key TEXT PRIMARY KEY,
    data BLOB NOT NULL
);

CREATE TABLE history (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL,
    connection TEXT NOT NULL,
    data BLOB NOT NULL
);
CREATE INDEX history_connection ON history (connection, seq);
