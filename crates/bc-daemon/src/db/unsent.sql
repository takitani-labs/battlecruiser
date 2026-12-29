CREATE TABLE unsent (
    id INTEGER PRIMARY KEY,
    project INTEGER NOT NULL REFERENCES projects ON DELETE CASCADE,
    thread INTEGER REFERENCES threads,
    at INTEGER NOT NULL, text TEXT NOT NULL, pictures TEXT NOT NULL
) STRICT;
CREATE INDEX unsent_project ON unsent(project, thread);
CREATE INDEX unsent_thread ON unsent(thread, id);
ALTER TABLE pending ADD COLUMN at INTEGER NOT NULL DEFAULT 0;
