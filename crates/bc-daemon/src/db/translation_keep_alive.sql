-- Whether Ollama keeps the translation model warm in VRAM (1 = 30m, 0 = unload immediately).
ALTER TABLE setup ADD COLUMN translate_keep_alive INTEGER NOT NULL DEFAULT 1;
