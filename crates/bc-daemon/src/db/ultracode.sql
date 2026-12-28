ALTER TABLE threads ADD COLUMN ultracode INTEGER NOT NULL DEFAULT 0;

-- The lists that Claude gave to older builds, which come anew only with the next conversation of each account. What a
-- subquery returns is only text for some versions of SQLite, so json() says again what it is.
UPDATE accounts SET data=json_set(data,'$.models',json((SELECT json_group_array(json_set(m.value,'$.ultracode',
        json(iif(EXISTS(SELECT 1 FROM json_each(m.value,'$.efforts') WHERE value='xhigh'),'true','false'))))
    FROM json_each(data,'$.models') m)))
WHERE engine='claude' AND json_valid(data) AND json_type(data,'$.models')='array';
