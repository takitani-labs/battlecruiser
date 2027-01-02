mod codex;

use crate::{World, albums, changes, now, phones::Door, pictures::sample};
use bc_proto::*;
use std::collections::{BTreeSet, HashMap};

pub mod acp;
pub mod grid;
pub mod past;
pub mod work;

const SECOND: Millis = 1000;
const MINUTE: Millis = 60 * SECOND;
const HOUR: Millis = 60 * MINUTE;

pub(super) const NAMES: [&str; 9] = [
    "importer",
    "infra",
    "site",
    "api",
    "battlecruiser",
    "ledger",
    "dotfiles",
    "orbit",
    "price-intelligence",
];
/// Where somebody has worked for some weeks.
pub fn recent() -> Vec<Recent> {
    let home = std::env::var("HOME").unwrap_or_default();
    let names = [
        "checkout",
        "harbor",
        "ledger-web",
        "field-notes",
        "relay",
        "atlas-maps",
        "invoices",
        "tide",
        "customer-portal",
        "lantern",
    ];
    let place = |i: usize| match i {
        0..10 => format!("{home}/work/repos/studio/{}", names[i]),
        _ => format!("{home}/work/repos/lab/{}-{i}", names[i % 10]),
    };
    let found = (0..64).map(|i| Recent {
        path: place(i),
        last: now() - (i * i * i) as Millis * 9 * MINUTE,
        repo: i % 11 != 5,
    });
    found.collect()
}

/// This one goes on when it is asked to stop.
pub const DEAF: ThreadId = ThreadId(11);
/// The last one is gone.
const ACCOUNTS: [&str; 5] = [
    "personal-max",
    "client-max",
    "studio-max",
    "team",
    "team-max",
];
const OTHERS: [(&str, &str); 11] = [
    ("Codex", "personal"),
    ("Codex", "client"),
    ("Codex", "studio"),
    ("Kimi", "default"),
    ("Kimi", "client"),
    ("Grok", "default"),
    ("Antigravity", "default"),
    ("Gemini", "personal"),
    ("Gemini", "client"),
    ("OpenCode", "default"),
    ("Muse", "default"),
];

/// Everything our Markdown has to draw.
pub const RICH: &str = "\
The retry never counts a 429 as an attempt, so the budget is **never spent**. It counts now, and the wait is \
capped at `90 s`.

## What changed

1. `retry.py` adds the attempt *before* it looks at the status code:
   ```python
   attempts += 1
   if response.status == 429:
       wait(min(response.retry_after, 90))
   ```
2. The server sends `Retry-After` as seconds and as a date. Both are read.
   - Seconds win when both are there.
   - A date in the past means *now*.

| Endpoint | Before | After |
|---|---:|---:|
| `/v2/bulk` | forever | 5 |
| `/v2/rows` | 12 | 5 |

> The bulk endpoint returns 429 for up to two minutes. [Its docs](https://example.com/limits) say so.

- [x] A test for the date form
- [ ] A test for the cap

---

A line that is much longer than the column: `cargo test --workspace --locked --no-fail-fast -- --test-threads=1 --nocapture importer::retry::tests::gives_up`.
";

const PYTEST: &str = "\
F
>       assert server.hits == 5
E       assert 1 == 5
E        +  where 1 = <FakeServer 127.0.0.1:41873>.hits
FAILED tests/test_retry.py::test_retry_gives_up - assert 1 == 5";

pub const DIFF: &str = "\
@@ -13,6 +13,9 @@ from importer.retry import RetryPolicy
 def test_retry_gives_up(server):
-    server.reply(status=429)
+    server.reply(status=429, retry_after=1, times=6)
     policy = RetryPolicy(budget=5)
-    fetch(server.url, policy)
+    with pytest.raises(RetryBudgetSpent) as spent:
+        fetch(server.url, policy)
+    assert spent.value.attempts == 5
+    assert server.hits == 5  # 429 spends the budget
 
 def test_wait_is_capped(server, clock):
     server.reply(status=429, retry_after=600)
@@ -60,3 +63,4 @@ def test_wait_is_capped(server, clock):
     assert clock.slept == 90
     assert server.hits == 2
+    assert not server.open
 ";

pub fn tool(name: &str, kind: ToolKind, label: &str, detail: &str, note: &str) -> Tool {
    Tool {
        name: name.into(),
        kind,
        label: label.into(),
        detail: detail.into(),
        note: note.into(),
        changed: None,
        outside: None,
    }
}

pub fn parts(all: &[(Format, String)]) -> Vec<Part> {
    let part = |(format, text): &(Format, String)| {
        let bytes = text.len() as u64;
        Part {
            format: *format,
            before: 0,
            bytes,
            total: bytes,
            file: None,
            picture: None,
        }
    };
    all.iter().map(part).collect()
}

/// Each agent has one conversation in a thread, whichever of its accounts has it.
pub fn talks(sessions: &mut Vec<AccountId>, account: AccountId, all: &[Account]) {
    let engine = |id| all.iter().find(|a| a.id == id).map(|a| &a.engine);
    sessions.retain(|id| engine(*id) != engine(account));
    sessions.push(account);
}

/// Writes one thread, with ids that only grow.
pub struct Pen<'a> {
    world: &'a mut World,
    pub page: Page,
    live: Live,
    pub at: Millis,
    account: AccountId,
    subagents: Vec<Subagent>,
}

impl Pen<'_> {
    pub fn turn(&mut self, text: &str) {
        self.message(text, vec![]);
    }

    pub fn message(&mut self, text: &str, pictures: Vec<Picture>) {
        let prompt = Prompt {
            text: text.into(),
            pictures,
        };
        self.world.last_id += 1;
        let id = TurnId(self.world.last_id);
        let (account, at) = (self.account, self.at);
        self.page.turns.push(Turn {
            id,
            account: Some(account),
            by_agent: prompt.is_empty(),
            at,
            end: None,
        });
        if !prompt.is_empty() {
            self.item(Content::User(prompt), Status::Done, 0);
        }
    }

    pub fn end(&mut self, outcome: Outcome) {
        let end = End {
            at: self.at,
            outcome,
        };
        if let Some(turn) = self.page.turns.last_mut() {
            turn.end = Some(end);
        }
    }

    fn item(&mut self, content: Content, status: Status, took: Millis) -> ItemId {
        self.world.last_id += 1;
        let id = ItemId(self.world.last_id);
        let turn = self
            .page
            .turns
            .last()
            .filter(|t| t.end.is_none())
            .map(|t| t.id);
        let at = self.at;
        self.at += took;
        let ended = (status != Status::Running).then_some(self.at);
        self.page.items.push(Item {
            id,
            turn,
            at,
            ended,
            status,
            content,
            parts: vec![],
        });
        id
    }

    pub fn text(&mut self, text: &str) {
        self.item(Content::Text(text.into()), Status::Done, 3 * SECOND);
    }

    pub fn call(&mut self, tool: Tool, status: Status, took: Millis, bodies: &[(Format, String)]) {
        let id = self.item(Content::Tool(tool), status, took);
        if let Some(item) = self.page.items.last_mut() {
            item.parts = parts(bodies);
        }
        let texts = bodies.iter().map(|(_, text)| text.clone()).collect();
        self.world.bodies.insert(id, texts);
    }

    pub fn command(&mut self, label: &str, command: &str, output: &str) {
        let bodies = [
            (Format::Command, command.into()),
            (Format::Output, output.into()),
        ];
        let call = tool("Bash", ToolKind::Command, label, command, "");
        self.call(call, Status::Done, 1700, &bodies);
    }

    pub fn read(&mut self, file: &str, lines: u32) {
        let text: String = (1..=lines)
            .map(|n| format!("value_{n} = compute({n})\n"))
            .collect();
        let call = tool(
            "Read",
            ToolKind::Read,
            &format!("Read {file}"),
            "src",
            &format!("{lines} lines"),
        );
        self.call(
            call,
            Status::Done,
            40,
            &[(Format::Source { from: 1 }, text)],
        );
    }

    fn failed_test(&mut self) {
        let command = "pytest tests/test_retry.py";
        let full = "pytest tests/test_retry.py -q --maxfail=1";
        let bodies = [
            (Format::Command, full.into()),
            (Format::Output, PYTEST.into()),
        ];
        let call = tool(
            "Bash",
            ToolKind::Command,
            "Run the retry tests",
            command,
            "exit 1",
        );
        self.call(call, Status::Failed, 12 * SECOND, &bodies);
    }

    pub fn edit(&mut self) {
        let mut call = tool(
            "Edit",
            ToolKind::Edit,
            "Edit test_retry.py",
            "importer/tests",
            "",
        );
        call.changed = Some(Changed {
            added: 38,
            removed: 2,
        });
        self.call(call, Status::Done, 60, &[(Format::Diff, DIFF.into())]);
    }

    /// Hands something to a subagent, whose part `work` writes. The next thing here happens at the same time.
    fn agent(&mut self, title: &str, sort: &str, status: Status, work: impl FnOnce(&mut Pen<'_>)) {
        let call = tool(
            "Agent",
            ToolKind::Agent,
            &format!("Agent: {title}"),
            sort,
            "",
        );
        let id = self.item(Content::Tool(call), status, 0);
        let page = Page {
            turns: vec![Turn {
                id: TurnId(id.0),
                account: Some(self.account),
                by_agent: false,
                at: self.at,
                end: None,
            }],
            ..Default::default()
        };
        let mut pen = Pen {
            world: &mut *self.world,
            page,
            live: Live::default(),
            at: self.at,
            account: self.account,
            subagents: vec![],
        };
        let asked = format!("{title}. Say what you find in a few sentences.");
        pen.item(Content::User(asked.into()), Status::Done, 0);
        if let Some(first) = pen.page.items.first_mut() {
            first.id = id;
        }
        work(&mut pen);
        pen.at += 6 * SECOND;
        let ended = (status != Status::Running).then_some(pen.at);
        match status {
            Status::Running => pen.live.activity = Activity::Working,
            Status::Done => pen.end(Outcome::Completed),
            Status::Stopped => pen.end(Outcome::Stopped),
            Status::Failed => pen.end(Outcome::Failed(Failure::Agent {
                message: "API Error: 529 Overloaded".into(),
            })),
        }
        let subagents = std::mem::take(&mut pen.subagents);
        let mut entry = Subagent {
            id,
            work: None,
            parent: None,
            account: Some(self.account),
            engine: None,
            opened: None,
            title: title.into(),
            sort: sort.into(),
            status,
            at: self.at,
            ended,
            calls: 0,
            line: String::new(),
        };
        count(&mut entry, &pen.page);
        pen.done(ThreadId(id.0));
        self.subagents.push(entry);
        self.subagents
            .extend(subagents.into_iter().map(|inside| Subagent {
                parent: inside.parent.or(Some(id)),
                ..inside
            }));
        if let Some(call) = self.page.items.last_mut() {
            call.ended = ended;
        }
    }

    /// The last subagent is an agent of its own, which a command started.
    fn outside(&mut self, engine: &str) {
        let mut accounts = self.world.accounts.iter();
        let account = accounts.find(|a| a.engine == engine).map(|a| a.id);
        let Some(entry) = self.subagents.last_mut() else {
            return;
        };
        (entry.account, entry.engine) = (account, Some(engine.into()));
        if let Some(t) = self.world.transcripts.get_mut(&entry.thread()) {
            for turn in &mut t.page.turns {
                turn.account = account;
            }
        }
        let mut items = self.page.items.iter_mut();
        if let Some(Item {
            content: Content::Tool(call),
            ..
        }) = items.find(|item| item.id == entry.id)
        {
            let engine = engine.into();
            call.outside = Some(Outside {
                engine,
                account,
                thread: None,
            });
        }
    }

    fn done(self, thread: ThreadId) {
        let mut live = self.live;
        for turn in &self.page.turns {
            if let Some(account) = turn.account {
                talks(&mut live.sessions, account, &self.world.accounts);
            }
        }
        let albums = albums::list(&self.page, &self.subagents, &self.world.transcripts);
        let transcript = Transcript {
            page: self.page,
            live,
            subagents: self.subagents,
            albums,
        };
        self.world.transcripts.insert(thread, transcript);
    }
}

/// How many calls it has made, and the last thing it did.
pub fn count(entry: &mut Subagent, page: &Page) {
    let calls = page.items.iter().filter_map(|i| match &i.content {
        Content::Tool(tool) => Some(&tool.label),
        _ => None,
    });
    entry.calls = calls.count() as u32;
    let line = page.items.iter().rev().find_map(|i| match &i.content {
        Content::Tool(tool) => Some(tool.label.as_str()),
        Content::Text(text) => text.lines().next(),
        _ => None,
    });
    entry.line = line.unwrap_or_default().replace("**", "");
}

fn model(id: &str, name: &str, efforts: &[&str]) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        efforts: efforts.iter().map(|e| e.to_string()).collect(),
        efforts_later: false,
        effort: None,
        ultracode: false,
    }
}

/// What the account has set for itself.
fn config(accounts: &[Account], at: usize) -> Config {
    let account = &accounts[at];
    Config {
        mode: None,
        account: account.id,
        model: account.models.first().map(|m| m.id.clone()),
        effort: account.effort.clone(),
        teleport: None,
        ultracode: false,
    }
}

pub fn setup(world: &mut World, first: bool, new: usize) {
    let mut agents = vec![];
    for a in &mut world.accounts {
        if first {
            a.used = None;
        }
        if !agents.iter().any(|other: &Account| other.agent == a.agent) {
            agents.push(a.clone());
        }
    }
    world.search = (!first).then_some(true);
    for (i, mut a) in agents.into_iter().cycle().take(new).enumerate() {
        a.id = AccountId(world.accounts.len() as i64 + 1);
        a.name = format!("new-{}", i + 1);
        a.home = format!("/home/me/.{}-profiles/{}", a.engine, a.name);
        a.present = true;
        a.used = None;
        world.accounts.push(a);
    }
}

pub fn world(
    threads: usize,
    rows: usize,
    folders: usize,
    subagents: usize,
    shots: usize,
    bare: bool,
    agents: bool,
) -> World {
    let efforts = ["low", "medium", "high", "xhigh", "max"];
    let others = if agents { &OTHERS[..] } else { &[] };
    let names = ACCOUNTS.map(|name| ("Claude", name));
    let names = names.iter().chain(others);
    let models = |agent: &str| match agent {
        "Codex" => codex::models(),
        _ => vec![
            Model {
                ultracode: true,
                ..model("opus", "Opus 5.6", &efforts)
            },
            model("sonnet", "Sonnet 5.6", &efforts[..4]),
            model("haiku", "Haiku 5.5", &[]),
        ],
    };
    let account = |(i, (agent, name)): (usize, &(&str, &str))| Account {
        modes: match *agent {
            "Claude" => [
                ("auto", "auto", "blocks or asks about what looks risky"),
                (
                    "acceptEdits",
                    "accept edits",
                    "edits files, asks before commands",
                ),
                ("default", "manual", "asks before edits and commands"),
            ]
            .map(|(id, name, does)| ModeChoice {
                id: id.into(),
                name: name.into(),
                does: does.into(),
            })
            .into(),
            _ => vec![],
        },
        id: AccountId(i as i64 + 1),
        engine: agent.to_lowercase(),
        agent: agent.to_string(),
        shares: ["Claude", "Codex"].contains(agent),
        signs_in: !["Gemini", "OpenCode", "Muse"].contains(agent),
        name: name.to_string(),
        home: format!("/home/me/.{}-profiles/{name}", agent.to_lowercase()),
        used: Some(true),
        present: *name != "team-max",
        models: models(agent),
        model: (*name != "client-max").then(|| models(agent)[0].id.clone()),
        effort: Some("xhigh".into()),
        defaults: Defaults::default(),
        limited_until: (*name == "studio-max").then(|| now() + 70 * MINUTE),
        mode: Some(Mode {
            name: match *agent {
                _ if *name == "client-max" => "default",
                "Claude" => "bypass permissions",
                "Codex" => "danger full access",
                "Kimi" => "auto",
                "Grok" => "always approve",
                "Antigravity" => "skip permissions",
                "Gemini" => "yolo",
                _ => "allow all",
            }
            .into(),
            full: *name != "client-max",
        }),
        quota: match *agent {
            "Claude" | "Codex" => Some(Quota {
                short: None,
                long: Some(Used {
                    percent: (i * 37 % 100) as u8,
                    renews: Some(now() + (i as i64 * 5 % 7 + 1) * 20 * 60 * MINUTE),
                }),
            }),
            _ => None,
        },
    };
    let mut world = World {
        off: BTreeSet::new(),
        releases: vec![],
        replies: ["Run the tests", "Go ahead", "Show the diff", "Commit"]
            .into_iter()
            .map(|text| QuickReply {
                norm: text.to_lowercase(),
                text: text.into(),
                pinned: text == "Run the tests",
            })
            .collect(),
        search: Some(true),
        in_worktrees: true,
        skills: vec![Skill::Yamato.usual()],
        accounts: names.enumerate().map(account).collect(),
        signed_in: BTreeSet::new(),
        projects: vec![],
        threads: HashMap::new(),
        interrupted: Default::default(),
        transcripts: HashMap::new(),
        bodies: HashMap::new(),
        programs: HashMap::new(),
        drafts: HashMap::new(),
        unsent: HashMap::new(),
        shells: crate::shells::some(),
        pictures: HashMap::new(),
        small: HashMap::new(),
        shots,
        last_id: threads.max(1000) as i64,
        folders,
        subagents,
        hurry: false,
        door: Door::new("off", 0, 0, 0),
        past: past::Past::default(),
        tabs: Default::default(),
        links: Default::default(),
        voice: Default::default(),
        agent_hint: Default::default(),
        translation: Default::default(),
        clients: HashMap::new(),
    };
    if bare {
        return world;
    }
    for (i, name) in NAMES.iter().enumerate() {
        world.projects.push(Project {
            id: ProjectId(i as i64 + 1),
            path: format!("{}/{name}", std::env::temp_dir().display()),
            name: name.to_string(),
            config: (*name != "price-intelligence")
                .then(|| config(&world.accounts, i % ACCOUNTS.len())),
            in_worktree: None,
        });
    }

    let limit = State::Limited {
        until: Some(now() + 72 * MINUTE),
    };
    let known: [codex::Known; 13] = [
        (
            "Pick a retry budget for the bulk endpoint",
            0,
            1,
            State::Question,
            5 * MINUTE,
            false,
        ),
        (
            "Rotate the staging database password",
            1,
            3,
            State::Approval,
            MINUTE,
            false,
        ),
        (
            "Fix the retry loop in the importer",
            0,
            1,
            State::Working,
            72 * SECOND,
            false,
        ),
        (
            "Rebuild the 2024 pages",
            2,
            3,
            State::Background,
            12 * MINUTE,
            false,
        ),
        (
            "Parser drops accents in company names",
            3,
            0,
            limit,
            2 * MINUTE,
            false,
        ),
        (
            "Socket handshake with versions",
            4,
            4,
            State::Idle,
            3 * MINUTE,
            true,
        ),
        (
            "Backfill the missing invoices from the bank export",
            5,
            2,
            State::Failed,
            9 * MINUTE,
            true,
        ),
        (
            "Keep the terminal font size across monitors",
            6,
            0,
            State::Idle,
            41 * MINUTE,
            true,
        ),
        (
            "Everything that can go wrong",
            7,
            2,
            State::Idle,
            2 * HOUR,
            false,
        ),
        ("A very long thread", 0, 1, State::Idle, 3 * HOUR, false),
        (
            "A thread that runs for a long time",
            8,
            0,
            State::Working,
            4 * HOUR,
            false,
        ),
        (
            "Check every page of the site",
            2,
            0,
            State::Working,
            4 * MINUTE,
            false,
        ),
        (
            "Go through the whole archive",
            5,
            1,
            State::Working,
            5 * HOUR,
            false,
        ),
    ];
    let more = if agents { &codex::THREADS[..] } else { &[] };
    let known: Vec<_> = known.iter().chain(more).collect();
    let threads = if threads == 0 {
        0
    } else {
        threads.max(known.len())
    };
    for i in 0..threads {
        let id = ThreadId(i as i64 + 1);
        let (title, project, account, state, ago, unseen) = match known.get(i) {
            Some((title, project, account, state, ago, unseen)) => {
                (title.to_string(), *project, *account, *state, *ago, *unseen)
            }
            None if id == ThreadId(22) => (
                "Review the café menus".into(),
                2,
                0,
                State::Idle,
                25 * MINUTE,
                false,
            ),
            None if id == albums::SHOTS => (
                "Photograph every screen of the app".into(),
                6,
                0,
                State::Idle,
                50 * MINUTE,
                false,
            ),
            None => {
                let what = ["Split", "Rename", "Speed up", "Explain", "Remove"][i % 5];
                let title = format!("{what} the {} step number {i}", NAMES[i % 7]);
                (
                    title,
                    i % NAMES.len(),
                    i % world.accounts.len(),
                    State::Idle,
                    i as i64 * 20 * MINUTE,
                    false,
                )
            }
        };
        let since = now() - ago;
        let path = &world.projects[project].path;
        let worktree = changes::worktree(id, &title, path);
        let (project, config) = (
            ProjectId(project as i64 + 1),
            config(&world.accounts, account),
        );
        let (highlights, highlights_more) = sample_highlights(id, since);
        let thread = Thread {
            id,
            project,
            title,
            config,
            state,
            since,
            returned: since,
            unseen,
            worktree,
            elsewhere: changes::elsewhere(id, path),
            closed: None,
            snoozed: None,
            highlights,
            highlights_more,
            suggestion: None,
            opened_by: None,
            approach: Default::default(),
        };
        world.threads.insert(id, thread);
        write(&mut world, id, account, since, rows, agents);
        if id == ThreadId(6)
            && let Some(turn) = world.transcripts[&id].page.turns.last()
            && let Some(thread) = world.threads.get_mut(&id)
        {
            thread.suggestion = Some(Suggestion {
                turn: turn.id,
                text: "Test the handshake with an older client".into(),
            });
        }
    }
    // The agent of the third thread opened these.
    for (id, title) in [
        (19, "Write the spec of the retry loop"),
        (28, "Put the new retry loop in place"),
        (37, "Review the new retry loop"),
    ] {
        if id > known.len()
            && let Some(thread) = world.threads.get_mut(&ThreadId(id as i64))
        {
            thread.title = title.into();
            thread.opened_by = Some(ThreadId(3));
        }
    }
    world
}

fn sample_highlights(id: ThreadId, since: Millis) -> (Vec<Highlight>, u32) {
    match id.0 {
        1 => (
            vec![
                Highlight {
                    at: since,
                    text: "Added Retry-After date header parsing and 90s cap".into(),
                },
                Highlight {
                    at: since - 12 * MINUTE,
                    text: "Found 429 responses were skipped from the attempt counter".into(),
                },
                Highlight {
                    at: since - 28 * MINUTE,
                    text: "Reproduced infinite retry loop on /v2/bulk endpoint".into(),
                },
            ],
            0,
        ),
        2 => (
            vec![
                Highlight {
                    at: since,
                    text: "Waiting for approval to run database migration on staging".into(),
                },
                Highlight {
                    at: since - 18 * MINUTE,
                    text: "Drafted index migration for slow tenant queries".into(),
                },
            ],
            2,
        ),
        _ if id.0 <= 12 => (
            vec![
                Highlight {
                    at: since,
                    text: "Updated tests and verified green workspace build".into(),
                },
                Highlight {
                    at: since - 15 * MINUTE,
                    text: "Investigated failing edge case and patched handler".into(),
                },
            ],
            0,
        ),
        _ => (vec![], 0),
    }
}

fn write(
    world: &mut World,
    id: ThreadId,
    account: usize,
    since: Millis,
    rows: usize,
    agents: bool,
) {
    let account = AccountId(account as i64 + 1);
    let (page, live) = (Page::default(), Live::default());
    let mut pen = Pen {
        world,
        page,
        live,
        at: since - 20 * MINUTE,
        account,
        subagents: vec![],
    };
    match id.0 {
        1 => {
            pen.turn("The bulk import dies when the server is busy. Make it survive.");
            pen.text("There is one decision that is yours.");
            let call = tool(
                "AskUserQuestion",
                ToolKind::Question,
                "2 questions",
                "Retry budget, Where",
                "",
            );
            pen.call(call, Status::Running, 0, &[]);
            let choice = |label: &str, text: &str, preview: Option<&str>| Choice {
                label: label.into(),
                text: text.into(),
                preview: preview.map(str::to_owned),
            };
            let budget = Question {
                header: "Retry budget".into(),
                text: "The bulk endpoint returns 429 for up to two minutes. How many attempts may one import \
                       spend before it gives up?"
                    .into(),
                multi: false,
                choices_only: false,
                choices: vec![
                    choice("5 attempts", "Same as the other endpoints. A bulk import can still fail.", None),
                    choice("12 attempts", "Covers the two minutes. The slowest import takes 9 minutes.", Some("budget = 12\ncap = 90")),
                ],
            };
            let place = Question {
                header: "Where".into(),
                text: "Which endpoints should get it?".into(),
                multi: true,
                choices_only: false,
                choices: vec![
                    choice("Bulk", "", None),
                    choice("Rows", "Rarely busy.", None),
                    choice("Files", "", None),
                ],
            };
            let ask = Ask::Questions(vec![budget, place]);
            pen.live.asks.push(OpenAsk { id: AskId(1), ask });
            pen.live.activity = Activity::Working;
        }
        2 => {
            pen.turn("Rotate the staging password.");
            pen.agent(
                "Find where the password is used",
                "Explore · Haiku 5.5",
                Status::Running,
                |pen| {
                    pen.read("deploy/staging.env", 12);
                },
            );
            let command = "psql \"$STAGING_URL\" -c \"alter role app with password :new\"";
            let call = tool(
                "Bash",
                ToolKind::Command,
                "Change the role's password",
                command,
                "",
            );
            pen.call(
                call,
                Status::Running,
                0,
                &[(Format::Command, command.into())],
            );
            let ask = Ask::Approval {
                title: "Run a command".into(),
                subject: command.into(),
                reason: "A hook asks for it: writes to a database.".into(),
            };
            pen.live.asks.push(OpenAsk { id: AskId(2), ask });
            pen.live.activity = Activity::Working;
        }
        3 => {
            pen.account = AccountId(1);
            pen.turn(
                "The importer loops forever when the server returns 429. Find out why and fix it.",
            );
            pen.item(
                Content::Thinking("The loop only ends when attempts reach the budget.".into()),
                Status::Done,
                900,
            );
            for i in 0..24 {
                pen.command(
                    &format!("Search for retries, step {i}"),
                    "rg -n retry src",
                    "src/retry.py:12: attempts = 0",
                );
            }
            pen.read("retry.py", 220);
            pen.failed_test();
            pen.edit();
            pen.text("The retry never counts a 429 as an attempt, so the budget is never spent. It counts now, and the wait is capped at 90 s.\n\n- `retry.py` adds the attempt before it looks at the status code.\n- The server sends `Retry-After` as seconds and as a date. Both are read.\n\nThe rules are in docs/retry.md, and `docs/later.md` has what is left.");
            pen.end(Outcome::Completed);
            let switched = Notice::Switched {
                from: AccountId(1),
                to: AccountId(2),
            };
            pen.item(Content::Notice(switched), Status::Done, 0);
            pen.account = AccountId(2);
            pen.at = since;
            pen.turn("Now add a test for it.");
            pen.text("I will write the failing case first.");
            for _ in 0..9 {
                pen.command("List the tests", "ls tests", "conftest.py\ntest_retry.py");
            }
            for file in ["conftest.py", "test_retry.py", "server.py"] {
                pen.read(file, 60);
            }
            pen.failed_test();
            pen.edit();
            pen.at = now() - 8 * SECOND;
            let command = "pytest tests/test_retry.py -q";
            let call = tool(
                "Bash",
                ToolKind::Command,
                "Run the retry tests",
                command,
                "",
            );
            pen.call(
                call,
                Status::Running,
                0,
                &[(Format::Command, command.into())],
            );
            pen.live.activity = Activity::Working;
            let request = RequestId::from_u128(7);
            let prompt = Prompt {
                text: "Also cover the date form of the header.".into(),
                pictures: vec![sample(8)],
            };
            let state = PendingState::Waiting;
            pen.live.pending.push(Pending {
                request,
                prompt,
                state,
            });
        }
        4 => work::write(&mut pen),
        5 => {
            pen.turn("Accents disappear from company names.");
            pen.read("parser.py", 340);
            let until = Some(now() + 72 * MINUTE);
            pen.end(Outcome::Failed(Failure::Limit {
                name: "5-hour limit".into(),
                until,
            }));
        }
        6 => {
            pen.turn(&format!(
                "Here is the trace.\n\n{}",
                "2026-12-23T02:14:07Z WARN importer: 429 from /v2/bulk\n".repeat(212)
            ));
            pen.command(
                "Find the handshake",
                "rg -n handshake",
                &"src/socket.rs:40: fn handshake()\n".repeat(4312),
            );
            pen.text(&format!("{RICH}\n").repeat(220));
            pen.end(Outcome::Completed);
        }
        7 => {
            pen.turn("Backfill the invoices that the bank export has and we do not.");
            pen.command(
                "Compare the two lists",
                "comm -13 ours.txt theirs.txt | head",
                "2024-0113\n2024-0200",
            );
            let error = "Error: heap out of memory\n    at main (cli.js:1:1)".into();
            pen.at += 4 * MINUTE;
            pen.end(Outcome::Failed(Failure::Exited {
                code: Some(1),
                signal: None,
                error,
            }));
            pen.at += 4 * MINUTE;
            pen.turn("Go on.");
            pen.at += 2 * SECOND;
            pen.end(Outcome::Failed(Failure::SignedOut {
                command: "CLAUDE_CONFIG_DIR=~/.claude-profiles/studio-max claude auth login".into(),
            }));
        }
        8 => {
            for (words, photos) in [
                ("Keep the terminal this size.", vec![sample(1)]),
                ("", vec![sample(2)]),
                ("Compare the three windows.", (3..=5).map(sample).collect()),
                ("The widest and the longest.", vec![sample(6), sample(7)]),
            ] {
                pen.message(words, photos);
                pen.text("I will check the layout.");
                pen.end(Outcome::Completed);
            }
            albums::every_state(&mut pen);
        }
        9 => {
            let failures = [
                Failure::NoProgram {
                    path: "/home/me/.local/bin/claude".into(),
                },
                Failure::NoFolder {
                    path: "/home/me/work/repos/orbit".into(),
                },
                Failure::SignedOut {
                    command: "CLAUDE_CONFIG_DIR=~/.claude-profiles/studio-max claude auth login"
                        .into(),
                },
                Failure::Limit {
                    name: "weekly limit".into(),
                    until: None,
                },
                Failure::NoSession,
                Failure::SessionLost,
                Failure::Exited {
                    code: None,
                    signal: Some(9),
                    error: String::new(),
                },
                Failure::DaemonStopped,
                Failure::Agent {
                    message: "API Error: 500 Internal server error".into(),
                },
            ];
            for (i, failure) in failures.into_iter().enumerate() {
                pen.turn(&format!("Attempt {}", i + 1));
                pen.end(Outcome::Failed(failure));
                pen.at += MINUTE;
            }
            pen.turn("Stop this one.");
            pen.command("Wait", "sleep 100", "");
            pen.end(Outcome::Stopped);
            let compacted = Notice::Compacted {
                before: Some(84_000),
                after: Some(12_000),
            };
            pen.item(Content::Notice(compacted), Status::Done, 0);
            let said = |warning, text: &str| {
                Content::Notice(Notice::Said {
                    warning,
                    text: text.into(),
                })
            };
            pen.item(
                said(true, "Opus 5.6 is busy, so Sonnet 5.6 answers this turn."),
                Status::Done,
                0,
            );
            pen.item(
                said(
                    false,
                    "The conversation was cleared. The agent no longer knows what is above.",
                ),
                Status::Done,
                0,
            );
            pen.turn("");
            pen.text("The build finished. In `src/`, see `src/code.rs:80-98` for the colours. The license is in `../../LICENSE`. The page of the phone is `phone/page/app.html`. The logo is `assets/logo/icon.png` and the font is `assets/fonts/Inter-Regular.ttf`. I couldn't find `assets/missing.pdf`.");
            pen.end(Outcome::Completed);
            for state in [PendingState::NotSent, PendingState::Unsure] {
                let request = RequestId::from_u128(pen.live.pending.len() as u128 + 1);
                let mut prompt = Prompt::from(format!("A message that is {state:?}."));
                if state == PendingState::NotSent {
                    prompt.pictures.push(sample(9));
                }
                pen.live.pending.push(Pending {
                    request,
                    prompt,
                    state,
                });
            }
        }
        10 => {
            while pen.page.items.len() < rows {
                let n = pen.page.turns.len();
                let pictures = (n % 5 == 4).then(|| sample(n as u64 + 100));
                pen.message(
                    &format!("Message {n} of a long thread."),
                    pictures.into_iter().collect(),
                );
                for _ in 0..n % 7 {
                    pen.command("List the tests", "ls tests", "conftest.py\ntest_retry.py");
                }
                if n.is_multiple_of(5) {
                    pen.failed_test();
                    pen.edit();
                }
                pen.text(if n.is_multiple_of(3) {
                    RICH
                } else {
                    "Done. The change is small and the tests pass."
                });
                pen.end(Outcome::Completed);
                pen.at += MINUTE;
            }
        }
        11 => {
            pen.at = since;
            pen.turn("Import the whole archive.");
            pen.text("This takes some hours.");
            pen.live.activity = Activity::Retrying {
                attempt: 3,
                of: 10,
                at: now() + 5 * MINUTE,
                why: "Claude's API is busy".into(),
            };
        }
        12 => check_the_site(&mut pen, since),
        13 => go_through_the_archive(&mut pen, since),
        14..=20 if agents => codex::write(&mut pen, id),
        22 => {
            pen.at = since - 4 * HOUR;
            for n in 1..=240 {
                let mut prompt = Prompt::from(format!("Check the prices on café menu {n}."));
                if n % 9 == 0 {
                    prompt.text.push_str(" [Image #1]");
                    prompt.pictures.push(sample(1));
                }
                if n % 17 == 0 {
                    prompt
                        .text
                        .push_str(&"\nCompare every line with last week's specials.".repeat(100));
                }
                if n % 5 == 0 {
                    let entry = PromptEntry {
                        id: ItemId(pen.world.next_id()),
                        at: pen.at,
                        unsent: true,
                        prompt,
                    };
                    pen.world
                        .unsent
                        .entry(Place::Thread(id))
                        .or_default()
                        .push(entry);
                } else {
                    pen.message(&prompt.text, prompt.pictures);
                    pen.text("The prices agree.");
                    pen.end(Outcome::Completed);
                }
                pen.at += MINUTE;
            }
        }
        _ if id == albums::SHOTS => {
            pen.at = since - 9 * HOUR;
            let shots = pen.world.shots;
            albums::many(&mut pen, shots);
        }
        n => {
            pen.turn(&format!("Look at step number {n}."));
            pen.command(
                "Look at the step",
                "git log -3 --oneline",
                "1a2b3c4 Split the step",
            );
            pen.text("It is used in two places. Both work.");
            pen.end(Outcome::Completed);
        }
    }
    pen.done(id);
}

/// A subagent in each state, three deep.
fn check_the_site(pen: &mut Pen<'_>, since: Millis) {
    pen.at = since;
    pen.turn("Check every page of the site and fix what is out of date. Split it up.");
    pen.text("I will first look at what there is.");
    pen.agent(
        "List the pages",
        "Explore · Haiku 5.5",
        Status::Done,
        |pen| {
            for n in 0..12 {
                let list = "guides/start.html\nguides/limits.html";
                pen.command(&format!("List folder {n}"), "ls pages", list);
            }
            pen.failed_test();
            pen.text(RICH);
        },
    );
    pen.agent(
        "Read the old sitemap",
        "Explore · Haiku 5.5",
        Status::Failed,
        |pen| {
            pen.read("sitemap.xml", 340);
        },
    );
    pen.at += MINUTE;
    pen.text("There are 212 pages. Each of the others takes a part of them.");
    pen.agent(
        "Compare the pages with the archive of last year",
        "general-purpose",
        Status::Stopped,
        |pen| {
            for n in 0..5 {
                pen.read(&format!("archive_{n}.html"), 80);
            }
        },
    );
    // Codex names no sort, and before its first call there is nothing else to say about it.
    pen.agent("count_words", "", Status::Running, |_| {});
    pen.agent(
        "Ask Codex for the redirects",
        "gpt-6.3-astra · xhigh",
        Status::Running,
        |pen| {
            pen.read("redirects.map", 96);
            pen.text("The map has 96 rules. 14 of them lead to a page that is gone.");
        },
    );
    pen.outside("codex");
    pen.agent(
        "Check the links of the guides",
        "general-purpose",
        Status::Running,
        |pen| {
            pen.text(
                "The guides link to each other and to other sites. Those go to another agent.",
            );
            pen.agent(
                "List all links",
                "Explore · Haiku 5.5",
                Status::Done,
                |pen| {
                    pen.command(
                        "Find every link",
                        "rg -o 'href=[^ >]+' guides",
                        "href=/start",
                    );
                    pen.text("There are 318 links, 41 of them to other sites.");
                },
            );
            pen.agent(
                "Follow the links to other sites",
                "Explore · Haiku 5.5",
                Status::Running,
                |pen| {
                    for n in 0..26 {
                        pen.command(&format!("Ask for link {n}"), "curl -sI", "HTTP/2 200");
                    }
                    pen.text("Four of them answer with a redirect.");
                    pen.agent(
                        "Read where the redirects lead",
                        "Explore · Haiku 5.5",
                        Status::Running,
                        |pen| pen.command("Follow the first one", "curl -sIL", "HTTP/2 301"),
                    );
                },
            );
            pen.edit();
        },
    );
    pen.agent(
        "Rewrite the pages that name an old version, and list those where that is not enough",
        "writer",
        Status::Running,
        |pen| {
            for n in 0..7 {
                pen.read(&format!("guide_{n}.md"), 120);
                pen.edit();
            }
            for n in 9010..9014 {
                pen.photograph(n);
            }
        },
    );
    pen.text("Two are at work. I will go through the start page meanwhile.");
    pen.at = now() - 8 * SECOND;
    pen.agent(
        "Take back this one",
        "Explore · Haiku 5.5",
        Status::Running,
        |pen| {
            pen.read("index.html", 40);
        },
    );
    pen.live.activity = Activity::Working;
}

/// As many as there are after weeks. The last fifty run, and the first of those has done very much.
fn go_through_the_archive(pen: &mut Pen<'_>, since: Millis) {
    let all = pen.world.subagents;
    let done = all.saturating_sub(50);
    let letter = |pen: &mut Pen<'_>, n: usize, status: Status, steps: usize| {
        let sort = [
            "Explore · Haiku 5.5",
            "general-purpose · Opus 5.6",
            "archivist · Sonnet 5.6",
        ][n % 3];
        pen.at += SECOND;
        pen.agent(&format!("Read letter {n}"), sort, status, |pen| {
            for step in 0..steps {
                let label = format!("Read page {step}");
                pen.command(&label, "cat page.txt", "Dear Sir or Madam,");
                if step % 9 == 8 {
                    pen.text(&format!("Page {step} says nothing about the harbour."));
                }
            }
            if status != Status::Running {
                pen.text("It asks for the price of a boat.");
            }
        });
    };
    pen.at = since - (done as Millis / 10 + 1) * MINUTE;
    for first in (0..done).step_by(10) {
        pen.turn(&format!("Go through box {} of the archive.", first / 10));
        for n in first..(first + 10).min(done) {
            let status = match n % 17 {
                3 => Status::Failed,
                9 => Status::Stopped,
                _ => Status::Done,
            };
            letter(pen, n, status, n % 9);
        }
        pen.at += 30 * SECOND;
        pen.text("This box is done.");
        pen.end(Outcome::Completed);
    }
    pen.at = since;
    pen.turn("Now all that is left, at once.");
    for n in done..all {
        letter(
            pen,
            n,
            Status::Running,
            if n == done { 5000 } else { n % 9 },
        );
    }
    pen.live.activity = Activity::Working;
}
