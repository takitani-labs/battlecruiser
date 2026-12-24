ALTER TABLE drafts ADD COLUMN pictures TEXT NOT NULL DEFAULT '[]';
ALTER TABLE pending ADD COLUMN pictures TEXT NOT NULL DEFAULT '[]';
-- A message was {"user":"text"}, and its text is JSON already.
UPDATE items SET content='{"user":{"text":' || substr(content,9,length(content)-9) || ',"pictures":[]}}'
WHERE content LIKE '{"user":"%';
