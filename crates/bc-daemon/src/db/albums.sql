-- The entry of the item in its thread's list of pictures, with all that the list says. Only an item with pictures has one.
ALTER TABLE items ADD COLUMN album TEXT;

-- What people sent. A row that cannot be read stays out. What a subquery returns is only text for some versions of
-- SQLite, so json() says again what it is.
UPDATE items SET album=json_object(
    'item', id, 'subagent', NULL, 'at', at, 'call', NULL,
    'turn', json((SELECT json_object('id', t.id, 'at', t.at, 'title', CASE WHEN t.by_agent THEN NULL ELSE
        coalesce((SELECT iif(length(first)>200, substr(first,1,200) || '…', first) FROM (
            SELECT rtrim(substr(words, 1, instr(words || char(10), char(10))-1), char(9,13,32)) AS first FROM (
                SELECT substr(ltrim(m.content->>'$.user.text', char(9,10,13,32)), 1, 1000) AS words FROM items m
                WHERE m.thread=t.thread AND m.parent IS NULL AND m.id>t.id AND m.turn=t.id
                    AND m.content LIKE '{"user":%' AND json_valid(m.content)
                ORDER BY m.id LIMIT 1))), '') END)
        FROM turns t WHERE t.thread=items.thread AND t.id<items.id ORDER BY t.id DESC LIMIT 1)),
    'looks', json((SELECT json_group_array(json_object('kept', json_object('Ok', json(value))))
        FROM json_each(content, '$.user.pictures'))))
WHERE content LIKE '{"user":%'
    AND CASE WHEN json_valid(content) THEN json_array_length(content, '$.user.pictures')>0 END;

-- It has all of an entry: the list of a thread is read at once, and its pictures are far apart in the table.
CREATE INDEX items_albums ON items(thread, id, album) WHERE album IS NOT NULL;
