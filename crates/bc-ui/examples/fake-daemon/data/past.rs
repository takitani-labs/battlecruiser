//! Sessions that agents had without a thread, and the thread that goes on with one.

use super::*;
use std::time::Duration;

const LONG: &str = "Look at every request that the importer made since the first of the month, group them by the hour and \
the endpoint, and say which of them were answered with 429 although the budget of that hour was not spent yet, and why";

/// One that nobody can read.
const BROKEN: &str = "The log of the night run";

#[derive(Default)]
pub struct Past {
    all: Vec<Session>,
    /// Those whose thread waits for its first message.
    waiting: HashMap<String, ThreadId>,
    /// For the list, and for one conversation.
    pub takes: Duration,
}

impl Past {
    pub fn new(accounts: &[Account], count: usize, takes: u64) -> Self {
        let home = std::env::var("HOME").unwrap_or_default();
        let known = [
            ("Why does the parser drop accents", "studio/importer"),
            ("Move the invoices to the new table", "studio/ledger-web"),
            (LONG, "studio/importer"),
            ("Try the new layout of the start page", "lab/tide-old"),
            ("", "studio/relay"),
            ("Which of the two caches is faster", "client/portal"),
            (BROKEN, "studio/harbor"),
            (
                "Write the notes for the release",
                "lab/a-folder-with-quite-a-long-name/and-one-inside",
            ),
            ("Fix the Kimi script", "studio/importer"),
            ("Follow the log", "studio/relay"),
        ];
        let session = |i: usize| {
            let (title, folder) = match known.get(i) {
                Some((title, folder)) => (title.to_string(), folder.to_string()),
                None => {
                    let what = ["Compare", "Clean up", "Explain", "Speed up", "Test"][i % 5];
                    let name = NAMES[i % NAMES.len()];
                    (
                        format!("{what} the {name} job number {i}"),
                        format!("studio/{name}"),
                    )
                }
            };
            let agents = [
                "Claude",
                "Claude",
                "Muse",
                "Gemini",
                "OpenCode",
                "Grok",
                "Claude",
                "Antigravity",
                "Kimi",
                "Codex",
            ];
            let agent = agents[i % agents.len()];
            let agent = if accounts.iter().any(|a| a.agent == agent) {
                agent
            } else {
                "Claude"
            };
            Session {
                agent: agent.into(),
                engine: agent.to_lowercase(),
                copies: !matches!(agent, "Gemini" | "Muse"),
                id: uuid(i),
                title,
                folder: format!("{home}/work/repos/{folder}"),
                moved_from: (i == 9).then(|| format!("{home}/work/repos/studio/relay-old")),
                last: now() - (i * i) as Millis * 11 * MINUTE,
                person: i < known.len() || i % 5 < 3,
                running: matches!(i, 0 | 11 | 16),
                blocked: match i {
                    3 => Some(Blocked::NoFolder),
                    5 => Some(Blocked::NoAccount),
                    _ => None,
                },
            }
        };
        Self {
            all: (0..count).map(session).collect(),
            waiting: HashMap::new(),
            takes: Duration::from_secs(takes),
        }
    }

    pub fn left(&self) -> Vec<Session> {
        let waits = |s: &&Session| self.waiting.contains_key(&s.id);
        self.all.iter().filter(|s| !waits(s)).cloned().collect()
    }

    pub fn sources(&self, accounts: &[Account]) -> Vec<Source> {
        let left = self.left();
        let in_use = |engine: &str| accounts.iter().any(|a| a.engine == engine && a.in_use());
        let find = |idx: usize| {
            let id = uuid(idx);
            left.iter()
                .find(|s| s.id == id && in_use(&s.engine))
                .cloned()
        };
        let home = std::env::var("HOME").unwrap_or_default();
        let mut herdr_importer = Vec::new();
        if let Some(mut s) = find(0) {
            let detail = s.title.clone();
            s.title = "accents".into();
            herdr_importer.push(SourceSession {
                session: s,
                detail: Some(detail),
                status: Some("done".into()),
                suggested: false,
            });
        }
        if let Some(mut s) = find(8) {
            let detail = s.title.clone();
            s.title = "kimi-script".into();
            herdr_importer.push(SourceSession {
                session: s,
                detail: Some(detail),
                status: Some("working".into()),
                suggested: false,
            });
        }
        if let Some(mut s) = find(9) {
            let detail = s.title.clone();
            s.title = "relay-log".into();
            herdr_importer.push(SourceSession {
                session: s,
                detail: Some(detail),
                status: None,
                suggested: true,
            });
        }
        herdr_importer.push(SourceSession {
            session: Session {
                engine: "codex".into(),
                agent: "Codex".into(),
                copies: true,
                id: String::new(),
                title: "scratch-tab".into(),
                folder: format!("{home}/work/repos/studio/importer"),
                moved_from: None,
                last: 0,
                person: true,
                running: false,
                blocked: Some(Blocked::NoSession),
            },
            detail: Some("Unsaved terminal tab".into()),
            status: None,
            suggested: false,
        });

        let mut herdr_other = Vec::new();
        if let Some(mut s) = find(7) {
            let detail = s.title.clone();
            s.title = "release-notes".into();
            herdr_other.push(SourceSession {
                session: s,
                detail: Some(detail),
                status: None,
                suggested: false,
            });
        }
        if let Some(mut s) = find(6) {
            let detail = s.title.clone();
            s.title = "broken-log".into();
            herdr_other.push(SourceSession {
                session: s,
                detail: Some(detail),
                status: None,
                suggested: false,
            });
        }

        let mut herdr_groups = Vec::new();
        if !herdr_importer.is_empty() {
            herdr_groups.push(SourceGroup {
                name: "importer".into(),
                folder: format!("{home}/work/repos/studio/importer"),
                sessions: herdr_importer,
            });
        }
        if !herdr_other.is_empty() {
            herdr_groups.push(SourceGroup {
                name: "release".into(),
                folder: format!("{home}/work/repos/lab/release"),
                sessions: herdr_other,
            });
        }

        let mut t3_sessions = Vec::new();
        for (idx, detail) in [
            (2, Some("worktree: retry-budget".into())),
            (4, None),
            (10, Some("feat/export".into())),
        ] {
            if let Some(mut s) = find(idx) {
                if s.title.is_empty() {
                    s.title = "Relay cleanup".into();
                }
                t3_sessions.push(SourceSession {
                    session: s,
                    detail,
                    status: None,
                    suggested: false,
                });
            }
        }

        let mut sources = Vec::new();
        if !herdr_groups.is_empty() {
            sources.push(Source {
                id: "herdr".into(),
                name: "Herdr".into(),
                groups: herdr_groups,
                imported: self.waiting.len(),
            });
        }
        if !t3_sessions.is_empty() {
            sources.push(Source {
                id: "t3".into(),
                name: "T3 Code".into(),
                groups: vec![SourceGroup {
                    name: "importer".into(),
                    folder: format!("{home}/work/repos/studio/importer"),
                    sessions: t3_sessions,
                }],
                imported: 0,
            });
        }
        sources
    }

    /// A first message made a copy, so somebody can go on with the session again.
    pub fn goes_on(&mut self, thread: ThreadId) {
        self.waiting.retain(|session, id| {
            *id != thread || self.all.iter().any(|s| s.id == *session && !s.copies)
        });
    }
}

fn uuid(i: usize) -> String {
    format!("00000000-0000-4000-8000-{i:012}")
}

/// A thread that somebody has continued already.
pub fn some(world: &mut World) {
    let id = uuid(1);
    if let Ok(thread) = go_on(world, "claude", &id, None)
        && let Some(row) = world.threads.get_mut(&thread)
    {
        row.returned = now() - 50 * HOUR;
        row.since = row.returned;
    }
}

pub fn go_on(
    world: &mut World,
    engine: &str,
    id: &str,
    custom_title: Option<&str>,
) -> Result<ThreadId, CallError> {
    let session = world
        .past
        .all
        .iter()
        .find(|s| s.id == id && s.engine == engine)
        .cloned();
    let refuse = |code, message: &str| {
        Err(CallError {
            code,
            message: message.into(),
        })
    };
    let Some(session) = session else {
        return refuse(ErrorCode::NotFound, "This session is not there any more.");
    };
    if let Some(thread) = world.past.waiting.get(id) {
        return Ok(*thread);
    }
    if session.title == BROKEN {
        return refuse(
            ErrorCode::Internal,
            "This session can't be read: Input/output error (os error 5)",
        );
    }
    let project = match world.projects.iter().find(|p| p.path == session.folder) {
        Some(project) => project.id,
        None => {
            let id = ProjectId(world.next_id());
            let name = session.folder.rsplit('/').next().unwrap_or_default();
            let project = Project {
                id,
                path: session.folder.clone(),
                name: name.into(),
                config: None,
                in_worktree: None,
            };
            world.projects.push(project.clone());
            world.tell(ServerMsg::Project(project), None);
            id
        }
    };
    let Some(account) = world
        .accounts
        .iter()
        .find(|a| a.engine == engine && a.in_use())
        .map(|a| a.id)
    else {
        return refuse(
            ErrorCode::NotFound,
            "None of your accounts can open this session.",
        );
    };
    let thread = ThreadId(world.next_id());
    let title = custom_title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .or_else(|| {
            let t = session.title.trim();
            (!t.is_empty()).then_some(t)
        })
        .unwrap_or("Continued session")
        .to_owned();
    let row = Thread {
        id: thread,
        project,
        title,
        config: Config {
            mode: None,
            account,
            model: None,
            effort: None,
            teleport: None,
            ultracode: false,
        },
        state: State::Idle,
        since: now(),
        returned: now(),
        unseen: false,
        worktree: None,
        elsewhere: None,
        closed: None,
        snoozed: None,
        highlights: vec![],
        highlights_more: 0,
        suggestion: None,
        opened_by: None,
        approach: Default::default(),
    };
    write(world, thread, account, &session);
    world.past.waiting.insert(session.id, thread);
    world.threads.insert(thread, row.clone());
    world.tell(ServerMsg::Thread(row), None);
    Ok(thread)
}

fn write(world: &mut World, thread: ThreadId, account: AccountId, session: &Session) {
    let last = session.last;
    let mut pen = Pen {
        world,
        page: Page::default(),
        live: Live::default(),
        at: last - 3 * HOUR,
        account,
        subagents: vec![],
    };
    let said = |text: &str| {
        let text = text.into();
        Content::Notice(Notice::Said {
            warning: false,
            text,
        })
    };
    pen.turn("The import drops the accents of company names. Find out where, and fix it.");
    pen.item(
        Content::Thinking("The file is read as Latin-1 somewhere.".into()),
        Status::Done,
        SECOND,
    );
    pen.command(
        "Search for encodings",
        "rg -n encoding src",
        "src/read.py:31: open(path, encoding='ascii', errors='ignore')",
    );
    pen.read("read.py", 88);
    pen.edit();
    pen.text("`read.py` opened the file as ASCII and dropped every byte it did not know. It reads UTF-8 now.");
    pen.end(Outcome::Completed);
    pen.at += 4 * MINUTE;

    pen.turn("It looks like this now. Is that right?");
    let notice = "This message had 2 pictures. They are not shown here.";
    pen.item(said(notice), Status::Done, 0);
    pen.agent(
        "Compare the names with the source",
        "Explore",
        Status::Done,
        |pen| {
            let notice = "What this subagent did is in the old session and was not read.";
            pen.item(said(notice), Status::Done, 0);
            pen.text("All 1,204 names are the same as in the source.");
        },
    );
    if let Some(agent) = pen.subagents.last_mut() {
        agent.calls = 23;
        agent.line = "Its work was not read".into();
    }
    pen.at += 9 * SECOND;
    pen.text("Yes. All 1,204 names are the same as in the source.");
    pen.end(Outcome::Completed);

    let compacted = Notice::Compacted {
        before: Some(155_000),
        after: Some(12_400),
    };
    pen.item(Content::Notice(compacted), Status::Done, 0);
    pen.at += 40 * MINUTE;
    pen.turn("Now the exports.");
    pen.command("Run the export", "make export", "wrote 12 files");
    pen.end(Outcome::Stopped);
    pen.at += MINUTE;
    pen.turn("Only the ones of this year, please.");
    pen.end(Outcome::Failed(Failure::Agent {
        message: "API Error: 529 Overloaded. Try again in a moment.".into(),
    }));
    if !matches!(session.engine.as_str(), "claude" | "grok") {
        for turn in &mut pen.page.turns {
            turn.at = 0;
            if let Some(end) = &mut turn.end {
                end.at = 0;
            }
        }
        if let Some(end) = pen.page.turns.last_mut().and_then(|t| t.end.as_mut()) {
            end.at = last;
        }
        for item in &mut pen.page.items {
            item.at = 0;
            item.ended = Some(0);
        }
        for sub in &mut pen.subagents {
            sub.at = 0;
            sub.ended = Some(0);
        }
    }
    pen.at = now();
    let agent = &session.agent;
    let notice = if session.copies {
        format!(
            "Continued here from a session of {agent}. That session is left as it was. If it goes on there before your first message, the agent knows that too, but it is not shown here."
        )
    } else {
        format!(
            "Continued here from a session of {agent}, and not from a copy: {agent} can't make one. What you write here goes into that session. If it goes on somewhere else, the agent knows that too, but it is not shown here."
        )
    };
    pen.item(said(&notice), Status::Done, 0);

    for turn in &mut pen.page.turns {
        turn.account = None;
    }
    pen.live.sessions = vec![account];
    pen.done(thread);
}
