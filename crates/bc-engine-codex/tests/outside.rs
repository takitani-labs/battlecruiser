//! The session file of a Codex that somebody else runs.
#![cfg(test)]

use bc_engine::{Cx, Engine, Event, Key, NewPart, Reader, rows::Paths};
use bc_engine_codex::Codex;
use bc_proto::{Changed, Content, Failure, Format, Outcome, Status, Tool, ToolKind};
use serde_json::{Value, json};

struct Read {
    reader: Box<dyn Reader>,
    cx: Cx,
}

impl Read {
    fn new() -> Self {
        let paths = Paths {
            cwd: "/elsewhere".into(),
            person: Some("/home/me".into()),
        };
        let mut read = Self {
            reader: Codex.reader(paths).unwrap(),
            cx: Cx::default(),
        };
        read.row("session_meta", json!({"id": "1", "cwd": "/home/me/demo"}));
        read
    }

    fn row(&mut self, kind: &str, payload: Value) {
        let row =
            json!({"timestamp": "2026-12-27T10:00:00.000Z", "type": kind, "payload": payload});
        self.reader.line(row.to_string().as_bytes(), &mut self.cx);
        // The next daemon can take over at any line.
        self.reader = Codex.read_on(self.reader.save().unwrap()).unwrap();
    }

    fn event(&mut self, event: Value) -> Vec<Event> {
        self.row("event_msg", event);
        std::mem::take(&mut self.cx.events)
    }

    fn item(&mut self, item: Value) -> Vec<Event> {
        self.event(json!({"type": "item_completed", "item": item}))
    }

    fn response(&mut self, item: Value) -> Vec<Event> {
        self.row("response_item", item);
        std::mem::take(&mut self.cx.events)
    }

    fn begin(&mut self) {
        let began = self.event(json!({"type": "task_started", "turn_id": "t"}));
        assert_eq!(began, [Event::TurnStarted { by_agent: false }]);
    }
}

fn said(key: u64, content: Content) -> Event {
    Event::Item {
        key: Key(key),
        parent: None,
        status: Status::Done,
        content,
        parts: None,
    }
}

fn row(event: &Event) -> (u64, Status, &Tool, &[NewPart]) {
    let Event::Item {
        key,
        parent: None,
        status,
        content: Content::Tool(tool),
        parts,
    } = event
    else {
        panic!("{event:?}")
    };
    (key.0, *status, tool, parts.as_deref().unwrap_or_default())
}

fn exec(id: &str, script: &str) -> Value {
    json!({"type": "custom_tool_call", "name": "exec", "call_id": id, "input": script})
}

fn output(id: &str, text: &str) -> Value {
    let output = json!([{"type": "input_text", "text": text}]);
    json!({"type": "custom_tool_call_output", "call_id": id, "output": output})
}

fn command(id: &str, script: &str, code: i32) -> Value {
    json!({
        "type": "CommandExecution", "id": id, "command": ["/usr/bin/zsh", "-lc", script],
        "cwd": "file:///home/me/demo", "parsed_cmd": [{"type": "unknown", "cmd": script}],
        "status": if code == 0 { "completed" } else { "failed" },
        "aggregated_output": "out\n", "exit_code": code,
    })
}

#[test]
fn a_session_is_what_was_asked_said_and_done() {
    let mut read = Read::new();
    read.begin();
    assert_eq!(read.reader.model(), "");
    read.row(
        "turn_context",
        json!({"model": "gpt-6.3", "effort": "xhigh"}),
    );
    assert_eq!(read.reader.model(), "gpt-6.3 · xhigh");
    let asked =
        json!({"type": "UserMessage", "id": "u", "content": [{"type": "text", "text": "Fix it"}]});
    assert_eq!(read.item(asked), [said(1, Content::User("Fix it".into()))]);
    let thought =
        json!({"type": "Reasoning", "id": "r", "summary_text": ["Why", "How"], "raw_content": []});
    let thought = read.item(thought);
    assert_eq!(thought, [said(2, Content::Thinking("Why\n\nHow".into()))]);
    let nothing = json!({"type": "Reasoning", "id": "r2", "summary_text": []});
    assert_eq!(read.item(nothing), []);
    let words =
        json!({"type": "AgentMessage", "id": "m", "content": [{"type": "Text", "text": "Done."}]});
    assert_eq!(read.item(words), [said(3, Content::Text("Done.".into()))]);
    let over = json!({"type": "task_complete", "turn_id": "t", "last_agent_message": "Done."});
    assert_eq!(read.event(over), [Event::TurnEnded(Outcome::Completed)]);
    read.reader.end(&mut read.cx);
    assert_eq!(read.cx.events, [], "it is over already");
}

#[test]
fn a_command_shows_while_it_runs_and_once() {
    let mut read = Read::new();
    read.begin();
    let began = read.response(exec(
        "c1",
        "text(await tools.exec_command({cmd:\"cargo test\"}))",
    ));
    let [began] = &began[..] else { panic!() };
    let (key, status, tool, _) = row(began);
    assert_eq!(
        (key, status, tool.kind),
        (1, Status::Running, ToolKind::Command)
    );
    assert_eq!((&*tool.label, &*tool.detail), ("Run", "cargo test"));

    // It takes too long for one answer, and the agent waits for it.
    assert_eq!(
        read.response(output("c1", "Script running with cell ID 7\n")),
        []
    );
    let wait = json!({"type": "function_call", "name": "wait", "call_id": "c2", "arguments": "{\"cell_id\":\"7\"}"});
    assert_eq!(read.response(wait), []);

    let ended = read.item(command("exec-1", "cargo test", 101));
    let [ended] = &ended[..] else { panic!() };
    let (key, status, tool, parts) = row(ended);
    assert_eq!((key, status, &*tool.note), (1, Status::Failed, "exit 101"));
    assert_eq!(&*tool.detail, "cargo test");
    let formats: Vec<_> = parts.iter().map(|p| (p.format, &*p.text)).collect();
    assert_eq!(
        formats,
        [(Format::Command, "cargo test"), (Format::Output, "out\n")]
    );

    // The second one in the same script has a row of its own.
    let second = read.item(command("exec-2", "ls", 0));
    assert_eq!(row(&second[0]).0, 2);
    assert_eq!(read.response(output("c2", "Script completed\n")), []);
}

#[test]
fn concurrent_commands_follow_their_call_ids() {
    let mut read = Read::new();
    read.begin();
    read.response(exec("first", "first"));
    read.response(exec("second", "second"));
    read.item(json!({"type":"WebSearch","id":"web","query":"lookup"}));
    for (id, key) in [("second", 2), ("first", 1)] {
        let mut item = command(&format!("exec-{id}"), id, 0);
        item["call_id"] = id.into();
        assert_eq!(row(&read.item(item)[0]).0, key);
    }
}

#[test]
fn a_script_without_a_command_leaves_no_row() {
    let mut read = Read::new();
    read.begin();
    assert_eq!(
        read.response(exec("c1", "store('a', 1)\ntext('b')")).len(),
        1
    );
    let words =
        json!({"type": "AgentMessage", "id": "m", "content": [{"type": "Text", "text": "Hm"}]});
    assert_eq!(read.item(words).len(), 1);
    let gone = read.response(output("c1", "Script completed\n"));
    assert_eq!(gone, [Event::Removed(Key(1))]);
}

#[test]
fn files_pictures_and_other_calls_look_like_those_of_the_app_server() {
    let mut read = Read::new();
    read.begin();
    let diff = "@@ -1 +1,2 @@\n-a\n+b\n+c\n";
    let change = json!({"/home/me/demo/src/a.rs": {"type": "update", "unified_diff": diff, "move_path": null}});
    let edit = read
        .item(json!({"type": "FileChange", "id": "f", "changes": change, "status": "completed"}));
    let (_, status, tool, parts) = row(&edit[0]);
    assert_eq!(
        (status, &*tool.label, &*tool.detail),
        (Status::Done, "Edit a.rs", "src")
    );
    let changed = Changed {
        added: 2,
        removed: 1,
    };
    assert_eq!((tool.changed, &*parts[0].text), (Some(changed), diff));

    let change = json!({"/home/me/demo/b.rs": {"type": "add", "content": "one\ntwo\n"}});
    let new = read
        .item(json!({"type": "FileChange", "id": "g", "changes": change, "status": "completed"}));
    let (_, _, tool, parts) = row(&new[0]);
    assert_eq!((&*tool.label, &*tool.note), ("Create b.rs", "2 lines"));
    assert_eq!(parts[0].text, "one\ntwo\n");

    let look = read.item(
        json!({"type": "ImageView", "id": "i", "path": "file:///home/me/demo/my%20shot.png"}),
    );
    let (_, _, tool, parts) = row(&look[0]);
    assert_eq!((&*tool.label, parts.len()), ("Read my shot.png", 1));

    let mut search = command("e", "rg -n word src", 0);
    search["parsed_cmd"] =
        json!([{"type": "search", "cmd": "rg -n word src", "query": "word", "path": "src"}]);
    let search = read.item(search);
    assert_eq!(
        (row(&search[0]).2.kind, &*row(&search[0]).2.detail),
        (ToolKind::Search, "word in src")
    );
    let mut files = command("l", "ls src", 0);
    files["parsed_cmd"] = json!([{"type": "list_files", "cmd": "ls src", "path": "src"}]);
    assert_eq!(row(&read.item(files)[0]).2.label, "List files");

    let web = json!({"type": "Extension", "kind": "web_search", "id": "w", "query": "rust",
        "action": {"type": "open_page", "url": "https://example.com/a"}});
    assert_eq!(row(&read.item(web)[0]).2.label, "Fetch example.com");
    let mcp = json!({"type": "McpToolCall", "id": "p", "server": "docs", "tool": "find", "arguments": {"q": "x"},
        "status": "completed", "result": {"content": [{"type": "text", "text": "found"}]}});
    let mcp = read.item(mcp);
    let (_, _, tool, parts) = row(&mcp[0]);
    assert_eq!((&*tool.name, &*parts[1].text), ("mcp__docs__find", "found"));
}

#[test]
fn what_runs_when_the_session_ends_is_stopped() {
    let mut read = Read::new();
    read.begin();
    read.response(exec("c1", "run({cmd:'sleep 9'})"));
    let child = json!({"type": "SubAgentActivity", "id": "s", "kind": "started", "agent_thread_id": "t2",
        "agent_path": "/root/look_around", "model": null});
    let child = read.item(child);
    let (_, status, tool, _) = row(&child[0]);
    assert_eq!(
        (status, tool.kind, &*tool.label),
        (Status::Running, ToolKind::Agent, "Agent: look_around")
    );
    let stopped = read.event(json!({"type": "turn_aborted", "reason": "interrupted"}));
    let status: Vec<_> = stopped[..2].iter().map(|event| row(event).1).collect();
    assert_eq!(status, [Status::Stopped, Status::Stopped]);
    assert_eq!(stopped[2..], [Event::TurnEnded(Outcome::Stopped)]);

    // Killed, so it wrote nothing.
    read.begin();
    read.response(exec("c2", "run({cmd:'sleep 9'})"));
    read.reader.end(&mut read.cx);
    assert_eq!(row(&read.cx.events[0]).1, Status::Stopped);
    assert_eq!(read.cx.events[1..], [Event::TurnEnded(Outcome::Stopped)]);
}

#[test]
fn a_failure_says_why() {
    let mut read = Read::new();
    read.begin();
    let error = json!({"message": "The usage limit is reached.", "codex_error_info": "usage_limit_exceeded"});
    let over = read.event(json!({"type": "task_complete", "error": error}));
    let message = "The usage limit is reached.".into();
    assert_eq!(
        over,
        [Event::TurnEnded(Outcome::Failed(Failure::Agent {
            message
        }))]
    );
}

#[test]
fn a_line_can_be_anything() {
    let mut read = Read::new();
    for line in [
        &b""[..],
        b"no",
        b"[]",
        b"7",
        b"{}",
        br#"{"type":"event_msg"}"#,
        br#"{"type":"event_msg","payload":{"type":"item_completed","item":[]}}"#,
        br#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"FileChange","id":"x","changes":[7]}}}"#,
        br#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","id":"y","command":"ls"}}}"#,
        br#"{"type":"response_item","payload":{"type":"custom_tool_call","call_id":"","input":7}}"#,
        br#"{"type":"response_item","payload":{"type":"function_call","call_id":"a","arguments":"["}}"#,
        br#"{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"a","output":{}}}"#,
        br#"{"type":"turn_context","payload":{"model":["x"],"effort":7}}"#,
    ] {
        read.reader.line(line, &mut read.cx);
    }
    assert_eq!(read.reader.model(), "");
}
