//! The session file of a Claude that somebody else runs.
#![cfg(test)]

use bc_engine::{Cx, Engine, Event, Reader, rows::Paths};
use bc_engine_claude::Claude;
use bc_proto::{Content, Failure, Outcome, Status, ToolKind};
use serde_json::{Value, json};

struct Read {
    reader: Box<dyn Reader>,
    cx: Cx,
}

impl Read {
    fn new() -> Self {
        let paths = Paths {
            cwd: "/home/me/demo".into(),
            person: Some("/home/me".into()),
        };
        Self {
            reader: Claude.reader(paths).unwrap(),
            cx: Cx::default(),
        }
    }

    fn row(&mut self, row: Value) -> Vec<Event> {
        self.reader.line(row.to_string().as_bytes(), &mut self.cx);
        // The next daemon can take over at any line.
        self.reader = Claude.read_on(self.reader.save().unwrap()).unwrap();
        std::mem::take(&mut self.cx.events)
    }

    fn end(&mut self) -> Vec<Event> {
        self.reader.end(&mut self.cx);
        std::mem::take(&mut self.cx.events)
    }

    fn asked(&mut self) {
        let asked = self.row(json!({
            "type": "user", "uuid": "1", "timestamp": "2026-12-27T10:00:00.000Z", "promptSource": "sdk",
            "message": {"role": "user", "content": "Look around"},
        }));
        assert_eq!(asked[0], Event::TurnStarted { by_agent: false });
        let said = Content::User("Look around".into());
        assert!(matches!(&asked[1], Event::Item { content, .. } if *content == said));
    }
}

fn agent(id: &str, stop: &str, block: &Value) -> Value {
    json!({
        "type": "assistant", "uuid": id, "timestamp": "2026-12-27T10:00:01.000Z",
        "message": {"id": id, "role": "assistant", "model": "claude-haiku-5-5", "stop_reason": stop, "content": [block]},
    })
}

fn call() -> Value {
    let input = json!({"command": "ls", "description": "List the files"});
    let block = json!({"type": "tool_use", "id": "t1", "name": "Bash", "input": input});
    agent("m1", "tool_use", &block)
}

fn statuses(events: &[Event]) -> Vec<Status> {
    let status = |event: &Event| match event {
        Event::Item { status, .. } => Some(*status),
        _ => None,
    };
    events.iter().filter_map(status).collect()
}

#[test]
fn a_session_is_what_was_asked_done_and_said() {
    let mut read = Read::new();
    read.asked();
    assert_eq!(read.reader.model(), "");
    let began = read.row(call());
    assert_eq!(read.reader.model(), "Haiku 5.5");
    let Some(Event::Item {
        status,
        content: Content::Tool(tool),
        key,
        ..
    }) = began.first()
    else {
        panic!("{began:?}")
    };
    assert_eq!(
        (*status, tool.kind, &*tool.label),
        (Status::Running, ToolKind::Command, "List the files")
    );
    let result = json!([{"type": "tool_result", "tool_use_id": "t1", "content": "a\nb"}]);
    let ended = read.row(json!({
        "type": "user", "uuid": "2", "timestamp": "2026-12-27T10:00:02.000Z",
        "message": {"role": "user", "content": result}, "toolUseResult": {"stdout": "a\nb", "stderr": ""},
    }));
    let same = |event: &Event| matches!(event, Event::Item { key: k, .. } if k == key);
    assert!(ended.iter().any(same));
    assert_eq!(statuses(&ended), [Status::Done]);
    // What a subagent does is not what the agent says.
    let mut beside = agent("m2", "end_turn", &json!({"type": "text", "text": "No"}));
    beside["isSidechain"] = true.into();
    assert_eq!(read.row(beside), []);
    let said = read.row(agent(
        "m3",
        "end_turn",
        &json!({"type": "text", "text": "Two files."}),
    ));
    let words = Content::Text("Two files.".into());
    assert!(matches!(&said[..], [Event::Item { content, .. }] if *content == words));
    assert_eq!(read.end(), [Event::TurnEnded(Outcome::Completed)]);
    assert_eq!(read.end(), [], "and nothing about where it goes on");
}

#[test]
fn a_session_that_ends_in_a_call_was_stopped() {
    let mut read = Read::new();
    read.asked();
    read.row(call());
    let ended = read.end();
    assert_eq!(statuses(&ended), [Status::Stopped]);
    assert_eq!(ended.last(), Some(&Event::TurnEnded(Outcome::Stopped)));
}

#[test]
fn a_failure_says_why() {
    let mut read = Read::new();
    read.asked();
    let text = "API Error: 500 It broke";
    let mut failed = agent(
        "m1",
        "stop_sequence",
        &json!({"type": "text", "text": text}),
    );
    failed["isApiErrorMessage"] = true.into();
    failed["message"]["model"] = "<synthetic>".into();
    read.row(failed);
    assert_eq!(read.reader.model(), "");
    let ended = read.end();
    let why = |failure: &Failure| matches!(failure, Failure::Agent { message } if message.contains("It broke"));
    assert!(
        matches!(ended.last(), Some(Event::TurnEnded(Outcome::Failed(f))) if why(f)),
        "{ended:?}"
    );
}
