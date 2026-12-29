use super::{
    Step, golden,
    rules::{Rules, spoil},
    store,
};
use bc_engine::{Event, Teller, Telling};
use bc_proto::{Content, Millis, Notice, Outcome, Status};
use serde_json::{Value, json};
use std::path::Path;
use std::{collections::VecDeque, fs};

const AGENTS: [&str; 6] = ["antigravity", "gemini", "kimi", "grok", "opencode", "muse"];

fn open(name: &str, id: &str) -> Box<dyn Teller> {
    let person = tempfile::tempdir().unwrap();
    let home = store::sample(person.path(), name, id);
    let env = [
        ("HOME".into(), person.path().into()),
        (
            format!("BATTLECRUISER_{}", name.to_uppercase()).into(),
            std::env::current_exe().unwrap().into(),
        ),
    ];
    let (past, telling) = store::engine(name)
        .tell(&[home], &env, id, None)
        .unwrap()
        .unwrap();
    assert!(past.folder.is_some());
    let Telling::Agent(launch, teller) = telling else {
        panic!()
    };
    assert_eq!(launch.cwd, Path::new("/home/me/project"));
    teller
}

fn records(name: &str) -> Vec<Value> {
    fs::read_to_string(format!("tests/told/{name}.ndjson"))
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

fn replay(name: &str, garbage: bool) -> String {
    let records = records(name);
    let id = records[0]["open"]["tell"].as_str().unwrap();
    let mut teller = open(name, id);
    let mut written = VecDeque::new();
    let mut rules = Rules::default();
    rules.telling = true;
    let mut seen = String::new();
    let mut sent = 0;
    let mut done = false;
    let mut lines = teller.open();
    for record in &records[1..] {
        for line in lines.drain(..) {
            let mut line: Value = serde_json::from_str(&line).unwrap();
            if line["method"] == "initialize" {
                line["params"]["clientInfo"]["version"] = "0.0.0".into();
            }
            if let Some(id) = line["id"].as_u64() {
                sent = id;
            }
            written.push_back(line);
        }
        if garbage {
            for line in golden::garbage(id, sent) {
                if String::from_utf8_lossy(&line).contains("user_message_chunk") {
                    continue;
                }
                let batch = teller.line(&line, 1).unwrap();
                assert!(
                    batch.lines.is_empty() && batch.events.is_empty(),
                    "{:?}",
                    String::from_utf8_lossy(&line)
                );
            }
            let line = record["out"].to_string();
            let batch = teller.line(&line.as_bytes()[..line.len() / 2], 1).unwrap();
            assert!(batch.lines.is_empty() && batch.events.is_empty());
        }
        if let Some(line) = record.get("in") {
            assert_eq!(written.pop_front().as_ref(), Some(line));
        } else if let Some(frame) = record.get("out") {
            let batch = teller
                .line(frame.to_string().as_bytes(), 1800000000000)
                .unwrap();
            done = batch.done;
            lines = batch.lines;
            for (at, event) in batch.events {
                rules.check(event.clone());
                let row = golden::listing(vec![Step {
                    events: vec![event],
                    ..Default::default()
                }]);
                seen.push_str(&format!("{at} {row}"));
            }
        }
    }
    assert!(done && lines.is_empty() && written.is_empty());
    assert!(!rules.open && rules.running.is_empty() && rules.streams.is_empty());
    seen
}

#[test]
fn recordings() {
    for name in AGENTS {
        let actual = replay(name, false);
        assert_eq!(actual, replay(name, true));
        let path = format!("tests/golden/{name}_told.txt");
        if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
            fs::write(&path, &actual).unwrap();
        }
        assert_eq!(actual, fs::read_to_string(path).unwrap());
    }
}

pub fn odd(odd: &[Value], roll: &mut impl FnMut(usize) -> usize) {
    for name in AGENTS {
        let records = records(name);
        for _ in 0..20 {
            let mut teller = open(name, records[0]["open"]["tell"].as_str().unwrap());
            teller.open();
            let mut rules = Rules::default();
            rules.telling = true;
            for frame in records.iter().filter_map(|r| r.get("out")) {
                let mut frame = frame.clone();
                if roll(4) == 0 {
                    spoil(&mut frame, &mut roll(40), &odd[roll(odd.len())]);
                }
                let Ok(batch) = teller.line(frame.to_string().as_bytes(), 1) else {
                    break;
                };
                for (_, event) in batch.events {
                    rules.check(event);
                }
                if batch.done {
                    assert!(!rules.open && rules.running.is_empty());
                }
            }
        }
    }
}

fn start(name: &str) -> Box<dyn Teller> {
    let mut t = open(name, records(name)[0]["open"]["tell"].as_str().unwrap());
    t.open();
    t
}
fn loaded(name: &str) -> Box<dyn Teller> {
    let mut t = start(name);
    t.line(
        br#"{"id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}"#,
        1,
    )
    .unwrap();
    t
}
fn steps(name: &str, updates: Vec<Value>) -> Vec<(Millis, Event)> {
    let id = records(name)[0]["open"]["tell"].clone();
    let mut t = loaded(name);
    let mut events = vec![];
    for (n, update) in updates.into_iter().enumerate() {
        let line = json!({"method":"session/update","params":{"sessionId":id,"update":update,"_meta":{"agentTimestampMs":n+10}}});
        events.extend(t.line(line.to_string().as_bytes(), 1).unwrap().events);
    }
    events.extend(t.line(br#"{"id":2,"result":{}}"#, 99).unwrap().events);
    events
}
#[test]
fn white_space_only_continues_text() {
    let user = |text: &str| json!({"sessionUpdate":"user_message_chunk","content":{"text":text}});
    let agent = |text: &str| json!({"sessionUpdate":"agent_message_chunk","content":{"text":text}});
    for text in ["", "  "] {
        let rows = steps("grok", vec![agent(" "), user(text), agent("  ")]);
        assert!(matches!(
            rows[..],
            [
                (11, Event::TurnStarted { by_agent: false }),
                (11, Event::TurnEnded(Outcome::Stopped)),
                (
                    _,
                    Event::Item {
                        content: Content::Notice(_),
                        ..
                    }
                ),
            ]
        ));
    }
    let rows = steps(
        "grok",
        vec![user("hi"), agent("one"), agent("\n"), agent("two")],
    );
    assert!(
        rows.iter()
            .any(|(_, e)| matches!(e, Event::Append { text, .. } if text == "\n"))
    );
}

#[test]
fn messages_attachments_and_a_missing_end() {
    let file = json!({"sessionUpdate":"user_message_chunk","content":{"type":"image"}});
    let user = json!({"sessionUpdate":"user_message_chunk","content":{"text":"u"}});
    let answer = json!({"sessionUpdate":"agent_message_chunk","content":{"text":"ok"}});
    let rows = steps(
        "grok",
        vec![
            file.clone(),
            user.clone(),
            user,
            file.clone(),
            file.clone(),
            answer,
            file,
        ],
    );
    assert!(matches!(
        rows[0],
        (10, Event::TurnStarted { by_agent: false })
    ));
    assert!(matches!(
        rows[1..3],
        [
            (
                _,
                Event::Item {
                    content: Content::User(_),
                    ..
                }
            ),
            (
                _,
                Event::Item {
                    content: Content::User(_),
                    ..
                }
            )
        ]
    ));
    let notices: Vec<_> = rows
        .iter()
        .filter_map(|(_, e)| match e {
            Event::Item {
                content: Content::Notice(Notice::Said { text, .. }),
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        notices[0],
        "This message had 3 attachments. They are not shown here."
    );
    assert_eq!(
        notices[1],
        "This message had 1 attachment. It is not shown here."
    );
    assert!(rows.contains(&(15, Event::TurnEnded(Outcome::Completed))));
    assert!(rows.contains(&(16, Event::TurnEnded(Outcome::Stopped))));
}
#[test]
fn nothing_said_and_requests_and_errors() {
    assert!(steps("kimi", vec![]).is_empty());
    for (line, why) in [
        (r#"{"id":1,"result":{"protocolVersion":2}}"#, "version"),
        (r#"{"id":1,"result":{"protocolVersion":1}}"#, "cannot load"),
        (r#"{"id":1,"error":{"message":"bad"}}"#, "bad"),
        (
            r#"{"id":1,"error":{"code":-32000,"message":"Authentication required"}}"#,
            "kimi login",
        ),
    ] {
        assert!(
            start("kimi")
                .line(line.as_bytes(), 1)
                .err()
                .unwrap()
                .to_string()
                .contains(why)
        );
    }
    let mut t = loaded("grok");
    for (method, why) in [
        ("session/request_permission", "cancelled"),
        ("new", "Method not found"),
    ] {
        let line = json!({"method":method,"id":77});
        let reply = t.line(line.to_string().as_bytes(), 1).unwrap();
        assert!(reply.lines[0].contains(why));
    }
    assert_eq!(
        t.line(br#"{"id":2,"error":{"message":"in use"}}"#, 1)
            .err()
            .unwrap()
            .to_string(),
        "in use"
    );
}
#[test]
fn unfinished_calls_close_only_at_the_end() {
    let call = |id, kind| json!({"sessionUpdate":"tool_call","kind":kind,"toolCallId":id,"title":"work","status":"in_progress"});
    let mut background = call("bg", "execute");
    background["rawInput"] = json!({"run_in_background":true});
    let user = json!({"sessionUpdate":"user_message_chunk","content":{"text":"u"}});
    let events = steps(
        "kimi",
        vec![
            call("late", "execute"),
            call("cmd", "execute"),
            call("file", "read"),
            background,
            user.clone(),
            json!({"sessionUpdate":"agent_message_chunk","content":{"text":"reply"}}),
            user,
            json!({"sessionUpdate":"tool_call_update","toolCallId":"late","status":"completed"}),
        ],
    );
    let mut ends = 0;
    let mut closed = vec![];
    for (_, e) in events {
        match e {
            Event::TurnEnded(_) => ends += 1,
            Event::Item {
                key,
                status,
                content: Content::Tool(t),
                ..
            } if status != Status::Running => {
                assert!(ends >= 2);
                if key.0 == 4 {
                    assert!(t.note.is_empty());
                }
                closed.push((key.0, status));
            }
            _ => {}
        }
    }
    assert_eq!(
        closed,
        [
            (1, Status::Done),
            (2, Status::Stopped),
            (3, Status::Done),
            (4, Status::Done)
        ]
    );
}

#[test]
fn a_call_that_grok_leaves_open_ends_at_the_last_update() {
    let call = json!({"sessionUpdate":"tool_call","toolCallId":"c","title":"work","kind":"execute","status":"in_progress"});
    let rows = steps("grok", vec![call]);
    assert!(rows.iter().any(|(at, event)| {
        *at == 10
            && matches!(
                event,
                Event::Item {
                    status: Status::Stopped,
                    content: Content::Tool(_),
                    ..
                }
            )
    }));
}
