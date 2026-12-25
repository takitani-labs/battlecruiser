CREATE TABLE sessions (
    thread INTEGER NOT NULL REFERENCES threads, engine TEXT NOT NULL, session TEXT NOT NULL,
    account INTEGER NOT NULL REFERENCES accounts, PRIMARY KEY(thread, engine), UNIQUE(engine, session)
) STRICT;
INSERT INTO sessions SELECT id, engine, session, session_account FROM threads WHERE session IS NOT NULL;
DROP INDEX threads_session;
ALTER TABLE threads DROP COLUMN session_account;
ALTER TABLE threads DROP COLUMN session;
ALTER TABLE threads DROP COLUMN engine;
