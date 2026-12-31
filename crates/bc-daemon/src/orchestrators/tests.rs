use super::*;
use bc_engine::{Engine, Found, Protocol, Session as Agent, Spec};
use bc_proto::{AccountId, Defaults, Failure};
use rusqlite::Connection;
use std::fs;
use std::sync::Arc;

struct StubEngine(&'static str, &'static str, bool);

impl Engine for StubEngine {
    fn name(&self) -> &'static str {
        self.0
    }
    fn title(&self) -> &'static str {
        self.1
    }
    fn shares(&self) -> bool {
        false
    }
    fn copies(&self) -> bool {
        self.2
    }
    fn mode(&self) -> bc_proto::Mode {
        bc_engine::mode_in_words("all", "all")
    }
    fn accounts(&self, _: &Path) -> Vec<Found> {
        vec![]
    }
    fn session(&self, _: Spec) -> Result<Agent, Failure> {
        Err(Failure::NoSession)
    }
    fn restore(&self, _: serde_json::Value) -> serde_json::Result<Box<dyn Protocol>> {
        Err(serde::de::Error::custom("unused"))
    }
}

fn engines() -> Engines {
    Arc::new(vec![
        Box::new(StubEngine("claude", "Claude Code", true)),
        Box::new(StubEngine("codex", "Codex", true)),
        Box::new(StubEngine("antigravity", "Antigravity", true)),
        Box::new(StubEngine("kimi", "Kimi", true)),
        Box::new(StubEngine("grok", "Grok", true)),
    ])
}

fn account(id: i64, engine: &str, used: bool) -> Account {
    Account {
        id: AccountId(id),
        engine: engine.into(),
        agent: engine.into(),
        shares: false,
        signs_in: false,
        name: format!("{engine}-{id}"),
        home: format!("/home/me/.{engine}"),
        present: true,
        used: Some(used),
        models: vec![],
        model: None,
        effort: None,
        defaults: Defaults::default(),
        limited_until: None,
        mode: None,
        modes: vec![],
    }
}

fn disk_session(engine: &str, id: &str, title: &str, folder: &str, last: Millis) -> Session {
    Session {
        engine: engine.into(),
        agent: match engine {
            "claude" => "Claude Code",
            "codex" => "Codex",
            "antigravity" => "Antigravity",
            "kimi" => "Kimi",
            _ => engine,
        }
        .into(),
        copies: true,
        id: id.into(),
        title: title.into(),
        folder: folder.into(),
        moved_from: None,
        last,
        person: true,
        running: false,
        blocked: None,
    }
}

#[test]
fn herdr_saved_session_reads_workspaces_deduplicates_and_tracks_imported() {
    let dir = tempfile::tempdir().unwrap();
    let herdr_dir = dir.path().join("herdr");
    fs::create_dir_all(&herdr_dir).unwrap();
    fs::write(
        herdr_dir.join("session.json"),
        r#"{
            "version": 3,
            "workspaces": [
                {
                    "id": "w1",
                    "custom_name": null,
                    "identity_cwd": "/work/dd-intelligence",
                    "tabs": [
                        {
                            "custom_name": "cornerstone",
                            "panes": {
                                "1": {
                                    "cwd": "/work/dd-intelligence",
                                    "label": "cornerstone",
                                    "agent_session": {
                                        "agent": "claude",
                                        "kind": "id",
                                        "value": "c-1"
                                    }
                                }
                            }
                        },
                        {
                            "custom_name": "already-in-bc",
                            "panes": {
                                "2": {
                                    "cwd": "/work/dd-intelligence",
                                    "agent_session": {
                                        "agent": "claude",
                                        "kind": "id",
                                        "value": "c-taken"
                                    }
                                }
                            }
                        },
                        {
                            "custom_name": "basecamp",
                            "panes": {
                                "3": {
                                    "cwd": "/work/dd-intelligence",
                                    "agent_session": {
                                        "agent": "agy",
                                        "kind": "id",
                                        "value": "a-1"
                                    }
                                }
                            }
                        },
                        {
                            "custom_name": "dup-of-cornerstone",
                            "panes": {
                                "4": {
                                    "cwd": "/work/dd-intelligence",
                                    "agent_session": {
                                        "agent": "claude",
                                        "kind": "id",
                                        "value": "c-1"
                                    }
                                }
                            }
                        },
                        {
                            "custom_name": "plain-shell",
                            "panes": {
                                "5": { "cwd": "/work/dd-intelligence" }
                            }
                        }
                    ]
                },
                {
                    "id": "w2",
                    "custom_name": "infra-custom",
                    "identity_cwd": "/work/infra",
                    "tabs": [
                        {
                            "custom_name": "kimi-disabled",
                            "panes": {
                                "1": {
                                    "cwd": "/work/infra",
                                    "agent_session": {
                                        "agent": "kimi",
                                        "kind": "id",
                                        "value": "k-1"
                                    }
                                }
                            }
                        },
                        {
                            "custom_name": "purged",
                            "panes": {
                                "2": {
                                    "cwd": "/work/infra",
                                    "agent_session": {
                                        "agent": "claude",
                                        "kind": "id",
                                        "value": "c-missing"
                                    }
                                }
                            }
                        }
                    ]
                }
            ]
        }"#,
    )
    .unwrap();

    let disk = vec![
        disk_session(
            "claude",
            "c-1",
            "Original prompt",
            "/work/dd-intelligence",
            500,
        ),
        disk_session(
            "antigravity",
            "a-1",
            "Basecamp sync",
            "/work/dd-intelligence",
            400,
        ),
    ];
    let taken: HashSet<Which> = [("claude".into(), "c-taken".into())].into();
    let accounts = vec![account(1, "claude", true), account(2, "antigravity", true)];
    let unused = vec!["kimi".into()];
    let mut failed = vec![];
    let sources = list_from(
        &Locations {
            herdr: Some(herdr_dir),
            t3: None,
        },
        &engines(),
        &accounts,
        &taken,
        &unused,
        &disk,
        &[],
        &mut failed,
    );

    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(sources.len(), 1);
    let herdr = &sources[0];
    assert_eq!(herdr.id, "herdr");
    assert_eq!(herdr.imported, 1);
    assert_eq!(herdr.groups.len(), 2);

    let g1 = &herdr.groups[0];
    assert_eq!(g1.name, "dd-intelligence");
    assert_eq!(g1.folder, "/work/dd-intelligence");
    assert_eq!(g1.sessions.len(), 2);
    assert_eq!(g1.sessions[0].session.title, "cornerstone");
    assert_eq!(g1.sessions[0].session.id, "c-1");
    assert_eq!(g1.sessions[0].session.blocked, None);
    assert_eq!(g1.sessions[1].session.engine, "antigravity");
    assert_eq!(g1.sessions[1].session.title, "basecamp");

    let g2 = &herdr.groups[1];
    assert_eq!(g2.name, "infra-custom");
    assert_eq!(g2.sessions.len(), 2);
    assert_eq!(g2.sessions[0].session.blocked, Some(Blocked::NoAccount));
    assert_eq!(g2.sessions[1].session.blocked, Some(Blocked::NoSession));
    assert_eq!(g2.sessions[1].session.id, "c-missing");
}

#[cfg(unix)]
#[test]
fn herdr_live_socket_matches_codex_and_kimi_by_title_conservatively() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    let dir = tempfile::tempdir().unwrap();
    let herdr_dir = dir.path().join("herdr");
    fs::create_dir_all(&herdr_dir).unwrap();
    fs::write(
        herdr_dir.join("session.json"),
        r#"{"version":3,"workspaces":[{"id":"w1","identity_cwd":"/work/lexradar","tabs":[]}]}"#,
    )
    .unwrap();

    let sock_path = herdr_dir.join("herdr.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let snapshot_json = serde_json::json!({
        "id": "battlecruiser",
        "result": {
            "type": "session_snapshot",
            "snapshot": {
                "workspaces": [
                    { "workspace_id": "w1", "label": "lexradar", "number": 1 }
                ],
                "tabs": [
                    { "tab_id": "t1", "workspace_id": "w1", "label": "diagrama", "number": 1 },
                    { "tab_id": "t2", "workspace_id": "w1", "label": "ambig", "number": 2 },
                    { "tab_id": "t3", "workspace_id": "w1", "label": "proxy", "number": 3 },
                    { "tab_id": "t4", "workspace_id": "w1", "label": "already", "number": 4 },
                    { "tab_id": "t5", "workspace_id": "w1", "label": "claude-live", "number": 5 }
                ],
                "panes": [
                    {
                        "workspace_id": "w1", "tab_id": "t1",
                        "cwd": "/work/lexradar",
                        "agent": "codex", "agent_status": "idle",
                        "terminal_title_stripped": "Criar diagrama WOW | datajud"
                    },
                    {
                        "workspace_id": "w1", "tab_id": "t2",
                        "cwd": "/work/lexradar",
                        "agent": "codex", "agent_status": "idle",
                        "terminal_title_stripped": "Repeated title | lexradar"
                    },
                    {
                        "workspace_id": "w1", "tab_id": "t3",
                        "cwd": "/work/lexradar",
                        "agent": "kimi", "agent_status": "working",
                        "terminal_title_stripped": "Investigar opcoes de proxy para"
                    },
                    {
                        "workspace_id": "w1", "tab_id": "t4",
                        "cwd": "/work/lexradar",
                        "agent": "codex", "agent_status": "idle",
                        "terminal_title_stripped": "Already imported topic | lexradar"
                    },
                    {
                        "workspace_id": "w1", "tab_id": "t5",
                        "cwd": "/work/lexradar",
                        "agent": "claude", "agent_status": "done",
                        "terminal_title_stripped": "Fix invoice parser",
                        "agent_session": { "agent": "claude", "kind": "id", "value": "cl-1" }
                    }
                ]
            }
        }
    })
    .to_string();

    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut req = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut req)
            .unwrap();
        assert!(req.contains("session.snapshot"));
        writeln!(stream, "{snapshot_json}").unwrap();
    });

    let disk = vec![
        // Original folder was /work/datajud (renamed repo!), unique title match succeeds.
        disk_session(
            "codex",
            "cx-wow",
            "Criar diagrama WOW",
            "/work/datajud",
            900,
        ),
        // Two sessions with identical title -> ambiguous, must NOT guess!
        disk_session("codex", "cx-dup1", "Repeated title", "/work/lexradar", 800),
        disk_session("codex", "cx-dup2", "Repeated title", "/work/lexradar", 700),
        // Long prefix match in same folder for Kimi.
        disk_session(
            "kimi",
            "km-1",
            "Investigar opcoes de proxy para o crawler novo",
            "/work/lexradar",
            600,
        ),
        disk_session("claude", "cl-1", "Raw prompt", "/work/lexradar", 500),
    ];
    let taken_past = vec![TakenPast {
        engine: "codex".into(),
        title: "Already imported topic".into(),
        folder: "/work/lexradar".into(),
    }];
    let accounts = vec![
        account(1, "claude", true),
        account(2, "codex", true),
        account(3, "kimi", true),
    ];
    let mut failed = vec![];
    let sources = list_from(
        &Locations {
            herdr: Some(herdr_dir),
            t3: None,
        },
        &engines(),
        &accounts,
        &HashSet::new(),
        &[],
        &disk,
        &taken_past,
        &mut failed,
    );
    server.join().unwrap();

    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(sources.len(), 1);
    let herdr = &sources[0];
    assert_eq!(
        herdr.imported, 1,
        "title-matched taken session counts as imported"
    );
    let items = &herdr.groups[0].sessions;
    assert_eq!(items.len(), 4);

    // 1. Codex matched uniquely by topic despite repo rename.
    assert_eq!(items[0].session.id, "cx-wow");
    assert_eq!(items[0].session.title, "diagrama");
    assert_eq!(items[0].detail.as_deref(), Some("Criar diagrama WOW"));
    assert!(items[0].suggested);
    assert_eq!(items[0].session.blocked, None);

    // 2. Ambiguous Codex title is blocked instead of guessing wrong.
    assert_eq!(items[1].session.id, "");
    assert_eq!(items[1].session.blocked, Some(Blocked::NoSession));
    assert!(!items[1].suggested);

    // 3. Kimi matched by long prefix in same folder, live working status preserved.
    assert_eq!(items[2].session.id, "km-1");
    assert!(items[2].suggested);
    assert_eq!(items[2].status.as_deref(), Some("working"));
    assert!(items[2].session.running);

    // 4. Explicit Claude live pane gets status + terminal title detail.
    assert_eq!(items[3].session.id, "cl-1");
    assert_eq!(items[3].session.title, "claude-live");
    assert_eq!(items[3].detail.as_deref(), Some("Fix invoice parser"));
    assert_eq!(items[3].status.as_deref(), Some("done"));
    assert!(!items[3].suggested);
}

#[test]
fn t3_v2_reads_deduplicates_hides_subagents_and_leaves_no_side_files() {
    let dir = tempfile::tempdir().unwrap();
    let t3_dir = dir.path().join("t3");
    fs::create_dir_all(&t3_dir).unwrap();
    let db_path = t3_dir.join("statev2.sqlite");

    fs::write(
        t3_dir.join("settings.json"),
        r#"{
            "providerInstances": {
                "kimi_exato": {
                    "driver": "acpRegistry",
                    "config": { "commandPath": "/home/me/.kimi-code/bin/kimi" }
                }
            }
        }"#,
    )
    .unwrap();

    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "
        CREATE TABLE projection_projects (
            project_id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            workspace_root TEXT NOT NULL
        );
        CREATE TABLE orchestration_v2_projection_threads (
            thread_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            title TEXT NOT NULL,
            default_provider TEXT NOT NULL,
            active_provider_thread_id TEXT,
            updated_at TEXT NOT NULL,
            archived_at TEXT,
            deleted_at TEXT,
            payload_json TEXT NOT NULL
        );
        CREATE TABLE orchestration_v2_projection_provider_threads (
            provider_thread_id TEXT PRIMARY KEY,
            provider TEXT NOT NULL,
            driver TEXT,
            provider_instance_id TEXT,
            payload_json TEXT NOT NULL
        );
        INSERT INTO projection_projects VALUES ('p1', 'dexter', '/work/dexter');
        INSERT INTO projection_projects VALUES ('p2', 'dd-intelligence', '/work/dd');

        -- Native Codex thread with worktree
        INSERT INTO orchestration_v2_projection_provider_threads VALUES (
            'pt1', 'codex', 'codex', 'codex',
            '{\"nativeThreadRef\":{\"nativeId\":\"cx-1\"}}'
        );
        INSERT INTO orchestration_v2_projection_threads VALUES (
            'native-1', 'p1', 'Review PR #42', 'codex', 'pt1',
            '2026-12-29T10:00:00Z', NULL, NULL,
            '{\"worktreePath\":\"/work/dexter-wt/pr42\",\"branch\":\"feat/pr42\"}'
        );

        -- Subagent thread (must be excluded)
        INSERT INTO orchestration_v2_projection_provider_threads VALUES (
            'pt-sub', 'codex', 'codex', 'codex',
            '{\"nativeThreadRef\":{\"nativeId\":\"cx-sub\"}}'
        );
        INSERT INTO orchestration_v2_projection_threads VALUES (
            'sub-1', 'p1', 'Subagent work', 'codex', 'pt-sub',
            '2026-12-29T11:00:00Z', NULL, NULL,
            '{\"lineage\":{\"relationshipToParent\":\"subagent\"}}'
        );

        -- Archived thread (must be excluded)
        INSERT INTO orchestration_v2_projection_provider_threads VALUES (
            'pt-arch', 'codex', 'codex', 'codex',
            '{\"nativeThreadRef\":{\"nativeId\":\"cx-arch\"}}'
        );
        INSERT INTO orchestration_v2_projection_threads VALUES (
            'arch-1', 'p1', 'Old archived', 'codex', 'pt-arch',
            '2026-12-29T12:00:00Z', '2026-12-29T13:00:00Z', NULL, '{}'
        );

        -- Duplicated Claude imports across 2 profiles + 1 native thread (native wins, deduped to 1)
        INSERT INTO orchestration_v2_projection_provider_threads VALUES (
            'pt-cl-a', 'claude_team', 'claudeAgent', 'claude_team',
            '{\"nativeThreadRef\":{\"nativeId\":\"cl-dup\"}}'
        );
        INSERT INTO orchestration_v2_projection_provider_threads VALUES (
            'pt-cl-b', 'claude_personal', 'claudeAgent', 'claude_personal',
            '{\"nativeThreadRef\":{\"nativeId\":\"cl-dup\"}}'
        );
        INSERT INTO orchestration_v2_projection_threads VALUES (
            'import:claude_team:cl-dup', 'p2', 'Imported copy title', 'claude_team', 'pt-cl-a',
            '2026-12-28T10:00:00Z', NULL, NULL, '{}'
        );
        INSERT INTO orchestration_v2_projection_threads VALUES (
            'native-cl', 'p2', 'My real T3 title', 'claude_personal', 'pt-cl-b',
            '2026-12-27T10:00:00Z', NULL, NULL, '{}'
        );

        -- Kimi via acpRegistry mapped through settings.json
        INSERT INTO orchestration_v2_projection_provider_threads VALUES (
            'pt-kimi', 'kimi_exato', 'acpRegistry', 'kimi_exato',
            '{\"nativeThreadRef\":{\"nativeId\":\"session_k1\"}}'
        );
        INSERT INTO orchestration_v2_projection_threads VALUES (
            'native-kimi', 'p2', 'Kimi check', 'kimi_exato', 'pt-kimi',
            '2026-12-26T10:00:00Z', NULL, NULL, '{}'
        );
        ",
    )
    .unwrap();
    drop(conn);

    let disk = vec![
        disk_session("codex", "cx-1", "Raw prompt", "/work/dexter-wt/pr42", 2000),
        disk_session("claude", "cl-dup", "Raw claude", "/work/dd", 1500),
        disk_session("kimi", "session_k1", "Raw kimi", "/work/dd", 1000),
    ];
    let accounts = vec![
        account(1, "claude", true),
        account(2, "codex", true),
        account(3, "kimi", true),
    ];
    let mut failed = vec![];
    let sources = list_from(
        &Locations {
            herdr: None,
            t3: Some(t3_dir.clone()),
        },
        &engines(),
        &accounts,
        &HashSet::new(),
        &[],
        &disk,
        &[],
        &mut failed,
    );

    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(sources.len(), 1);
    let t3 = &sources[0];
    assert_eq!(t3.id, "t3");
    assert_eq!(t3.groups.len(), 2);

    // Ordered by newest session descending: dexter (2000) before dd-intelligence (1500).
    assert_eq!(t3.groups[0].name, "dexter");
    assert_eq!(t3.groups[0].sessions.len(), 1);
    assert_eq!(t3.groups[0].sessions[0].session.id, "cx-1");
    assert_eq!(t3.groups[0].sessions[0].session.title, "Review PR #42");
    assert_eq!(
        t3.groups[0].sessions[0].detail.as_deref(),
        Some("worktree: feat/pr42")
    );

    assert_eq!(t3.groups[1].name, "dd-intelligence");
    assert_eq!(t3.groups[1].sessions.len(), 2);
    assert_eq!(t3.groups[1].sessions[0].session.id, "cl-dup");
    assert_eq!(
        t3.groups[1].sessions[0].session.title, "My real T3 title",
        "native T3 thread title wins over import:* duplicate"
    );
    assert_eq!(t3.groups[1].sessions[1].session.engine, "kimi");
    assert_eq!(t3.groups[1].sessions[1].session.id, "session_k1");

    // Read-only open must not create -wal or -shm files.
    assert!(!t3_dir.join("statev2.sqlite-wal").exists());
    assert!(!t3_dir.join("statev2.sqlite-shm").exists());
}

#[test]
fn corrupted_orchestrator_files_report_error_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let herdr_dir = dir.path().join("herdr");
    fs::create_dir_all(&herdr_dir).unwrap();
    fs::write(herdr_dir.join("session.json"), "{not valid json").unwrap();

    let mut failed = vec![];
    let sources = list_from(
        &Locations {
            herdr: Some(herdr_dir),
            t3: None,
        },
        &engines(),
        &[account(1, "claude", true)],
        &HashSet::new(),
        &[],
        &[],
        &[],
        &mut failed,
    );
    assert!(sources.is_empty());
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].0, "Herdr");
}
