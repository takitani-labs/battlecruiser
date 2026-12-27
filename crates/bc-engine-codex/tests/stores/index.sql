CREATE TABLE threads (
    id TEXT PRIMARY KEY,
    rollout_path TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    source TEXT NOT NULL,
    model_provider TEXT NOT NULL,
    cwd TEXT NOT NULL,
    title TEXT NOT NULL,
    sandbox_policy TEXT NOT NULL,
    approval_mode TEXT NOT NULL,
    tokens_used INTEGER NOT NULL DEFAULT 0,
    has_user_event INTEGER NOT NULL DEFAULT 0,
    archived INTEGER NOT NULL DEFAULT 0,
    archived_at INTEGER,
    git_sha TEXT,
    git_branch TEXT,
    git_origin_url TEXT
, cli_version TEXT NOT NULL DEFAULT '', first_user_message TEXT NOT NULL DEFAULT '', agent_nickname TEXT, agent_role TEXT, memory_mode TEXT NOT NULL DEFAULT 'enabled', model TEXT, reasoning_effort TEXT, agent_path TEXT, created_at_ms INTEGER, updated_at_ms INTEGER, thread_source TEXT, preview TEXT NOT NULL DEFAULT '', recency_at INTEGER NOT NULL DEFAULT 0, recency_at_ms INTEGER NOT NULL DEFAULT 0, history_mode TEXT NOT NULL DEFAULT 'legacy', name TEXT, is_pinned INTEGER NOT NULL DEFAULT 0, thread_section_id TEXT, section_position INTEGER, section_entered_at_ms INTEGER, project_id TEXT, originator TEXT, daybreak_enabled BOOLEAN, creator_user_id TEXT, creator_account_id TEXT, attached_thread_parent_id TEXT);
INSERT INTO threads(id,rollout_path,created_at,updated_at,source,model_provider,cwd,title,sandbox_policy,approval_mode,tokens_used,has_user_event,archived,cli_version,first_user_message,memory_mode,model,created_at_ms,updated_at_ms,preview,recency_at,recency_at_ms,history_mode,is_pinned,originator) VALUES('01a2b9c2-13df-76b2-8f88-1ebcf860b8af','/home/me/.codex-profiles/personal/sessions/2026/12/27/rollout-2026-12-27T20-07-13-01a2b9c2-13df-76b2-8f88-1ebcf860b8af.jsonl',1798412833,1798412834,'vscode','openai','/home/me/demo','Count the lines','{}','never',840,0,0,'0.180.0','Count the lines','enabled','gpt-6.3-astra',1798412833761,1798412834141,'Count the lines',1798412834,1798412834108,'paginated',0,'battlecruiser');
INSERT INTO threads(id,rollout_path,created_at,updated_at,source,model_provider,cwd,title,sandbox_policy,approval_mode,tokens_used,has_user_event,archived,cli_version,first_user_message,memory_mode,model,created_at_ms,updated_at_ms,preview,recency_at,recency_at_ms,history_mode,is_pinned,originator) VALUES('01a2b9c2-2806-7503-98fd-55faab9b4bd9','/home/me/.codex-profiles/personal/sessions/2026/12/27/rollout-2026-12-27T20-07-18-01a2b9c2-2806-7503-98fd-55faab9b4bd9.jsonl',1798412838,1798412839,'vscode','openai','/home/me/demo','What does it say?','{}','never',360,0,0,'0.180.0','What does it say?','enabled','gpt-6.3-astra',1798412838919,1798412839032,'What does it say?',1798412839,1798412839009,'legacy',0,'battlecruiser');
INSERT INTO threads(id,rollout_path,created_at,updated_at,source,model_provider,cwd,title,sandbox_policy,approval_mode,tokens_used,has_user_event,archived,cli_version,first_user_message,memory_mode,model,created_at_ms,updated_at_ms,thread_source,preview,recency_at,recency_at_ms,history_mode,is_pinned,originator) VALUES('01a2b9c2-3c0c-7c62-b601-a6a4a4f3e61e','/home/me/.codex-profiles/personal/sessions/2026/12/27/rollout-2026-12-27T20-07-24-01a2b9c2-3c0c-7c62-b601-a6a4a4f3e61e.jsonl',1798412844,1798412844,'exec','openai','/home/me/demo','Say hello','{}','on-request',120,0,0,'0.180.0','Say hello','enabled','gpt-6.3-astra',1798412844045,1798412844111,'user','Say hello',1798412844,1798412844076,'paginated',0,'codex_exec');
