-- Which program writes down what the person says. NULL until they choose.
ALTER TABLE setup ADD COLUMN scribe TEXT;
ALTER TABLE setup ADD COLUMN command TEXT NOT NULL DEFAULT '';
