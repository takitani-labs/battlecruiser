-- What a thread goes on with, as long as its own session may not hold all of that yet.
ALTER TABLE sessions ADD COLUMN copy_of TEXT;
-- An old conversation is still on its way into the thread, and nobody has heard of it.
ALTER TABLE threads ADD COLUMN arriving INTEGER NOT NULL DEFAULT 0;
-- A turn of an old conversation has no account.
CREATE TABLE all_turns (
    id INTEGER PRIMARY KEY, thread INTEGER NOT NULL REFERENCES threads,
    account INTEGER REFERENCES accounts, by_agent INTEGER NOT NULL,
    at INTEGER NOT NULL, ended INTEGER, outcome TEXT
) STRICT;
INSERT INTO all_turns SELECT id, thread, account, by_agent, at, ended, outcome FROM turns;
DROP TABLE turns;
ALTER TABLE all_turns RENAME TO turns;
CREATE INDEX turns_thread ON turns(thread);
CREATE UNIQUE INDEX turns_open ON turns(thread) WHERE ended IS NULL;
