#![cfg(test)]

mod common;
#[path = "replay/golden.rs"]
mod golden;

use bc_engine::{Command, Cx, Event, Image, Key};
use bc_proto::{Answer, Content, Notice, Status};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;

const AGENTS: [&str; 6] = ["kimi", "grok", "antigravity", "gemini", "opencode", "muse"];

fn fixtures() -> Vec<String> {
    let mut files: Vec<_> = fs::read_dir("tests/fixtures")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .map(|p| p.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    files.sort();
    files
}

/// What came of one line of a recording.
#[derive(Default, PartialEq, Debug)]
struct Step {
    /// The command, when it was one.
    told: Value,
    /// The agent's line, when it was one.
    frame: Value,
    events: Vec<Event>,
    lines: Vec<Value>,
}

/// Plays a recording. The lines that the engine writes must be the recorded ones.
fn replay(name: &str, garbage: bool) -> Vec<Step> {
    let recording = fs::read_to_string(format!("tests/fixtures/{name}.ndjson")).unwrap();
    let mut records = recording
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let open = records.next().unwrap()["open"].take();
    let mut wire = common::wire(&open);
    let mut steps = Vec::new();
    let mut cx = Cx::default();
    let mut written = VecDeque::new();
    let mut session = String::new();
    wire.open(&mut cx);
    let mut step = Step::default();
    loop {
        for line in cx.lines.drain(..) {
            let mut line: Value = serde_json::from_str(&line).unwrap();
            if line["method"] == "initialize" {
                line["params"]["clientInfo"]["version"] = "0.0.0".into();
            }
            written.push_back(line.clone());
            step.lines.push(line);
        }
        step.events = std::mem::take(&mut cx.events);
        for event in &step.events {
            if let Event::Session(id) = event {
                session.clone_from(id);
            }
        }
        steps.push(std::mem::take(&mut step));
        let Some(mut record) = records.next() else {
            break;
        };
        if garbage {
            let last = steps.iter().rev().flat_map(|step| step.lines.iter().rev());
            let last = last.filter(|line| line["method"].is_string());
            let id = last.filter_map(|line| line["id"].as_u64()).next().unwrap();
            for line in golden::garbage(&session, id) {
                wire.line(&line, &mut cx);
                assert!(
                    cx.events.is_empty() && cx.lines.is_empty(),
                    "{name}: {:?} {:?} {:?}",
                    String::from_utf8_lossy(&line),
                    cx.events,
                    cx.lines
                );
            }
            let whole = record["out"].to_string();
            wire.line(&whole.as_bytes()[..whole.len() / 2], &mut cx);
            assert!(cx.events.is_empty() && cx.lines.is_empty(), "{name}");
        }
        if let Some(line) = record.get("in") {
            assert_eq!(written.pop_front().as_ref(), Some(line), "{name}");
        } else if let Some(told) = record.get("do") {
            step.told = told.clone();
            wire.command(command(told), &mut cx);
        } else if !record["out"].is_null() {
            step.frame = record["out"].take();
            wire.line(step.frame.to_string().as_bytes(), &mut cx);
        }
    }
    assert!(written.is_empty(), "{name}: {written:?}");
    steps
}

fn command(told: &Value) -> Command {
    let id = |value: &Value| value.as_str().unwrap().parse().unwrap();
    if told == "interrupt" {
        Command::Interrupt
    } else if told["message"].is_string() {
        let pictures = told["pictures"].as_array().unwrap();
        Command::Message {
            request: id(&told["message"]),
            text: told["text"].as_str().unwrap().into(),
            pictures: pictures
                .iter()
                .map(|picture| Image {
                    media_type: "image/png",
                    base64: picture["data"].as_str().unwrap().into(),
                })
                .collect(),
        }
    } else if told["take_back"].is_string() {
        Command::TakeBack(id(&told["take_back"]))
    } else {
        Command::Answer {
            ask: told["answer"].as_str().unwrap().into(),
            answer: if told["allow"] == true {
                Answer::Allow
            } else {
                Answer::Deny
            },
        }
    }
}

#[test]
fn turns_alternate_and_nothing_runs_on_after_one() {
    for name in fixtures() {
        let mut open = false;
        let mut running = HashSet::new();
        let (mut prompts, mut read, mut ended) = (0, 0, 0);
        for step in replay(&name, false) {
            let prompt = |line: &&Value| line["method"] == "session/prompt";
            prompts += step.lines.iter().filter(prompt).count();
            for event in step.events {
                match event {
                    Event::TurnStarted { by_agent } => {
                        assert!(!open && !by_agent, "{name}");
                        open = true;
                    }
                    Event::Read(_) => {
                        assert!(open, "{name}");
                        read += 1;
                    }
                    Event::TurnEnded(_) => {
                        // An agent that cannot open the conversation begins no turn.
                        assert!(open || read == 0, "{name}");
                        assert!(running.is_empty(), "{name}");
                        ended += usize::from(open);
                        open = false;
                    }
                    Event::Item { key, status, .. } => {
                        if status == Status::Running {
                            assert!(open, "{name}");
                            running.insert(key);
                        } else {
                            running.remove(&key);
                        }
                    }
                    Event::Removed(key) => {
                        running.remove(&key);
                    }
                    _ => {}
                }
            }
        }
        assert!(!open, "{name}");
        assert_eq!((prompts, prompts), (read, ended), "{name}");
    }
}

#[test]
fn keys_references_and_streamed_text_agree() {
    for name in fixtures() {
        let mut session = Value::Null;
        let mut next = 1;
        let mut items = HashSet::new();
        let mut streams = HashMap::<Key, String>::new();
        let (mut said, mut shown) = (String::new(), String::new());
        for step in replay(&name, false) {
            let params = &step.frame["params"];
            let update = &params["update"];
            // Before that an old conversation is told again.
            if let Some(Event::Session(id)) = step.events.first() {
                session = id.as_str().into();
            }
            if params["sessionId"] == session
                && update["sessionUpdate"] == "agent_message_chunk"
                && update["_meta"]["opencode/child-session"].is_null()
            {
                said.push_str(update["content"]["text"].as_str().unwrap());
            }
            for event in step.events {
                match event {
                    Event::Item {
                        key,
                        parent,
                        status,
                        content,
                        ..
                    } => {
                        assert_eq!(parent, None);
                        if items.insert(key) {
                            assert_eq!(key.0, next, "{name}");
                            next += 1;
                        }
                        match content {
                            Content::Text(text) | Content::Thinking(text)
                                if status == Status::Running =>
                            {
                                assert!(!text.trim().is_empty(), "{name}");
                                assert!(streams.insert(key, text).is_none(), "{name}");
                            }
                            Content::Text(text) => {
                                assert_eq!(streams.remove(&key).as_ref(), Some(&text), "{name}");
                                shown.push_str(&text);
                            }
                            Content::Thinking(text) => {
                                assert_eq!(streams.remove(&key), Some(text), "{name}");
                            }
                            Content::Notice(Notice::Said {
                                warning: false,
                                text,
                            }) => shown.push_str(&text),
                            _ => {}
                        }
                    }
                    Event::Append { key, text } => streams.get_mut(&key).unwrap().push_str(&text),
                    Event::Removed(key) => assert!(items.contains(&key), "{name}"),
                    _ => {}
                }
            }
        }
        assert!(streams.is_empty(), "{name}");
        let words = |text: &str| {
            let words = text.split_whitespace().map(str::to_owned);
            words.collect::<String>()
        };
        // Antigravity says there that the turn failed.
        let said = said.split("\n⚠").next().unwrap();
        assert_eq!(words(said), words(&shown), "{name}");
    }
}

#[test]
fn garbage_between_every_pair_of_lines_has_no_effect() {
    for name in fixtures() {
        assert_eq!(replay(&name, false), replay(&name, true), "{name}");
    }
}

#[test]
fn every_agent_was_seen_in_a_conversation() {
    let fixtures = fixtures();
    for agent in AGENTS {
        for scene in ["work", "resume", "interrupt", "second_message"] {
            assert!(
                fixtures.contains(&format!("{agent}_{scene}")),
                "{agent} {scene}"
            );
        }
    }
}
