-- What people wrote. The composer looks for that in a whole project, and it is one item of forty there.
CREATE INDEX items_sent ON items(thread, id) WHERE parent IS NULL AND content LIKE '{"user":%';
