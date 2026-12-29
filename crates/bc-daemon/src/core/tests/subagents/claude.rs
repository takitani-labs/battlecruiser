use super::*;
use bc_engine::{Command, Cx, Engine, Protocol, Spec};
use bc_engine_claude::Claude;
use serde_json::Value;
use std::fmt::Write;
use std::{fs, path::Path};

pub fn wire() -> Box<dyn Protocol> {
    let spec = Spec {
        mode: None,
        home: "/home/dev/.claude-profiles/work".into(),
        cwd: "/home/dev/demo".into(),
        resume: None,
        copy_of: None,
        model: None,
        effort: None,
        first_model: None,
        env: vec![
            ("HOME".into(), "/home/dev".into()),
            (
                "BATTLECRUISER_CLAUDE".into(),
                std::env::current_exe().unwrap().into_os_string(),
            ),
        ],
        ultracode: false,
        own_effort: None,
    };
    Claude.session(spec).unwrap().protocol
}

/// With the folder in which Claude writes for the person who runs the tests. The recordings are of another one.
pub fn as_here(recording: &str) -> String {
    let folder = match cfg!(target_os = "macos") {
        true => "/private/tmp",
        false => "/tmp",
    };
    let here = format!("{folder}/claude-{}/", bc_engine::system::uid());
    recording.replace("/tmp/claude-1000/", &here)
}

pub fn command(input: &Value) -> Option<Command> {
    if input["request"]["subtype"] == "interrupt" {
        return Some(Command::Interrupt);
    }
    Some(Command::Message {
        request: input["uuid"].as_str()?.parse().unwrap(),
        history: None,
        text: input["message"]["content"][0]["text"].as_str()?.into(),
        pictures: vec![],
    })
}

fn entry(all: &[Subagent], one: &Subagent) -> String {
    let of = |id| all.iter().find(|s| s.id == id);
    let depth = std::iter::successors(Some(one), |s| of(s.parent?)).count();
    let indent = "  ".repeat(depth);
    let (title, sort) = (&one.title, &one.sort);
    let what = format!("{indent}{title:?} {sort:?} {:?}", one.status);
    match &one.work {
        None => format!("{what} {} {:?}", one.calls, one.line),
        Some(work) => format!("{what} {:?} {:?} {:?}", work.command, work.note, one.line),
    }
}

/// Each entry as it was pushed, and what the list and the subagents are in the end.
fn listing(recording: &str) -> String {
    let mut c = started();
    let mut t = c.current();
    let mut cx = Cx::default();
    let mut wire = wire();
    let mut out = String::new();
    wire.open(&mut cx);
    for line in recording.lines() {
        let record: Value = serde_json::from_str(line).unwrap();
        if let Some(command) = command(&record["in"]) {
            wire.command(command, &mut cx);
        } else if record["out"].is_object() {
            wire.line(record["out"].to_string().as_bytes(), &mut cx);
        }
        let events = cx.events.drain(..).map(|e| Input::Agent(T, e)).collect();
        let mut sent = c.batch(c.now + 1, events).unwrap();
        let read = sent.iter().filter_map(|o| match o {
            Out::Read(item, path) => Some((*item, path.clone())),
            _ => None,
        });
        for (item, path) in read.collect::<Vec<_>>() {
            writeln!(out, "Reads {:?}", path.rsplit('/').next().unwrap()).unwrap();
            let text = "one\ntwo\n".into();
            sent.extend(c.apply(Input::Read(
                item,
                Some(Tail {
                    text,
                    ..Tail::default()
                }),
            )));
        }
        for msg in pushes(&sent) {
            match msg {
                ServerMsg::Change(change) => t.apply(change.clone()),
                ServerMsg::Append(append) => t.append(append).unwrap(),
                ServerMsg::Albums(news) => news.clone().apply(&mut t.albums),
                ServerMsg::Subagents(news) => {
                    news.clone().apply(&mut t.subagents);
                    for one in &news.changed {
                        writeln!(out, "{}", entry(&t.subagents, one)).unwrap();
                    }
                }
                _ => {}
            }
        }
    }
    assert_eq!(t, c.current());
    for one in &t.subagents {
        assert!((one.parent).is_none_or(|id| t.subagents.iter().any(|s| s.id == id)));
        writeln!(out, "In the end\n{}", entry(&t.subagents, one)).unwrap();
        let inside = c.transcript(one.thread()).unwrap().unwrap();
        for text in words(&inside) {
            writeln!(out, "    - {text:?}").unwrap();
        }
        if let Some(End {
            outcome: Outcome::Failed(why),
            ..
        }) = inside.page.turns.first().and_then(|turn| turn.end.as_ref())
        {
            writeln!(out, "    {why:?}").unwrap();
        }
    }
    out
}

#[test]
fn every_recording_of_claude_has_the_right_subagents() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<_> = fs::read_dir(tests.join("../bc-engine-claude/tests/fixtures"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .collect();
    files.sort();
    let mut all = String::new();
    for file in files {
        let recording = fs::read_to_string(&file).unwrap();
        let starts_one = ["Agent", "Task", "Workflow"]
            .iter()
            .any(|name| recording.contains(&format!("\"name\":\"{name}\",\"input\"")));
        let list = listing(&as_here(&recording));
        let name = file.file_stem().unwrap().to_str().unwrap();
        assert!(!starts_one || !list.is_empty(), "{name}");
        if !list.is_empty() {
            write!(all, "# {name}\n{list}\n").unwrap();
        }
    }
    let golden = tests.join("src/core/tests/subagents/claude.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        fs::write(&golden, &all).unwrap();
    }
    let expected = fs::read_to_string(&golden).unwrap();
    for (now, then) in all.split("\n\n").zip(expected.split("\n\n")) {
        assert_eq!(now, then);
    }
    assert_eq!(all, expected);
}
