-- Manual titles stay; auto-naming skips them.
ALTER TABLE threads ADD COLUMN manual_title INTEGER NOT NULL DEFAULT 0;
-- 0 = not auto-named, 1 = named from the first prompt, 2 = named from the first turn.
ALTER TABLE threads ADD COLUMN auto_named INTEGER NOT NULL DEFAULT 0;

CREATE TABLE highlights (
    id INTEGER PRIMARY KEY,
    thread INTEGER NOT NULL REFERENCES threads,
    turn INTEGER,
    at INTEGER NOT NULL,
    text TEXT NOT NULL
) STRICT;
CREATE INDEX highlights_thread ON highlights(thread, id DESC);
