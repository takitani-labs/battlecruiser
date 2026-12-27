//! A session file of Claude Code next to the stream of the same conversation: both have to make the same thread.

use super::{Mode, replay};
use bc_engine::{Engine, Event, Key, NewPart};
use bc_engine_claude::Claude;
use bc_proto::{Content, Millis, Notice, Outcome, RequestId, Status, ToolKind};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use tempfile::TempDir;

#[derive(Debug, PartialEq, Default)]
struct Turn {
    /// `None` for what happened between turns.
    began: Option<bool>,
    ended: Option<Outcome>,
    items: Vec<(Status, Content, Vec<NewPart>)>,
}

/// Without what happened inside subagents.
#[derive(Default)]
struct Thread {
    turns: Vec<Turn>,
    at: HashMap<Key, (usize, usize)>,
    inside: HashSet<Key>,
}

impl Thread {
    fn open(&mut self) -> &mut Turn {
        if self.turns.last().is_none_or(|t| t.ended.is_some()) {
            self.turns.push(Turn::default());
        }
        self.turns.last_mut().unwrap()
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::TurnStarted { by_agent } => self.turns.push(Turn {
                began: Some(by_agent),
                ..Turn::default()
            }),
            Event::TurnEnded(outcome) => self.open().ended = Some(outcome),
            Event::Item {
                key,
                parent,
                status,
                content,
                parts,
            } => {
                if parent.is_some() {
                    self.inside.insert(key);
                } else if let Some((turn, item)) = self.at.get(&key) {
                    let item = &mut self.turns[*turn].items[*item];
                    item.0 = status;
                    item.1 = content;
                    if let Some(parts) = parts {
                        item.2 = parts;
                    }
                } else {
                    let items = &mut self.open().items;
                    items.push((status, content, parts.unwrap_or_default()));
                    let item = items.len() - 1;
                    self.at.insert(key, (self.turns.len() - 1, item));
                }
            }
            _ => {}
        }
    }

    /// The file has the model of a subagent only with its result, and one that was stopped has none.
    fn without_models_of_stopped(mut self) -> Self {
        for (status, content, _) in self.turns.iter_mut().flat_map(|t| &mut t.items) {
            if let (Status::Stopped, Content::Tool(tool)) = (status, content)
                && let Some((sort, _)) = tool.detail.split_once(" · ")
            {
                tool.detail = sort.into();
            }
        }
        self
    }

    fn wrote(&mut self, text: String) {
        let item = (Status::Done, Content::User(text.into()), vec![]);
        self.open().items.push(item);
    }

    fn said(&mut self, text: &str) {
        let notice = Notice::Said {
            warning: false,
            text: text.into(),
        };
        let item = (Status::Done, Content::Notice(notice), vec![]);
        self.open().items.push(item);
    }
}

fn live(name: &str) -> Thread {
    let mut sent = HashMap::<RequestId, (String, usize)>::new();
    let recording = fs::read_to_string(format!("tests/fixtures/past/{name}.ndjson")).unwrap();
    for line in recording.lines() {
        let record: Value = serde_json::from_str(line).unwrap();
        let input = &record["in"];
        if input["type"] == "user" {
            let blocks = input["message"]["content"].as_array().unwrap();
            let text = blocks.iter().filter_map(|b| b["text"].as_str()).collect();
            let pictures = blocks.iter().filter(|b| b["type"] == "image").count();
            sent.insert(super::request(&input["uuid"]), (text, pictures));
        }
    }
    let mut thread = Thread::default();
    let steps = replay(&format!("past/{name}"), Mode::NoStreaming);
    for event in steps.into_iter().flat_map(|step| step.events) {
        if let Event::Read(id) = event {
            let (text, pictures) = sent.remove(&id).unwrap();
            // Claude Code writes the name of the command for the one that it took.
            thread.wrote(if text == "/cost" {
                "/usage".into()
            } else {
                text
            });
            if pictures > 0 {
                thread.said(&format!(
                    "This message had {pictures} pictures. They are not shown here."
                ));
            }
        } else {
            thread.event(event);
        }
    }
    // Nothing outlives the process.
    let items = thread.turns.iter_mut().flat_map(|turn| &mut turn.items);
    for (status, content, _) in items.filter(|(status, ..)| *status == Status::Running) {
        *status = Status::Stopped;
        if let Content::Tool(tool) = content {
            tool.note.clear();
        }
    }
    thread
}

/// The home of a person with this one session.
fn person(file: &[u8]) -> (TempDir, String) {
    let person = tempfile::tempdir().unwrap();
    let folder = person.path().join(".claude/projects/-home-dev-demo");
    fs::create_dir_all(&folder).unwrap();
    let id = "00000000-0000-4000-8000-000000000001";
    fs::write(folder.join(format!("{id}.jsonl")), file).unwrap();
    (person, id.into())
}

fn told(file: &[u8]) -> Vec<(Millis, Event)> {
    let (person, id) = person(file);
    let homes = [person.path().join(".claude")];
    let told = Claude.tell(&homes, &[], &id).unwrap();
    before_the_end(told.map_or(vec![], |(_, told)| {
        let bc_engine::Telling::File(told) = told else {
            panic!()
        };
        told.map(Result::unwrap).collect()
    }))
}

/// What is told of the file, without the last words, which say that it goes on somewhere else.
fn before_the_end(mut told: Vec<(Millis, Event)>) -> Vec<(Millis, Event)> {
    if let Some((_, last)) = told.pop() {
        let Event::Item {
            parent: None,
            content: Content::Notice(Notice::Said { text, .. }),
            ..
        } = last
        else {
            panic!("{last:?}");
        };
        assert!(text.starts_with("Continued here"), "{text}");
    }
    told
}

fn file(name: &str) -> Vec<u8> {
    let file = fs::read_to_string(format!("tests/fixtures/past/{name}.jsonl")).unwrap();
    file.into_bytes()
}

fn pairs() -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir("tests/fixtures/past")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .map(|p| p.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    names.sort();
    assert!(names.len() >= 24);
    names
}

#[test]
fn a_file_makes_the_same_thread_as_its_stream() {
    for name in pairs() {
        let live = live(&name).without_models_of_stopped();
        let mut old = Thread::default();
        for (_, event) in told(&file(&name)) {
            old.event(event);
        }
        let old = old.without_models_of_stopped();
        for (at, (old, live)) in old.turns.iter().zip(&live.turns).enumerate() {
            assert_eq!(old, live, "{name}, turn {at}");
        }
        assert_eq!(old.turns.len(), live.turns.len(), "{name}");
    }
}

/// For each subagent, by its place among them: the calls that it made itself.
fn calls(events: impl Iterator<Item = Event>) -> Vec<u32> {
    let mut agents = vec![];
    let mut seen = HashSet::new();
    for event in events {
        let Event::Item {
            key,
            parent,
            content: Content::Tool(tool),
            ..
        } = event
        else {
            continue;
        };
        if !seen.insert(key) {
            continue;
        }
        if let Some((_, calls)) = agents.iter_mut().find(|(agent, _)| Some(*agent) == parent) {
            *calls += 1;
        } else if tool.kind == ToolKind::Agent {
            agents.push((key, 0));
        }
    }
    agents.into_iter().map(|(_, calls)| calls).collect()
}

#[test]
fn a_subagent_has_the_number_of_its_calls_and_says_that_they_were_not_read() {
    for name in ["subagent", "subagent_continued", "subagent_failed"] {
        let steps = replay(&format!("past/{name}"), Mode::NoStreaming);
        let live = calls(steps.into_iter().flat_map(|step| step.events));
        let old = told(&file(name));
        let mut counted = BTreeMap::new();
        let mut unread = vec![];
        for (_, event) in &old {
            match event {
                Event::Item {
                    key,
                    parent: None,
                    content: Content::Tool(tool),
                    ..
                } if tool.kind == ToolKind::Agent => {
                    counted.entry(*key).or_insert(0);
                }
                Event::Item {
                    parent: Some(parent),
                    content: Content::Notice(Notice::Said { text, .. }),
                    ..
                } => {
                    assert!(text.contains("not read"), "{name}");
                    unread.push(*parent);
                }
                Event::Progress { key, calls, .. } => {
                    counted.insert(*key, *calls);
                }
                _ => {}
            }
        }
        assert_eq!(
            live,
            counted.values().copied().collect::<Vec<_>>(),
            "{name}"
        );
        unread.sort();
        assert_eq!(unread, counted.into_keys().collect::<Vec<_>>(), "{name}");
    }
}

/// What has to hold for any file.
fn check(events: &[(Millis, Event)], what: &str) {
    let mut open = false;
    let mut running = HashMap::new();
    for (at, event) in events {
        assert!(*at >= 0, "{what}");
        match event {
            Event::TurnStarted { .. } => {
                assert!(!open, "{what}");
                open = true;
            }
            Event::TurnEnded(_) => {
                assert!(open, "{what}");
                open = false;
            }
            Event::Item {
                key,
                parent,
                status,
                ..
            } => {
                assert!(parent.is_none_or(|p| running.contains_key(&p)), "{what}");
                running.insert(*key, *status == Status::Running);
            }
            Event::Progress { key, .. } | Event::LeftRunning { key, .. } => {
                assert!(running.contains_key(key), "{what}")
            }
            other => panic!("{what}: {other:?}"),
        }
    }
    assert!(!open, "{what}");
    assert!(!running.values().any(|running| *running), "{what}");
}

#[test]
fn no_field_can_be_wrong_enough_to_stop_the_reader() {
    let odd = [
        json!(null),
        json!(-1),
        json!(""),
        json!("x\n</result><result>"),
        json!([[], {}]),
        json!({"type": "tool_result", "content": 7}),
    ];
    for name in pairs() {
        let file = String::from_utf8(file(&name)).unwrap();
        let rows: Vec<Value> = file
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        for (at, odd) in odd.iter().enumerate() {
            let mut paths = vec![];
            for (line, row) in rows.iter().enumerate() {
                fields(row, &mut vec![], &mut |path| {
                    paths.push((line, path.to_vec()))
                });
            }
            // Every field once, spread over as few files as the time of a test allows.
            for step in 0..12 {
                let mut rows = rows.clone();
                for (line, path) in paths.iter().skip(step).step_by(12) {
                    if let Some(field) = field(&mut rows[*line], path) {
                        *field = odd.clone();
                    }
                }
                let lines: Vec<_> = rows.iter().map(Value::to_string).collect();
                check(&told(lines.join("\n").as_bytes()), &format!("{name}, {at}"));
            }
        }
    }
}

fn fields(value: &Value, path: &mut Vec<String>, each: &mut impl FnMut(&[String])) {
    if !path.is_empty() {
        each(path);
    }
    let inner: Vec<_> = match value {
        Value::Object(fields) => fields.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Value::Array(items) => (0..).map(|n: usize| n.to_string()).zip(items).collect(),
        _ => vec![],
    };
    for (name, value) in inner {
        path.push(name);
        fields(value, path, each);
        path.pop();
    }
}

fn field<'a>(value: &'a mut Value, path: &[String]) -> Option<&'a mut Value> {
    path.iter().try_fold(value, |value, name| match value {
        Value::Array(items) => items.get_mut(name.parse::<usize>().ok()?),
        _ => value.get_mut(name.as_str()),
    })
}

#[test]
fn lines_in_any_order_and_a_file_cut_anywhere_can_be_read() {
    for name in pairs() {
        let whole = file(&name);
        for part in 0..40 {
            let cut = whole.len() * part / 40;
            check(&told(&whole[..cut]), &format!("{name}, first {cut}"));
            check(&told(&whole[cut..]), &format!("{name}, from {cut}"));
        }
        let lines: Vec<_> = whole.split(|b| *b == b'\n').collect();
        let backwards: Vec<_> = lines.iter().rev().copied().collect();
        check(&told(&backwards.join(&b'\n')), &name);
        let twice = [&lines[..], &lines[..]].concat();
        check(&told(&twice.join(&b'\n')), &name);
    }
}
