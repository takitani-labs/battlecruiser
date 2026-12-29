#![cfg(test)]

mod common;
#[path = "replay/golden.rs"]
mod golden;
#[path = "common/store.rs"]
mod store;
#[path = "replay/told.rs"]
mod told;

use bc_engine::{Command, Cx, Event, Image, Key, NewPart, Protocol};
use bc_proto::{Answer, Ask, Content, Outcome, RequestId, Status, Tool, ToolKind};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;

fn fixtures() -> Vec<String> {
    let mut files: Vec<_> = fs::read_dir("tests/fixtures")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    files.sort();
    assert!(files.len() >= 50);
    files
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

/// The version of this crate must not change what the files are compared with. A recording has the one that made it.
fn plain(line: &str) -> String {
    let ours = r#""title":"Battlecruiser","version":""#;
    let Some((before, after)) = line.split_once(ours) else {
        return line.into();
    };
    let (_, after) = after.split_once('"').unwrap();
    format!("{before}{ours}0\"{after}")
}

struct Player {
    wire: Box<dyn Protocol>,
    cx: Cx,
    /// Written by the engine, and not yet come up in the recording.
    sent: VecDeque<Value>,
    asked: Vec<(String, Ask)>,
    /// What the engine sees where the recording was made in `/home/me`.
    person: String,
    steps: Vec<Step>,
}

impl Player {
    fn step(&mut self, frame: Value) {
        let person = &self.person;
        let lines = self.cx.lines.drain(..);
        let lines: Vec<_> = lines
            .map(|line| plain(&line).replace(person, "/home/me"))
            .collect();
        let events = std::mem::take(&mut self.cx.events);
        for line in &lines {
            self.sent.push_back(serde_json::from_str(line).unwrap());
        }
        for event in &events {
            if let Event::Asked { ask, what } = event {
                self.asked.push((ask.clone(), what.clone()));
            }
        }
        self.steps.push(Step {
            frame,
            events,
            lines,
        });
    }

    /// What the person did, from what the engine wrote for it.
    fn command(&self, input: &Value) -> Command {
        let params = &input["params"];
        match input["method"].as_str() {
            Some("turn/start") => {
                let mut text = "";
                let mut pictures = vec![];
                for block in params["input"].as_array().unwrap() {
                    if let Some(url) = block["url"].as_str() {
                        let data = url.strip_prefix("data:image/png;base64,").unwrap();
                        pictures.push(Image {
                            media_type: "image/png",
                            base64: data.into(),
                        });
                    } else {
                        text = block["text"].as_str().unwrap();
                    }
                }
                if let Some(id) = params["clientUserMessageId"].as_str() {
                    let request = id.parse().unwrap();
                    let text = text.into();
                    return Command::Message {
                        request,
                        history: None,
                        text,
                        pictures,
                    };
                }
                let answers = text.split("\n\n").map(|a| a.split_once('\n').unwrap().1);
                Command::Answer {
                    ask: self.asked.last().unwrap().0.clone(),
                    answer: Answer::Choices(answers.map(|a| vec![a.into()]).collect()),
                }
            }
            Some("turn/interrupt") => Command::Interrupt,
            Some(other) => panic!("nobody did {other}"),
            None => {
                let begin = format!("{} ", input["id"]);
                let known = |(name, _): &&(String, Ask)| name.starts_with(&begin);
                let (name, what) = self.asked.iter().rfind(known).unwrap();
                let result = &input["result"];
                let answers = result["answers"].as_object();
                let answers = answers.or(result["content"].as_object());
                let denied = result["action"] == "decline";
                let answer = match (what, answers) {
                    _ if denied => Answer::Deny,
                    (Ask::Questions(_), Some(all)) if !all.is_empty() => {
                        Answer::Choices(all.values().map(labels).collect())
                    }
                    (Ask::Questions(_), _) => Answer::Deny,
                    _ => Answer::Allow,
                };
                Command::Answer {
                    ask: name.clone(),
                    answer,
                }
            }
        }
    }
}

fn labels(answer: &Value) -> Vec<String> {
    match answer {
        Value::Bool(true) => vec!["Yes".into()],
        Value::Bool(false) => vec!["No".into()],
        Value::String(text) => vec![text.clone()],
        Value::Number(number) => vec![number.to_string()],
        Value::Array(all) => all.iter().flat_map(labels).collect(),
        other => labels(&other["answers"]),
    }
}

fn play(name: &str, mode: &Mode) -> Player {
    let recording = fs::read_to_string(format!("tests/fixtures/{name}.ndjson")).unwrap();
    let records: Vec<Value> = recording
        .lines()
        .map(|line| serde_json::from_str(&plain(line)).unwrap())
        .collect();
    let mut opened = records.iter().map(|r| &r["in"]);
    let opened = opened.find(|r| r["params"]["cwd"].is_string()).unwrap();
    let start = &opened["params"];
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let temp = tempfile::tempdir().unwrap();
    let mut person = Path::new("/home/me");
    if let Some(path) = start["path"].as_str() {
        person = temp.path();
        let path = person.join(path.strip_prefix("/home/me/").unwrap());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    let mut spec = common::spec(person);
    if start["path"].is_string() {
        spec.home = person.join(".codex-profiles/client");
    }
    spec.resume = text(&start["threadId"]);
    if opened["method"] == "thread/fork" {
        spec.copy_of.clone_from(&spec.resume);
    }
    spec.model = text(&start["model"]);
    spec.effort = text(&start["config"]["model_reasoning_effort"]);
    let mut player = Player {
        wire: common::wire(spec),
        cx: Cx::default(),
        sent: VecDeque::new(),
        asked: vec![],
        person: person.to_str().unwrap().into(),
        steps: vec![],
    };
    player.wire.open(&mut player.cx);
    player.step(Value::Null);
    let main = records.iter().map(|r| &r["out"]["result"]["thread"]["id"]);
    let main = main.filter_map(Value::as_str).next().unwrap_or("none");
    let mut garbage: Vec<_> = GARBAGE.iter().map(|g| g.replace("MAIN", main)).collect();
    garbage.push(format!("{}0{}", "[".repeat(2000), "]".repeat(2000)));
    for mut record in records {
        if let Some(input) = record.get("in") {
            if player.sent.is_empty() {
                let command = player.command(input);
                player.wire.command(command, &mut player.cx);
                player.step(Value::Null);
            }
            assert_eq!(player.sent.pop_front().as_ref(), Some(input), "{name}");
            continue;
        }
        let frame = record["out"].take();
        if frame.is_null() {
            continue;
        }
        let bytes = serde_json::to_vec(&frame).unwrap();
        if *mode == Mode::Garbage {
            for garbage in &garbage {
                player.wire.line(garbage.as_bytes(), &mut player.cx);
            }
            player.wire.line(b"\xff", &mut player.cx);
            let half = &bytes[..bytes.len() / 2];
            player.wire.line(half, &mut player.cx);
            let Cx { lines, events } = &player.cx;
            assert!(events.is_empty() && lines.is_empty(), "{name}: {events:?}");
        }
        let method = frame["method"].as_str().unwrap_or_default();
        if *mode == Mode::NoStreaming && method.to_lowercase().ends_with("delta") {
            continue;
        }
        player.wire.line(&bytes, &mut player.cx);
        player.step(frame);
    }
    assert!(player.sent.is_empty(), "{name}: {:?}", player.sent);
    player
}

fn replay(name: &str, mode: &Mode) -> Vec<Step> {
    play(name, mode).steps
}

/// As the daemon says it to the person.
fn words(tool: &Tool) -> String {
    match tool.kind {
        ToolKind::Agent => tool.label.replacen("Agent: ", "", 1),
        ToolKind::Command => tool.detail.clone(),
        _ => format!("{} {}", tool.label, tool.detail).trim_end().into(),
    }
}

#[test]
fn turns_alternate_and_only_background_work_outlives_a_turn() {
    for name in fixtures() {
        let mut open = false;
        let mut background = vec![];
        let mut running = BTreeMap::new();
        let (mut ends, mut ended) = (0, 0);
        let steps = replay(&name, &Mode::Normal);
        let mut main = steps.iter().map(|s| &s.frame["result"]["thread"]["id"]);
        let main = main.rfind(|id| id.is_string()).cloned();
        for step in steps {
            let (frame, params) = (&step.frame, &step.frame["params"]);
            if frame["method"] == "turn/completed" && Some(&params["threadId"]) == main.as_ref() {
                ends += 1;
            }
            for event in step.events {
                match event {
                    Event::TurnStarted { .. } => {
                        assert!(!open, "{name}");
                        open = true;
                    }
                    Event::TurnEnded(outcome) => {
                        assert!(open || matches!(outcome, Outcome::Failed(_)), "{name}");
                        ended += usize::from(open);
                        open = false;
                        for (key, (parent, tool)) in &running {
                            let (mut parent, mut root): (Option<Key>, &Tool) = (*parent, tool);
                            while let Some(above) = parent {
                                (parent, root) = (running[&above].0, &running[&above].1);
                            }
                            assert!(background.contains(&words(root)), "{name}: {key:?}");
                        }
                    }
                    Event::Background(now) => background = now,
                    Event::Item {
                        key,
                        status: Status::Running,
                        parent,
                        content,
                        ..
                    } => {
                        let tool = match content {
                            Content::Tool(tool) => tool,
                            _ => text_tool(),
                        };
                        running.insert(key, (parent, tool));
                    }
                    Event::Item { key, .. } | Event::Removed(key) => {
                        running.remove(&key);
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(ends, ended, "{name}");
        assert_eq!(open, name == "killed", "{name}");
        assert!(
            background.is_empty() || name == "background_command",
            "{name}"
        );
    }
}

fn text_tool() -> Tool {
    Tool {
        name: "text".into(),
        kind: ToolKind::Other,
        label: String::new(),
        detail: "a text that nobody ends".into(),
        note: String::new(),
        changed: None,
        outside: None,
    }
}

#[test]
fn keys_references_and_streamed_text_agree() {
    for name in fixtures() {
        let mut next = 1;
        let mut items = HashSet::new();
        let mut streams = HashMap::<Key, String>::new();
        for step in replay(&name, &Mode::Normal) {
            let item = &step.frame["params"]["item"];
            for event in step.events {
                match event {
                    Event::Item {
                        key,
                        parent,
                        status,
                        content,
                        ..
                    } => {
                        assert!(parent.is_none_or(|p| items.contains(&p)), "{name}");
                        if items.insert(key) {
                            assert_eq!(key.0, next, "{name}");
                            next += 1;
                        }
                        let (Content::Text(text) | Content::Thinking(text)) = content else {
                            continue;
                        };
                        if status == Status::Running {
                            assert!(!text.trim().is_empty());
                            assert!(streams.insert(key, text).is_none());
                            continue;
                        }
                        if let Some(stream) = streams.remove(&key) {
                            assert_eq!(stream, text, "{name}");
                        }
                        if status == Status::Done {
                            let all = item["summary"].as_array().map(|summary| {
                                let summary = summary.iter().map(|s| s.as_str().unwrap());
                                summary.collect::<Vec<_>>().join("\n\n")
                            });
                            let whole = all.or_else(|| Some(item["text"].as_str()?.into()));
                            assert_eq!(Some(text), whole, "{name}");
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

#[test]
fn every_message_is_read_or_given_back_once() {
    for name in fixtures() {
        let mut sent = vec![];
        let mut settled = vec![];
        for step in replay(&name, &Mode::Normal) {
            for line in step.lines {
                let line: Value = serde_json::from_str(&line).unwrap();
                let id = line["params"]["clientUserMessageId"].as_str();
                sent.extend(id.map(|id| id.parse::<RequestId>().unwrap()));
            }
            for event in step.events {
                if let Event::Read(id) | Event::Unread(id) = event {
                    settled.push(id);
                }
            }
        }
        assert_eq!(sent, settled, "{name}");
    }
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
    // What a stop cut off is only known from its stream.
    rows.retain(|_, (_, status, content, _)| {
        *status != Status::Stopped || matches!(content, Content::Tool(_))
    });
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
fn omitting_every_delta_gives_the_same_transcript() {
    for name in fixtures() {
        assert_eq!(
            transcript(replay(&name, &Mode::Normal)),
            transcript(replay(&name, &Mode::NoStreaming)),
            "{name}"
        );
    }
}

const GARBAGE: &[&str] = &[
    "",
    "not json",
    "null",
    "[]",
    "42",
    "{}",
    r#"{"id":null,"method":null}"#,
    r#"{"id":-1,"result":{}}"#,
    r#"{"id":987654,"result":{"thread":{"id":"x"}}}"#,
    r#"{"id":"3","error":{"message":"no"}}"#,
    r#"{"method":"new/thing","params":{"threadId":"MAIN"}}"#,
    r#"{"method":7,"params":[]}"#,
    r#"{"method":"turn/started"}"#,
    r#"{"method":"turn/started","params":{"threadId":"MAIN","turn":{"id":7}}}"#,
    r#"{"method":"turn/started","params":{"threadId":"MAIN","turn":null}}"#,
    r#"{"method":"turn/started","params":{"threadId":"","turn":{"id":"x"}}}"#,
    r#"{"method":"turn/completed","params":{"threadId":"MAIN","turn":{"status":"completed"}}}"#,
    r#"{"method":"turn/completed","params":{"threadId":"MAIN","turn":{"id":"x"}}}"#,
    r#"{"method":"turn/completed","params":{"threadId":"nobody","turn":{"id":"x","status":"completed"}}}"#,
    r#"{"method":"item/started","params":{"threadId":"MAIN"}}"#,
    r#"{"method":"item/started","params":{"threadId":"MAIN","item":[]}}"#,
    r#"{"method":"item/started","params":{"threadId":"MAIN","item":{"type":"commandExecution","command":"ls"}}}"#,
    r#"{"method":"item/started","params":{"threadId":"MAIN","item":{"id":"x"}}}"#,
    r#"{"method":"item/completed","params":{"threadId":"MAIN","item":{"id":"x","type":"subAgentActivity","kind":"started"}}}"#,
    r#"{"method":"item/completed","params":{"threadId":"MAIN","item":{"id":"x","type":"subAgentActivity","kind":7,"agentThreadId":"y"}}}"#,
    r#"{"method":"item/completed","params":{"threadId":"MAIN","item":{"id":"x","type":"collabAgentToolCall","tool":"sendInput"}}}"#,
    r#"{"method":"item/completed","params":{"threadId":"MAIN","item":{"id":"x","type":"agentMessage","text":7}}}"#,
    r#"{"method":"item/completed","params":{"threadId":"MAIN","item":{"id":"x","type":"reasoning","summary":[1,null]}}}"#,
    r#"{"method":"item/completed","params":{"threadId":"MAIN","item":{"id":7,"type":"contextCompaction"}}}"#,
    r#"{"method":"item/completed","params":{"threadId":"nobody","item":{"id":"x","type":"commandExecution"}}}"#,
    r#"{"method":"item/completed","params":{"threadId":"nobody","item":{"id":"x","type":"userMessage","clientId":"00000000-0000-4000-8000-000000000001"}}}"#,
    r#"{"method":"item/agentMessage/delta","params":{"threadId":"MAIN","itemId":"nobody","delta":"x"}}"#,
    r#"{"method":"item/agentMessage/delta","params":{"threadId":"MAIN","itemId":7,"delta":[]}}"#,
    r#"{"method":"item/reasoning/summaryTextDelta","params":{"threadId":"MAIN","itemId":"nobody","summaryIndex":-1}}"#,
    r#"{"method":"turn/plan/updated","params":{"threadId":"MAIN","plan":"all"}}"#,
    r#"{"method":"turn/plan/updated","params":{"threadId":"nobody","plan":[{"step":"x","status":"completed"}]}}"#,
    r#"{"method":"error","params":{"threadId":"MAIN","willRetry":"yes"}}"#,
    r#"{"method":"serverRequest/resolved","params":{"threadId":"MAIN","requestId":987654}}"#,
    r#"{"method":"account/rateLimits/updated","params":{"rateLimits":[100]}}"#,
    r#"{"method":"thread/tokenUsage/updated","params":{"threadId":"MAIN","tokenUsage":{"last":{"totalTokens":"many"}}}}"#,
    r#"{"method":"warning","params":{"message":["x"]}}"#,
    r#"{"method":"configWarning","params":{"summary":" "}}"#,
    r#"{"method":"model/rerouted","params":{"threadId":"MAIN","toModel":"x"}}"#,
];

#[test]
fn garbage_between_every_pair_of_lines_has_no_effect() {
    for name in fixtures() {
        assert_eq!(
            replay(&name, &Mode::Normal),
            replay(&name, &Mode::Garbage),
            "{name}"
        );
    }
}
