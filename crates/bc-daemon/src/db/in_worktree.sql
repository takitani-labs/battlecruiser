-- Where new threads start. In a project NULL is as in the setup.
ALTER TABLE setup ADD COLUMN in_worktrees INTEGER NOT NULL DEFAULT 1;
ALTER TABLE projects ADD COLUMN in_worktree INTEGER;
-- Another worktree than its own, where the agent edited a file last.
ALTER TABLE threads ADD COLUMN elsewhere TEXT;
