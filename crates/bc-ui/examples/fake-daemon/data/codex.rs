//! Threads of an agent that is not Claude.

use super::*;

pub(super) type Known = (&'static str, usize, usize, State, Millis, bool);

/// The first is thread 12. They run on the first two accounts after those of Claude.
pub(super) const THREADS: [Known; 7] = [
    (
        "Pick a name for the export format",
        3,
        5,
        State::Question,
        4 * MINUTE,
        false,
    ),
    (
        "File a ticket for the slow login",
        2,
        5,
        State::Question,
        2 * MINUTE,
        false,
    ),
    (
        "Speed up the nightly sync",
        1,
        5,
        State::Working,
        3 * MINUTE,
        false,
    ),
    (
        "Find the flaky login test",
        2,
        6,
        State::Working,
        6 * MINUTE,
        false,
    ),
    (
        "Move the settings into one file",
        0,
        6,
        State::Failed,
        8 * MINUTE,
        true,
    ),
    (
        "Rename the retry option everywhere",
        5,
        5,
        State::Idle,
        11 * MINUTE,
        true,
    ),
    (
        "Watch the preview build",
        3,
        5,
        State::Background,
        14 * MINUTE,
        false,
    ),
];

pub(super) fn models() -> Vec<Model> {
    let efforts = ["low", "medium", "high", "xhigh", "max", "ultra"];
    vec![
        model("gpt-6.3-astra", "GPT-6.3-Astra", &efforts),
        model("gpt-6.2-sol", "GPT-6.2-Sol", &efforts),
        model("gpt-5.5", "GPT-5.5", &efforts[..4]),
        model("gpt-5.4-mini", "GPT-5.4-Mini", &[]),
    ]
}

fn question(header: &str, text: &str, choices: &[&str]) -> Question {
    let choice = |label: &&str| Choice {
        label: label.to_string(),
        text: String::new(),
        preview: None,
    };
    Question {
        header: header.into(),
        text: text.into(),
        multi: false,
        choices_only: false,
        choices: choices.iter().map(choice).collect(),
    }
}

/// A field of a form.
fn field(header: &str, text: &str, choices: &[&str]) -> Question {
    Question {
        choices_only: true,
        ..question(header, text, choices)
    }
}

fn run(pen: &mut Pen, command: &str, output: &str) {
    pen.command("Run", command, output);
}

pub(super) fn write(pen: &mut Pen, thread: ThreadId) {
    let retry = |attempt, of, why: &str| Activity::Retrying {
        attempt,
        of,
        at: now(),
        why: why.into(),
    };
    match thread.0 {
        12 => {
            pen.turn("The export writes three formats and none has a name that a customer knows.");
            run(
                pen,
                "rg -n 'format' src/export",
                "src/export/mod.rs:14: format",
            );
            let call = tool(
                "request_user_input",
                ToolKind::Question,
                "2 questions",
                "",
                "",
            );
            pen.call(call, Status::Done, 0, &[]);
            pen.text("I have put the three names into one table. The two questions can wait until you are back.");
            pen.end(Outcome::Completed);
            let questions = vec![
                question(
                    "",
                    "What should the file with one record per line be called?",
                    &["JSON Lines", "NDJSON"],
                ),
                question("", "Who reads the old format today?", &[]),
            ];
            let ask = Ask::Questions(questions);
            pen.live.asks.push(OpenAsk { id: AskId(12), ask });
        }
        13 => {
            pen.turn("The login takes eight seconds on the staging server. File a ticket for it.");
            run(
                pen,
                "curl -w '%{time_total}' https://staging.example/login",
                "8.214",
            );
            let call = tool(
                "mcp__tickets__create",
                ToolKind::Other,
                "tickets: create",
                "Login is slow",
                "",
            );
            pen.call(call, Status::Running, 0, &[]);
            let questions = vec![
                field(
                    "Urgent",
                    "File the ticket?\n\nWhether somebody is told right away",
                    &["Yes", "No"],
                ),
                field("Project", "Where to file it", &["core", "web"]),
            ];
            let ask = Ask::Questions(questions);
            pen.live.asks.push(OpenAsk { id: AskId(13), ask });
            pen.live.activity = Activity::Working;
        }
        14 => {
            pen.turn("The nightly sync takes four hours. Find out where the time goes.");
            run(
                pen,
                "rg -n 'sleep' jobs/sync",
                "jobs/sync/pull.rs:88: sleep(delay)",
            );
            pen.live.activity = retry(0, 0, "Reconnecting... waiting for network");
        }
        15 => {
            pen.turn("The login test fails once in twenty runs. Find out why.");
            pen.text("I run it fifty times and keep the output of the runs that fail.");
            let why =
                "stream disconnected before completion: stream closed before response.completed";
            pen.live.activity = retry(2, 5, why);
        }
        16 => {
            let one = pen.account;
            pen.account = AccountId(one.0 - 1);
            pen.turn("Move the settings of the importer into one file.");
            run(
                pen,
                "rg -l 'os.environ' src",
                "src/config.py\nsrc/retry.py\nsrc/server.py",
            );
            pen.text("Three files read the environment. All of it is in `config.py` now.");
            pen.end(Outcome::Completed);
            pen.at += MINUTE;
            pen.turn("Now the tests.");
            let name = "weekly limit".into();
            pen.end(Outcome::Failed(Failure::Limit { name, until: None }));
            let (from, to) = (pen.account, one);
            pen.item(
                Content::Notice(Notice::Switched { from, to }),
                Status::Done,
                0,
            );
            pen.account = one;
            pen.at += MINUTE;
            pen.turn("Continue.");
            pen.end(Outcome::Failed(Failure::NoSession));
        }
        17 => {
            if let Some(thread) = pen.world.threads.get_mut(&thread) {
                thread.config.model = Some("gpt-5.4-mini".into());
                thread.config.effort = None;
            }
            pen.turn("Call it `max_attempts` everywhere, not `tries`.");
            run(
                pen,
                "rg -l tries",
                "docs/retry.md\nsrc/retry.rs\nsrc/tries.rs",
            );
            let mut call = tool(
                "fileChange",
                ToolKind::Edit,
                "Edit 3 files",
                "src/attempts.rs, src/tries.rs, docs/retry.md to docs/attempts.md",
                "",
            );
            call.changed = Some(Changed {
                added: 3,
                removed: 2,
            });
            let files = [
                "src/attempts.rs (new)\n@@ -0,0 +1,2 @@\n+/// The first one counts.\n+pub const MAX: u32 = 5;\n",
                "src/tries.rs (deleted)",
                "docs/retry.md to docs/attempts.md\n@@ -7,3 +7,3 @@\n The importer waits between two of them.\n-Set `tries` to change how many there are.\n+Set `max_attempts` to change how many there are.\n",
            ];
            let files = files.map(|text| (Format::Diff, text.into()));
            pen.call(call, Status::Done, 60, &files);
            pen.text("Both names are gone from the code and from the docs.");
            pen.end(Outcome::Completed);
        }
        _ => {
            pen.turn("Start the preview build and tell me when it is there.");
            let command = "make preview";
            let call = tool("commandExecution", ToolKind::Command, "Run", command, "");
            let bodies = [(Format::Command, command.into())];
            pen.call(call, Status::Running, 0, &bodies);
            pen.text("It runs.");
            pen.end(Outcome::Completed);
            pen.at += 3 * MINUTE;
            pen.turn("");
            pen.text("The build is half done. Nothing failed so far.");
            pen.end(Outcome::Completed);
            pen.live.background = vec![command.into()];
        }
    }
}
