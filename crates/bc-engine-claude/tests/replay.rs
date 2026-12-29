#![cfg(test)]

mod common;
#[path = "replay/golden.rs"]
mod golden;
#[path = "replay/past.rs"]
mod past;

use bc_engine::{Command, Cx, Event, Image, Key, NewPart};
use bc_proto::{Answer, Content, Failure, Outcome, RequestId, Status};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::{fs, iter::successors};

fn fixtures() -> Vec<String> {
    let mut files: Vec<_> = fs::read_dir("tests/fixtures")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .map(|p| p.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    files.sort();
    assert!(files.len() >= 96);
    files
}

/// The recordings are of another person than the one who runs the tests.
const THEIRS: &str = "/tmp/claude-1000/";

/// Where Claude writes for the one who runs them.
fn root() -> String {
    let folder = match cfg!(target_os = "macos") {
        true => "/private/tmp",
        false => "/tmp",
    };
    format!("{folder}/claude-{}/", bc_engine::system::uid())
}

/// As if it had been recorded here.
fn recorded(file: &str) -> String {
    let recording = fs::read_to_string(format!("tests/fixtures/{file}")).unwrap();
    recording.replace(THEIRS, &root())
}

#[derive(Default, PartialEq, Debug)]
struct Step {
    frame: Value,
    events: Vec<Event>,
    lines: Vec<String>,
}

#[derive(PartialEq)]
enum Mode {
    Normal,
    NoStreaming,
    Garbage,
}

fn replay(name: &str, mode: Mode) -> Vec<Step> {
    let recording = recorded(&format!("{name}.ndjson"));
    let mut wire = common::wire();
    let mut ids = HashMap::new();
    let mut steps = Vec::new();
    let mut cx = Cx::default();
    wire.open(&mut cx);
    let mut init = Some(serde_json::from_str::<Value>(&cx.lines[0]).unwrap());
    steps.push(Step {
        lines: std::mem::take(&mut cx.lines),
        ..Step::default()
    });
    let deep = format!("{}0{}", "[".repeat(2000), "]".repeat(2000));
    for line in recording.lines() {
        let mut record: Value = serde_json::from_str(line).unwrap();
        let mut frame = record["out"].take();
        if mode == Mode::Garbage {
            for garbage in GARBAGE.iter().copied().chain([deep.as_str()]) {
                wire.line(garbage.as_bytes(), &mut cx);
            }
            wire.line(b"\xff", &mut cx);
            let bytes = serde_json::to_vec(&frame).unwrap();
            wire.line(&bytes[..bytes.len() / 2], &mut cx);
            assert!(cx.events.is_empty() && cx.lines.is_empty(), "{name}");
        }
        if let Some(input) = record.get("in") {
            if input["request"]["subtype"] == "initialize" {
                let sent = init.take().unwrap_or_else(|| {
                    wire.open(&mut cx);
                    serde_json::from_str(&cx.lines[0]).unwrap()
                });
                ids.insert(input["request_id"].clone(), sent["request_id"].clone());
            } else if let Some(command) = command(input) {
                wire.command(command, &mut cx);
                assert_eq!(cx.lines.len(), 1, "{name}");
                let sent: Value = serde_json::from_str(&cx.lines[0]).unwrap();
                if input["type"] == "user" {
                    assert_eq!(
                        sent["message"]["content"], input["message"]["content"],
                        "{name}"
                    );
                }
                if input["type"] == "control_request" {
                    ids.insert(input["request_id"].clone(), sent["request_id"].clone());
                }
            }
        } else if let Some(raw) = record["out_raw"].as_str() {
            wire.line(raw.as_bytes(), &mut cx);
        } else if !frame.is_null() {
            if mode == Mode::NoStreaming && frame["type"] == "stream_event" {
                continue;
            }
            if frame["type"] == "control_response"
                && let Some(id) = ids.get(&frame["response"]["request_id"])
            {
                frame["response"]["request_id"] = id.clone();
            }
            wire.line(&serde_json::to_vec(&frame).unwrap(), &mut cx);
        }
        steps.push(Step {
            frame,
            events: std::mem::take(&mut cx.events),
            lines: std::mem::take(&mut cx.lines),
        });
    }
    steps
}

fn request(value: &Value) -> RequestId {
    value.as_str().unwrap().parse().unwrap()
}

fn command(input: &Value) -> Option<Command> {
    Some(match input["type"].as_str().unwrap() {
        "user" => {
            let mut text = String::new();
            let mut pictures = vec![];
            for block in input["message"]["content"].as_array().unwrap() {
                match block["type"].as_str().unwrap() {
                    "text" => text.push_str(block["text"].as_str().unwrap()),
                    "image" => {
                        let source = &block["source"];
                        let media_type = ["image/png", "image/jpeg", "image/gif", "image/webp"]
                            .into_iter()
                            .find(|kind| source["media_type"] == *kind)
                            .unwrap();
                        pictures.push(Image {
                            media_type,
                            base64: source["data"].as_str().unwrap().into(),
                        });
                    }
                    other => panic!("unknown block {other}"),
                }
            }
            Command::Message {
                request: request(&input["uuid"]),
                history: None,
                text,
                pictures,
            }
        }
        "control_request" => match input["request"]["subtype"].as_str().unwrap() {
            "interrupt" => Command::Interrupt,
            "cancel_async_message" => Command::TakeBack(request(&input["request"]["message_uuid"])),
            "set_model" | "apply_flag_settings" | "stop_task" => return None,
            other => panic!("unmapped request {other}"),
        },
        "control_response" => {
            let response = &input["response"]["response"];
            let updated = &response["updatedInput"];
            let answer = if response["behavior"] == "deny" {
                Answer::Deny
            } else if let Some(questions) = updated["questions"].as_array() {
                Answer::Choices(
                    questions
                        .iter()
                        .map(|q| {
                            updated["answers"][q["question"].as_str().unwrap()]
                                .as_str()
                                .unwrap()
                                .split(", ")
                                .map(str::to_owned)
                                .collect()
                        })
                        .collect(),
                )
            } else {
                Answer::Allow
            };
            Command::Answer {
                ask: input["response"]["request_id"].as_str().unwrap().into(),
                answer,
            }
        }
        other => panic!("unmapped input {other}"),
    })
}

#[test]
fn turns_alternate_and_only_background_work_outlives_a_turn() {
    for name in fixtures() {
        let mut open = false;
        let mut running = HashMap::new();
        let mut tasks = HashMap::new();
        let mut tools = HashMap::new();
        let mut background = HashSet::new();
        let mut results = 0;
        let mut ended = 0;
        for step in replay(&name, Mode::Normal) {
            let f = step.frame;
            let note = f["origin"]["kind"] == "task-notification" && f["num_turns"] == 0;
            if f["type"] == "result" && !note {
                results += 1;
            }
            if f["subtype"] == "task_started" {
                tasks.insert(f["tool_use_id"].clone(), f["task_id"].clone());
            }
            if f["subtype"] == "background_tasks_changed" {
                background = f["tasks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| t["task_id"].clone())
                    .collect();
            }
            for event in step.events {
                match event {
                    Event::TurnStarted { .. } => {
                        assert!(!open, "{name}");
                        open = true;
                    }
                    Event::TurnEnded(outcome) => {
                        assert!(
                            open || outcome == Outcome::Failed(Failure::NoSession),
                            "{name}"
                        );
                        open = false;
                        ended += 1;
                        for key in running.keys() {
                            let in_background = |key: &Key| {
                                let task = tools.get(key).and_then(|id| tasks.get(id));
                                task.is_some_and(|id| background.contains(id))
                            };
                            let mut lane = successors(Some(*key), |key| *running.get(key)?);
                            assert!(
                                lane.any(|key| in_background(&key)),
                                "{name}: {key:?} still running"
                            );
                        }
                    }
                    Event::Item {
                        key,
                        status: Status::Running,
                        parent,
                        content,
                        ..
                    } => {
                        running.insert(key, parent);
                        let block = &f["message"]["content"][0];
                        if matches!(content, Content::Tool(_))
                            && let Some(id) = f.get("tool_use_id").or(block.get("id"))
                        {
                            // A later frame can be of something inside it.
                            tools.entry(key).or_insert(id.clone());
                        }
                    }
                    Event::Item { key, .. } | Event::Removed(key) => {
                        running.remove(&key);
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(results, ended, "{name}");
        assert_eq!(open, name == "killed_in_tool", "{name}");
    }
}

#[test]
fn keys_references_and_streamed_text_agree() {
    for name in fixtures() {
        let mut next = 1;
        let mut items = HashSet::new();
        let mut streams = HashMap::<Key, String>::new();
        let mut wire_text = HashMap::<Value, String>::new();
        for step in replay(&name, Mode::Normal) {
            let lane = &step.frame["parent_tool_use_id"];
            let raw = &step.frame["event"];
            if let Some(block) = raw.get("content_block") {
                wire_text.insert(lane.clone(), block_text(block).unwrap_or_default().into());
            }
            if let Some(delta) = block_text(&raw["delta"]) {
                wire_text.get_mut(lane).unwrap().push_str(delta);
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
                        if let Some(p) = parent {
                            assert!(items.contains(&p), "{name}");
                        }
                        if items.insert(key) {
                            assert_eq!(key.0, next, "{name}");
                            next += 1;
                        }
                        if let Content::Text(text) | Content::Thinking(text) = content {
                            if status == Status::Running {
                                assert!(!text.trim().is_empty());
                                assert!(streams.insert(key, text).is_none());
                            } else {
                                let full = &step.frame["message"]["content"][0];
                                assert_eq!(text, block_text(full).unwrap(), "{name}");
                                if let Some(stream) = streams.remove(&key) {
                                    assert_eq!(stream, wire_text[lane], "{name}");
                                }
                            }
                        }
                    }
                    Event::Append { key, text } => streams.get_mut(&key).unwrap().push_str(&text),
                    Event::Removed(key) => {
                        assert!(items.remove(&key), "{name}");
                        streams.remove(&key);
                    }
                    _ => {}
                }
            }
        }
        assert!(streams.is_empty(), "{name}");
    }
}

fn block_text(block: &Value) -> Option<&str> {
    block["text"]
        .as_str()
        .or_else(|| block["thinking"].as_str())
}

#[derive(Debug, PartialEq)]
struct Transcript {
    turns: Vec<Event>,
    items: BTreeMap<Vec<usize>, (Status, Content, Vec<NewPart>)>,
}

fn transcript(steps: Vec<Step>) -> Transcript {
    let mut turns = Vec::new();
    let mut rows = BTreeMap::new();
    for event in steps.into_iter().flat_map(|s| s.events) {
        match event {
            Event::TurnStarted { .. } | Event::TurnEnded(_) | Event::Read(_) | Event::Unread(_) => {
                turns.push(event)
            }
            Event::Item {
                key,
                parent,
                status,
                content,
                parts,
            } => {
                let old = rows.remove(&key);
                let parts = parts
                    .or_else(|| old.map(|(_, _, _, parts)| parts))
                    .unwrap_or_default();
                rows.insert(key, (parent, status, content, parts));
            }
            Event::Removed(key) => {
                rows.remove(&key);
            }
            _ => {}
        }
    }
    let mut paths = HashMap::<Key, Vec<usize>>::new();
    let mut counts = HashMap::new();
    let mut items = BTreeMap::new();
    for (key, (parent, status, content, parts)) in rows {
        let mut path = parent.map(|p| paths[&p].clone()).unwrap_or_default();
        let count = counts.entry(parent).or_insert(0);
        path.push(*count);
        *count += 1;
        paths.insert(key, path.clone());
        items.insert(path, (status, content, parts));
    }
    Transcript { turns, items }
}

#[test]
fn omitting_every_stream_event_gives_the_same_transcript_under_each_parent() {
    for name in fixtures() {
        assert_eq!(
            transcript(replay(&name, Mode::Normal)),
            transcript(replay(&name, Mode::NoStreaming)),
            "{name}"
        );
    }
}

const GARBAGE: &[&str] = &[
    "not json",
    "null",
    "[]",
    "42",
    r#"{"type":"new"}"#,
    r#"{"type":"system","subtype":"new"}"#,
    r#"{"type":"system","subtype":"init","session_id":34}"#,
    r#"{"type":"system","subtype":"status"}"#,
    r#"{"type":"system","subtype":"background_tasks_changed","tasks":[null]}"#,
    r#"{"type":"system","subtype":"api_retry","attempt":"1"}"#,
    r#"{"type":"assistant","message":{"content":"x"}}"#,
    r#"{"type":"assistant","message":{"content":[{}]}}"#,
    r#"{"type":"user","message":{}}"#,
    r#"{"type":"user","message":{"content":7}}"#,
    r#"{"type":"stream_event"}"#,
    r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":false}}}"#,
    r#"{"type":"stream_event","event":{"type":"content_block_stop","index":-1}}"#,
    r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"text","text":"oops"}}}"#,
    r#"{"type":"command_lifecycle","state":"started","command_uuid":[]}"#,
    r#"{"type":"control_request","request":{}}"#,
    r#"{"type":"control_request","request_id":"id","request":7}"#,
    r#"{"type":"control_response","response":[]}"#,
    r#"{"type":"control_cancel_request","request_id":null}"#,
    r#"{"type":"result"}"#,
    r#"{"type":"result","subtype":true}"#,
];

#[test]
fn garbage_between_every_pair_of_lines_has_no_effect() {
    for name in fixtures() {
        assert_eq!(
            replay(&name, Mode::Normal),
            replay(&name, Mode::Garbage),
            "{name}"
        );
    }
}

#[test]
fn picture_turns_match_the_recorded_messages_errors_and_removals() {
    for name in [
        "image",
        "image_only",
        "image_refused",
        "image_poisoned",
        "image_too_large",
        "image_take_back",
        "image_steer",
    ] {
        let mut read = vec![];
        let mut cancelled = vec![];
        let mut unread = vec![];
        let mut warnings = 0;
        for step in replay(name, Mode::Normal) {
            for line in step.lines {
                let sent: Value = serde_json::from_str(&line).unwrap();
                if sent["request"]["subtype"] == "cancel_async_message" {
                    cancelled.push(request(&sent["request"]["message_uuid"]));
                }
            }
            for event in step.events {
                match event {
                    Event::Read(id) => read.push(id),
                    Event::Unread(id) => unread.push(id),
                    Event::Item {
                        content: Content::Notice(bc_proto::Notice::Said { warning: true, .. }),
                        ..
                    } => {
                        assert_eq!(step.frame["api_error"], "media_removed", "{name}");
                        warnings += 1;
                    }
                    Event::TurnEnded(outcome) => {
                        let ids = step.frame["user_message_uuids"].as_array().unwrap();
                        assert!(read.drain(..).eq(ids.iter().map(request)), "{name}");
                        let expected = if step.frame["is_error"] == true {
                            Outcome::Failed(Failure::Agent {
                                message: step.frame["result"].as_str().unwrap().into(),
                            })
                        } else {
                            Outcome::Completed
                        };
                        assert_eq!(outcome, expected, "{name}");
                    }
                    _ => {}
                }
            }
        }
        assert!(read.is_empty(), "{name}");
        assert_eq!(unread, cancelled, "{name}");
        assert_eq!(warnings, usize::from(name == "image_refused"), "{name}");
    }
}
