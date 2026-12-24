CREATE TABLE accounts (
    id INTEGER PRIMARY KEY, engine TEXT NOT NULL, home TEXT NOT NULL, data TEXT NOT NULL,
    UNIQUE(engine, home)
) STRICT;
CREATE TABLE projects (
    id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL UNIQUE, name TEXT NOT NULL
) STRICT;
CREATE TABLE ids (reserved INTEGER NOT NULL) STRICT;
INSERT INTO ids VALUES(0);
CREATE TABLE threads (
    id INTEGER PRIMARY KEY,
    project INTEGER NOT NULL REFERENCES projects, cwd TEXT NOT NULL, title TEXT NOT NULL,
    account INTEGER NOT NULL REFERENCES accounts, model TEXT, effort TEXT,
    engine TEXT, session TEXT, session_account INTEGER REFERENCES accounts,
    outcome_state TEXT NOT NULL, since INTEGER NOT NULL, returned INTEGER NOT NULL, unseen INTEGER NOT NULL
) STRICT;
CREATE INDEX threads_project ON threads(project);
CREATE UNIQUE INDEX threads_session ON threads(engine, session) WHERE session IS NOT NULL;
CREATE TABLE turns (
    id INTEGER PRIMARY KEY, thread INTEGER NOT NULL REFERENCES threads,
    account INTEGER NOT NULL REFERENCES accounts, by_agent INTEGER NOT NULL,
    at INTEGER NOT NULL, ended INTEGER, outcome TEXT
) STRICT;
CREATE INDEX turns_thread ON turns(thread);
CREATE UNIQUE INDEX turns_open ON turns(thread) WHERE ended IS NULL;
CREATE TABLE items (
    id INTEGER PRIMARY KEY, thread INTEGER NOT NULL REFERENCES threads, turn INTEGER, parent INTEGER,
    request BLOB, at INTEGER NOT NULL, ended INTEGER, status TEXT NOT NULL, content TEXT NOT NULL, parts TEXT NOT NULL
) STRICT;
CREATE INDEX items_page ON items(thread, parent);
CREATE INDEX items_running ON items(thread) WHERE ended IS NULL;
CREATE UNIQUE INDEX items_request ON items(request) WHERE request IS NOT NULL;
CREATE TABLE bodies (
    item INTEGER NOT NULL REFERENCES items ON DELETE CASCADE, part INTEGER NOT NULL, text TEXT NOT NULL,
    PRIMARY KEY(item, part)
) STRICT;
CREATE TABLE pending (
    id INTEGER PRIMARY KEY, thread INTEGER NOT NULL REFERENCES threads, request BLOB NOT NULL UNIQUE,
    text TEXT NOT NULL, state TEXT NOT NULL
) STRICT;
CREATE INDEX pending_thread ON pending(thread);
CREATE TABLE drafts (
    place TEXT PRIMARY KEY, text TEXT NOT NULL
) STRICT;
