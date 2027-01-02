//! Every recorded session of Claude Code twice: as a thread that ran it, and as one that continues its file.

use super::*;
use bc_engine::{Command, Cx, Engine};
use bc_engine_claude::Claude;
use serde_json::Value;
use std::fs;

/// What a person sees of a thread: for each turn how it began and ended, and its items with all that they hold.
#[derive(Debug, PartialEq)]
struct Seen {
    turns: Vec<(bool, Outcome)>,
    items: Vec<(Option<usize>, Status, Content, Vec<String>)>,
    agents: Vec<(String, String, Status, u32)>,
}

/// Nothing in a file says which model a subagent had that was stopped.
fn without_model(sort: &str) -> String {
    sort.split(" · ").next().unwrap_or_default().into()
}

fn seen(c: &Core, thread: ThreadId) -> Seen {
    let Transcript {
        page, subagents, ..
    } = c.snapshot(thread).unwrap();
    assert_eq!(page.more, None);
    let turn = |id| page.turns.iter().position(|t| t.id == id).unwrap();
    let item = |i: &Item| {
        let bodies = (0..i.parts.len()).map(|n| {
            // What a command wrote into a file is read later, and not here.
            let body = db::body(&c.db, i.id, n as u32).unwrap().unwrap_or_default();
            format!("{:?} {body}", i.parts[n])
        });
        let mut content = i.content.clone();
        // The daemon stops what an agent left in the background and does not touch its words.
        if let (Status::Stopped, Content::Tool(tool)) = (i.status, &mut content) {
            tool.note.clear();
            if tool.kind == ToolKind::Agent {
                tool.detail = without_model(&tool.detail);
            }
        }
        (i.turn.map(turn), i.status, content, bodies.collect())
    };
    Seen {
        items: page.items.iter().map(item).collect(),
        turns: (page.turns.iter())
            .map(|t| (t.by_agent, t.end.clone().unwrap().outcome))
            .collect(),
        agents: (subagents.into_iter())
            .filter(|s| s.parent.is_none())
            // Nothing in a file says how many calls one made that was stopped.
            .map(|s| match s.status {
                Status::Stopped => (s.title, without_model(&s.sort), s.status, 0),
                _ => (s.title, s.sort, s.status, s.calls),
            })
            .collect(),
    }
}

/// As the daemon ran it.
fn live(recording: &str) -> Seen {
    let mut c = started();
    let mut wire = subagents::claude::wire();
    let mut cx = Cx::default();
    wire.open(&mut cx);
    let mut thread = None;
    for line in recording.lines() {
        let record: Value = serde_json::from_str(line).unwrap();
        match subagents::claude::command(&record["in"]) {
            Some(Command::Message {
                request,
                history,
                text,
                pictures,
            }) => {
                // Claude Code writes the name of the command that it took this one for.
                let prompt = match &*text {
                    "/cost" => "/usage".into(),
                    text => text.into(),
                };
                let call = match thread {
                    None => Call::Start {
                        request,
                        project: P,
                        config: config(A),
                        was: Prompt::default(),
                        prompt,
                        worktree: false,
                        approach: None,
                    },
                    Some(thread) => Call::Send {
                        by: None,
                        request,
                        thread,
                        account: A,
                        was: Prompt::default(),
                        prompt,
                    },
                };
                if let Reply::Thread(id) = c.ok(call) {
                    thread = Some(id);
                }
                wire.command(
                    Command::Message {
                        request,
                        history,
                        text,
                        pictures,
                    },
                    &mut cx,
                );
            }
            Some(command) => wire.command(command, &mut cx),
            None if record["out"].is_object() => {
                wire.line(record["out"].to_string().as_bytes(), &mut cx);
            }
            None => {}
        }
        for event in cx.events.drain(..) {
            c.agent(thread.unwrap_or(T), event);
        }
    }
    let thread = thread.unwrap();
    c.apply(Input::Exit(thread, crashed()));
    seen(&c, thread)
}

/// As it is after somebody continued it.
fn old(file: &[u8]) -> Seen {
    let person = tempfile::tempdir().unwrap();
    let folder = person.path().join(".claude/projects/-home-dev-demo");
    fs::create_dir_all(&folder).unwrap();
    let id = RequestId::nil().to_string();
    fs::write(folder.join(format!("{id}.jsonl")), file).unwrap();
    let homes = [person.path().join(".claude")];
    let (_, told) = Claude.tell(&homes, &[], &id, None).unwrap().unwrap();
    let mut c = empty();
    c.call_as(
        1,
        Call::Continue {
            engine: "test".into(),
            session: id.clone(),
            folder: None,
            title: None,
        },
    );
    let bc_engine::Telling::File(told) = told else {
        panic!()
    };
    let told = told.map(Result::unwrap).collect();
    c.all_of(&id, &["/one"], told);
    let mut seen = seen(&c, THREAD);
    let last = seen.items.pop().unwrap();
    assert_eq!((last.0, last.1), (None, Status::Done));
    seen
}

#[test]
fn an_old_conversation_is_the_thread_that_it_would_have_been() {
    let fixtures = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../bc-engine-claude/tests/fixtures/past"
    );
    let mut compared = 0;
    for entry in fs::read_dir(fixtures).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_str().unwrap();
        // The test of the engine knows in which words these differ.
        if path.extension().is_none_or(|ext| ext != "jsonl") || name == "pictures" {
            continue;
        }
        let old = old(subagents::claude::as_here(&fs::read_to_string(&path).unwrap()).as_bytes());
        let live = live(&subagents::claude::as_here(
            &fs::read_to_string(path.with_extension("ndjson")).unwrap(),
        ));
        assert_eq!(old.turns, live.turns, "{name}");
        for (old, live) in old.items.iter().zip(&live.items) {
            assert_eq!(old, live, "{name}");
        }
        assert_eq!(old, live, "{name}");
        compared += 1;
    }
    assert!(compared >= 23);
}
