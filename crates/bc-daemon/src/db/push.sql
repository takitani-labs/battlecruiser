-- What a phone wants to hear of. Without an address its browser has to subscribe again.
CREATE TABLE phone_push (
    phone INTEGER PRIMARY KEY REFERENCES phones ON DELETE CASCADE,
    asks INTEGER NOT NULL, ends INTEGER NOT NULL, address TEXT
) STRICT;
-- Threads waiting to notify phones once nobody is at the computer.
CREATE TABLE phone_alerts (thread INTEGER PRIMARY KEY REFERENCES threads ON DELETE CASCADE, at INTEGER NOT NULL) STRICT;
-- Signs what goes to a push service. Made when a phone first asks for it.
ALTER TABLE phone_access ADD COLUMN key BLOB;
