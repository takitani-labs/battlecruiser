-- A subagent is the call that started it: every call that has something in it. Only such an item has these two: how many
-- calls it made, and what it does.
ALTER TABLE items ADD COLUMN calls INTEGER;
ALTER TABLE items ADD COLUMN line TEXT;

-- A row that cannot be read fails alone, when somebody opens its thread, and not here.
CREATE TEMP TABLE agents AS SELECT id FROM items WHERE content LIKE '{"tool":%'
    AND CASE WHEN json_valid(content) AND json_valid(parts) THEN content->>'$.tool.kind'='agent'
        OR content->>'$.tool.name'='Workflow' OR id IN (SELECT parent FROM items WHERE parent IS NOT NULL) END;

-- Its report was only a part of the call, and is the end of its transcript.
CREATE TEMP TABLE reports AS
SELECT row_number() OVER (ORDER BY i.id) AS n, i.id AS call, i.thread, i.ended, b.text
FROM agents JOIN items i USING(id) JOIN bodies b ON b.item=i.id AND b.part=json_array_length(i.parts)-1
WHERE i.status='"done"' AND b.part>0 AND i.parts->>'$[#-1].format'='markdown'
    AND NOT coalesce((SELECT content LIKE '{"text":%' FROM items
        WHERE thread=i.thread AND parent=i.id ORDER BY id DESC LIMIT 1), 0);
INSERT INTO items(id,thread,turn,parent,at,ended,status,content,parts)
SELECT (SELECT reserved FROM ids)+n, thread, call, call, ended, ended, '"done"', json_object('text',text), '[]' FROM reports;
UPDATE ids SET reserved=reserved+(SELECT count(*) FROM reports);

-- Calls deeper than one level were only counted, in the words after the call. The line is the first one of the newest
-- item that has words.
UPDATE items SET
    calls=min(max(CAST(content->>'$.tool.note' AS INTEGER), (SELECT count(*) FROM items c
        WHERE c.thread=items.thread AND c.parent=items.id AND c.content LIKE '{"tool":%')), 4294967295),
    line=coalesce((SELECT iif(length(first)>200, substr(first,1,200) || '…', first) FROM (
        SELECT rtrim(substr(words, 1, instr(words || char(10), char(10))-1), char(9,13,32)) AS first FROM (
            SELECT CASE WHEN NOT json_valid(c.content) THEN ''
                WHEN c.content LIKE '{"tool":%' THEN c.content->>'$.tool.label'
                ELSE substr(ltrim(c.content->>'$.text', char(9,10,13,32)), 1, 1000) END AS words FROM items c
            WHERE c.thread=items.thread AND c.parent=items.id
                AND (c.content LIKE '{"tool":%' OR c.content LIKE '{"text":%')
            ORDER BY c.id DESC LIMIT 1))), '')
WHERE id IN (SELECT id FROM agents);
DROP TABLE reports;
DROP TABLE agents;

-- It has all of an entry: the list of a thread is read at once, and its calls are far apart in the table.
CREATE INDEX items_subagents ON items(thread, id, parent, at, ended, status, content, calls, line) WHERE calls IS NOT NULL;
