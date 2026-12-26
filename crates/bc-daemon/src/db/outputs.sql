-- What an agent left running and is no subagent has an entry in the same list. This is its sort.
ALTER TABLE items ADD COLUMN work TEXT;

-- Calls whose output is still only in the file that a part of them names.
CREATE TABLE unkept (item INTEGER PRIMARY KEY REFERENCES items ON DELETE CASCADE) STRICT;

-- Nothing said which calls ran on. The place of the output does, or what Claude said about it, and Monitor always does.
CREATE TEMP TABLE commands AS SELECT id, parts FROM items WHERE content LIKE '{"tool":%' AND parts LIKE '%"output"%'
    AND calls IS NULL AND CASE WHEN json_valid(content) AND json_valid(parts) THEN content->>'$.tool.kind'='command' END;
CREATE TEMP TABLE outputs AS
SELECT c.id, p.key AS part, p.value->>'$.bytes' AS bytes, coalesce(p.value->>'$.file' LIKE '%/tasks/%.output', 0) AS in_file
FROM commands c, json_each(c.parts) p WHERE CASE p.type WHEN 'object' THEN p.value->>'$.format'='output' END;
DELETE FROM outputs WHERE NOT in_file AND (bytes>1000 OR NOT EXISTS (SELECT 1 FROM bodies b
    WHERE b.item=id AND b.part=outputs.part AND b.text LIKE 'Command running in background with ID: %'));
UPDATE items SET work='"command"', calls=0, line='' WHERE id IN (SELECT id FROM outputs);
UPDATE items SET work='"monitor"', calls=0, line='' WHERE content LIKE '{"tool":{"name":"Monitor"%' AND calls IS NULL
    AND EXISTS (SELECT 1 FROM bodies b WHERE b.item=id AND b.text LIKE 'Monitor started (task %');
-- An agent can be at work meanwhile, and what runs on after its turn was left running.
UPDATE items SET work='"command"', calls=0, line='',
    parts=json_insert(parts, '$[#]', json('{"format":"output","bytes":0,"total":0,"file":null}'))
    WHERE ended IS NULL AND parent IS NULL AND work IS NULL AND content LIKE '{"tool":{"name":"%","kind":"command",%'
    AND json_valid(parts) AND parts NOT LIKE '%"output"%' AND EXISTS (SELECT 1 FROM turns t WHERE t.id=items.turn AND t.ended IS NOT NULL);

-- The files can still be there.
INSERT OR IGNORE INTO unkept SELECT id FROM outputs WHERE in_file;
DELETE FROM bodies WHERE EXISTS (SELECT 1 FROM outputs o
    WHERE o.id=bodies.item AND o.part=bodies.part AND o.in_file AND o.bytes=0);
DROP TABLE commands;
DROP TABLE outputs;

DROP INDEX items_subagents;
CREATE INDEX items_subagents ON items(thread, id, parent, at, ended, status, content, calls, line, work)
    WHERE calls IS NOT NULL;
