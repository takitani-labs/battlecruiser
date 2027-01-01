//! With `--agents`: what is different with the agents that speak the Agent Client Protocol. They say what they offer
//! only once they run, work by themselves between two messages, and ask about many files at once.

use super::*;
use crate::lock;
use std::sync::{Arc, Mutex};

const NONE: Option<&[&str]> = Some(&[]);

/// `None` for the efforts of a model that has not run yet.
fn model(id: &str, name: &str, efforts: Option<&[&str]>) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        efforts: (efforts.unwrap_or_default().iter())
            .map(|e| e.to_string())
            .collect(),
        efforts_later: efforts.is_none(),
        effort: efforts.and_then(|e| e.last()).map(|e| e.to_string()),
        ultracode: false,
    }
}

/// What it offers in a new conversation.
fn models(agent: &str) -> Vec<Model> {
    match agent {
        "Kimi" => vec![
            model("coding", "Kimi for coding", Some(&["off", "on"])),
            model("fast", "Kimi fast", None),
        ],
        "Grok" => vec![
            model("build", "Grok Build", NONE),
            model("fast", "Grok Build fast", NONE),
        ],
        "Antigravity" => vec![
            model(
                "gemini-4-neon",
                "Gemini 4 Neon",
                Some(&["low", "medium", "high", "xhigh"]),
            ),
            model("carbon", "Gemini 4 Carbon", None),
            model("argon", "Gemini 4 Argon", None),
        ],
        "Gemini" => vec![
            model("auto", "Auto", NONE),
            model("neon", "Gemini 4 Neon", NONE),
        ],
        // One for every service that it has a key for.
        "OpenCode" => {
            let first = model("me/large", "Me / Large", Some(&["low", "medium", "high"]));
            let more = (1..=600).map(|n| {
                let id = format!("service-{}/model-{n}", n % 40);
                model(&id, &format!("Service {} / Model {n}", n % 40), None)
            });
            [first].into_iter().chain(more).collect()
        }
        "Muse" => vec![model("spark", "Muse Spark", NONE)],
        _ => vec![],
    }
}

pub fn add(world: &mut World, rows: usize) {
    let mut own = HashMap::new();
    for account in &mut world.accounts {
        if models(&account.agent).is_empty() {
            continue;
        }
        // Everything there was begun by another program, so nobody has asked for its models.
        account.models = match &*account.name {
            "client" => vec![],
            _ => models(&account.agent),
        };
        (account.model, account.effort) = (None, None);
        let config = Config {
            mode: None,
            account: account.id,
            model: None,
            effort: None,
            teleport: None,
            ultracode: false,
        };
        own.insert(account.id, config);
    }
    for thread in world.threads.values_mut() {
        if let Some(config) = own.get(&thread.config.account) {
            thread.config = config.clone();
        }
    }
    let threads: [(&str, &str, &str, State, Millis, Write); 11] = [
        (
            "Kimi",
            "default",
            "Move every date into one module",
            State::Approval,
            2 * MINUTE,
            |pen, rows| approval(pen, rows),
        ),
        (
            "Kimi",
            "default",
            "Shorten the two greetings",
            State::Idle,
            4 * MINUTE,
            |pen, _| excerpts(pen),
        ),
        (
            "Kimi",
            "client",
            "Go on with the import of last week",
            State::Idle,
            7 * MINUTE,
            |pen, _| plain(pen),
        ),
        (
            "Grok",
            "default",
            "Look at the nightly build when it ends",
            State::Working,
            95 * SECOND,
            |pen, _| by_itself(pen, "Read the log of the build"),
        ),
        (
            "Antigravity",
            "default",
            "Draw the new empty state",
            State::Idle,
            6 * MINUTE,
            |pen, _| plain(pen),
        ),
        (
            "Gemini",
            "personal",
            "Explain the cache to a new colleague",
            State::Working,
            40 * SECOND,
            |pen, _| queued(pen),
        ),
        (
            "Gemini",
            "client",
            "Translate the help pages",
            State::Failed,
            10 * MINUTE,
            |pen, _| signed_out(pen),
        ),
        (
            "OpenCode",
            "default",
            LAST_WORDS,
            State::Idle,
            SECOND,
            |pen, _| last(pen),
        ),
        (
            "OpenCode",
            "default",
            "Keep the preview running",
            State::Background,
            13 * MINUTE,
            |pen, _| background(pen),
        ),
        (
            "Muse",
            "default",
            "Clean up the old releases",
            State::Approval,
            3 * MINUTE,
            |pen, _| script(pen),
        ),
        (
            "Muse",
            "default",
            "Count the words of the manual",
            State::Working,
            55 * SECOND,
            |pen, _| by_itself(pen, "Count the words"),
        ),
    ];
    for (i, (agent, name, title, state, ago, write)) in threads.into_iter().enumerate() {
        let account = (world.accounts.iter()).find(|a| a.agent == agent && a.name == name);
        let Some(mut config) = account.and_then(|a| own.get(&a.id)).cloned() else {
            continue;
        };
        // Chosen, and not run yet.
        config.model = (agent == "Antigravity").then(|| "carbon".into());
        let account = config.account;
        world.last_id += 1;
        let id = ThreadId(world.last_id);
        let since = now() - ago;
        let thread = Thread {
            id,
            project: ProjectId((i % 7) as i64 + 1),
            title: title.into(),
            config,
            state,
            since,
            returned: since,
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
        world.threads.insert(id, thread);
        let (page, live) = (Page::default(), Live::default());
        let at = since;
        let mut pen = Pen {
            world,
            page,
            live,
            at,
            account,
            subagents: vec![],
        };
        write(&mut pen, rows);
        pen.done(id);
    }
}

type Write = fn(&mut Pen, usize);

fn plain(pen: &mut Pen) {
    pen.turn("Where did you stop?");
    pen.command(
        "Look at the last changes",
        "git status --short",
        " M src/lib.rs",
    );
    pen.text("At the third of five files. The next one is `src/parse.rs`.");
    pen.end(Outcome::Completed);
}

/// The sign-in ended before the last message was sent.
fn signed_out(pen: &mut Pen) {
    plain(pen);
    pen.world.last_id += 1;
    pen.page.turns.push(Turn {
        id: TurnId(pen.world.last_id),
        account: Some(pen.account),
        by_agent: false,
        at: pen.at,
        end: None,
    });
    pen.at += 2 * SECOND;
    let command = "gemini".into();
    pen.end(Outcome::Failed(Failure::SignedOut { command }));
    pen.live.pending.push(Pending {
        request: RequestId::from_u128(71),
        prompt: "Go on with the next one.".into(),
        state: PendingState::NotSent,
    });
}

fn ask(pen: &mut Pen, title: &str, subject: String, reason: &str) {
    pen.world.last_id += 1;
    let id = AskId(pen.world.last_id);
    let (title, reason) = (title.into(), reason.into());
    let ask = Ask::Approval {
        title,
        subject,
        reason,
    };
    pen.live.asks.push(OpenAsk { id, ask });
    pen.live.activity = Activity::Working;
}

fn approval(pen: &mut Pen, files: usize) {
    pen.turn("Every module writes dates in its own way. Move that into one place.");
    pen.text("I found them all. They change together.");
    let title = format!("Edit {files} files");
    let call = tool("edit", ToolKind::Edit, &title, "", "");
    pen.call(call, Status::Running, 0, &[]);
    let folders = [
        "billing",
        "export",
        "import",
        "reports/monthly",
        "web/components",
    ];
    let files: Vec<_> = (0..files)
        .map(|n| {
            let folder = folders[n % folders.len()];
            format!(
                "/home/me/work/repos/importer/src/{folder}/{}_{n}.rs",
                NAMES[n % 9]
            )
        })
        .collect();
    let why = "These files are in more than one package.";
    ask(pen, &title, files.join("\n"), why);
}

fn script(pen: &mut Pen) {
    pen.turn("There are releases of three years on the disk. Keep the last ten.");
    let step = |n| {
        format!("test -d /srv/releases/{n} && rm --recursive --one-file-system /srv/releases/{n}")
    };
    let script: Vec<_> = (1..=60).map(step).collect();
    let script = script.join("\n");
    let call = tool("shell", ToolKind::Command, "Run", &script, "");
    let bodies = [(Format::Command, script.clone())];
    pen.call(call, Status::Running, 0, &bodies);
    ask(
        pen,
        "Run a command",
        script,
        "It removes files outside of the project.",
    );
}

fn excerpts(pen: &mut Pen) {
    pen.turn("Both greetings are too long.");
    let diff = "\
@@
-    title: \"Welcome back to your personal workspace\",
+    title: \"Welcome back\",
@@
     body: [
-        \"Here is an overview of everything that has happened since your last visit.\",
+        \"Since your last visit:\",
     ],
";
    let mut call = tool("Edit", ToolKind::Edit, "Edit greeting.ts", "web", "");
    call.changed = Some(Changed {
        added: 2,
        removed: 2,
    });
    pen.call(call, Status::Done, 60, &[(Format::Diff, diff.into())]);
    pen.text("Both are down to a few words.");
    pen.end(Outcome::Completed);
}

fn by_itself(pen: &mut Pen, label: &str) {
    pen.at -= 10 * MINUTE;
    pen.turn("Start it and tell me what comes out.");
    pen.text("It runs in the background. I will look at it when it is done.");
    pen.end(Outcome::Completed);
    pen.at += 9 * MINUTE;
    pen.turn("");
    pen.text("It is done. I will read what it wrote.");
    let command = "tail -n 200 build.log";
    let call = tool("shell", ToolKind::Command, label, command, "");
    let bodies = [(Format::Command, command.into())];
    pen.call(call, Status::Running, 0, &bodies);
    pen.live.activity = Activity::Working;
}

fn queued(pen: &mut Pen) {
    pen.turn("Explain how the cache works, for somebody who starts on Monday.");
    let call = tool("read_file", ToolKind::Read, "Read cache.rs", "src", "");
    pen.call(call, Status::Running, 0, &[]);
    pen.live.activity = Activity::Working;
    pen.live.pending.push(Pending {
        request: RequestId::from_u128(70),
        prompt: "Leave out the part about the disk.".into(),
        state: PendingState::Waiting,
    });
}

fn background(pen: &mut Pen) {
    pen.turn("Start the preview and leave it on.");
    let command = "npm run preview";
    let call = tool(
        "bash",
        ToolKind::Command,
        "Start the preview",
        command,
        "background",
    );
    let bodies = [(Format::Command, command.into())];
    pen.call(call, Status::Running, 0, &bodies);
    pen.text("It is on http://localhost:4173.");
    pen.end(Outcome::Completed);
    pen.live.background = vec![command.into()];
}

const LAST_WORDS: &str = "Tell me when the tests are through";

fn last(pen: &mut Pen) {
    pen.turn("Run the tests in the background and tell me about them.");
    pen.text("They run.");
    pen.end(Outcome::Completed);
    pen.turn("");
    pen.text("The tests are through.");
    pen.end(Outcome::Completed);
}

/// The agent's turn is over once it begins its last words, and they go on after that. Here they begin when somebody
/// opens the thread.
pub fn last_words(world: &Arc<Mutex<World>>) {
    let threads = |world: &World| {
        let mut threads = world.threads.values();
        threads.find(|t| t.title == LAST_WORDS).map(|t| t.id)
    };
    let Some(thread) = threads(&lock(world)) else {
        return;
    };
    let pause = || std::thread::sleep(std::time::Duration::from_millis(120));
    while !(lock(world).clients.values()).any(|client| client.open.contains(&thread)) {
        pause();
    }
    for word in RICH.split_inclusive(' ') {
        lock(world).change(thread, |t| {
            if let Some(Content::Text(text)) = t.page.items.last_mut().map(|i| &mut i.content) {
                text.push_str(if text.ends_with("through.") {
                    "\n\n"
                } else {
                    ""
                });
                text.push_str(word);
            }
        });
        pause();
    }
}

/// It runs, so it says what there is to choose from.
pub fn runs(world: &mut World, thread: ThreadId) {
    let Some(config) = world.threads.get(&thread).map(|t| &t.config) else {
        return;
    };
    let first = world.transcripts[&thread].page.turns.len() == 1;
    let Some(account) = (world.accounts.iter_mut()).find(|a| a.id == config.account) else {
        return;
    };
    if account.models.is_empty() && first {
        account.models = models(&account.agent);
    }
    let named = |m: &&mut Model| config.model.as_ref() == Some(&m.id);
    if let Some(model) = (account.models.iter_mut().find(named)).filter(|m| m.efforts_later) {
        model.efforts = ["low", "high"].map(String::from).into();
        model.efforts_later = false;
        model.effort = model.efforts.last().cloned();
    }
    let account = account.clone();
    world.tell(ServerMsg::Account(account), None);
}
