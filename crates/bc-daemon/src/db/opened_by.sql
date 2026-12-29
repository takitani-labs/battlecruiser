ALTER TABLE threads ADD COLUMN opened_by INTEGER REFERENCES threads(id);
