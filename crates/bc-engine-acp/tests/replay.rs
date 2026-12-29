#![cfg(test)]

mod common;
#[path = "replay/golden.rs"]
mod golden;
#[path = "replay/rules.rs"]
mod rules;
#[path = "common/store.rs"]
mod store;
#[path = "replay/told.rs"]
mod told;

use bc_engine::{Command, Cx, Event, Image};
use bc_proto::Answer;
use rules::{Rules, spoil};
use serde_json::{Value, json};
use std::collections::VecDeque;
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
        } else if let Some(line) = record["raw"].as_str() {
            wire.line(line.as_bytes(), &mut cx);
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
            history: None,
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
fn turns_items_and_streamed_text_agree() {
    for name in fixtures() {
        println!("{name}");
        let mut rules = Rules::default();
        let mut session = Value::Null;
        let mut written = Vec::new();
        let mut told = Vec::new();
        let mut said = String::new();
        for step in replay(&name, false) {
            written.extend(step.told["message"].as_str().map(str::to_owned));
            told.extend(step.events.iter().filter_map(|event| match event {
                Event::Read(id) | Event::Unread(id) => Some(id.to_string()),
                _ => None,
            }));
            let params = &step.frame["params"];
            let update = &params["update"];
            // An old conversation is told again before the first prompt, and one that is closed says nothing.
            for line in &step.lines {
                match line["method"].as_str() {
                    Some("session/prompt") => session = line["params"]["sessionId"].clone(),
                    Some("session/close") => session = Value::Null,
                    _ => {}
                }
            }
            if params["sessionId"] == session
                && update["sessionUpdate"] == "agent_message_chunk"
                && update["_meta"]["opencode/child-session"].is_null()
            {
                said.push_str(update["content"]["text"].as_str().unwrap());
            }
            step.events.into_iter().for_each(|event| rules.check(event));
        }
        assert!(!rules.open && rules.streams.is_empty());
        // What became of each message is said once.
        written.sort();
        told.sort();
        assert_eq!(told, written);
        let words = |text: &str| {
            let words = text.split_whitespace().map(str::to_owned);
            words.collect::<String>()
        };
        // Antigravity says there that the turn failed.
        let said = said.split("\n⚠").next().unwrap();
        assert_eq!(words(said), words(&rules.shown));
    }
}

#[test]
fn an_odd_value_in_any_place_breaks_no_rule() {
    let odd = [
        Value::Null,
        json!(-1.5),
        json!(u64::MAX),
        json!(""),
        json!("é"),
        json!("completed"),
        json!([]),
        json!([7, "x", {}]),
        json!({}),
        json!({"type":"diff","path":"/a.rs"}),
    ];
    let mut dice = 1_u64;
    let mut roll = |sides: usize| {
        dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (dice >> 33) as usize % sides
    };
    told::odd(&odd, &mut roll);
    for name in fixtures() {
        let recording = fs::read_to_string(format!("tests/fixtures/{name}.ndjson")).unwrap();
        let records = recording.lines().map(serde_json::from_str::<Value>);
        let records: Vec<_> = records.map(Result::unwrap).collect();
        for _ in 0..20 {
            println!("{name}");
            // A Mac asks the network for each path in /home, and this looks for thousands.
            let mut wire = common::wire_of(&records[0]["open"], "/nobody");
            let mut rules = Rules::default();
            let mut cx = Cx::default();
            wire.open(&mut cx);
            for record in &records[1..] {
                if let Some(told) = record.get("do") {
                    wire.command(command(told), &mut cx);
                } else if let Some(frame) = record.get("out") {
                    let mut frame = frame.clone();
                    if roll(4) == 0 {
                        spoil(&mut frame, &mut roll(40), &odd[roll(odd.len())]);
                    }
                    println!("{frame}");
                    wire.line(frame.to_string().as_bytes(), &mut cx);
                }
                cx.events.drain(..).for_each(|event| rules.check(event));
            }
        }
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
