CREATE TABLE links (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    url TEXT NOT NULL,
    canonical TEXT NOT NULL UNIQUE,
    source TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    author TEXT NOT NULL DEFAULT '',
    body TEXT NOT NULL DEFAULT '',
    expanded_urls TEXT NOT NULL DEFAULT '[]',
    note TEXT NOT NULL DEFAULT '',
    archived INTEGER NOT NULL DEFAULT 0,
    enriched INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX links_active ON links(archived, updated_at DESC);

CREATE TABLE link_threads (
    link INTEGER NOT NULL REFERENCES links(id) ON DELETE CASCADE,
    thread INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    used_at INTEGER NOT NULL,
    PRIMARY KEY (link, thread)
);

ALTER TABLE setup ADD COLUMN link_sync TEXT NOT NULL DEFAULT '{}';
