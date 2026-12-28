-- Prompt translation settings. NULL translator auto-detects local Ollama.
ALTER TABLE setup ADD COLUMN translator TEXT;
ALTER TABLE setup ADD COLUMN translate_url TEXT NOT NULL DEFAULT '';
ALTER TABLE setup ADD COLUMN translate_model TEXT NOT NULL DEFAULT '';
ALTER TABLE setup ADD COLUMN translate_command TEXT NOT NULL DEFAULT '';
ALTER TABLE setup ADD COLUMN translate_target TEXT NOT NULL DEFAULT '';
ALTER TABLE setup ADD COLUMN translate_dictation INTEGER NOT NULL DEFAULT 0;
ALTER TABLE setup ADD COLUMN translate_send INTEGER NOT NULL DEFAULT 0;
