use super::{Step, fixtures, replay};
use bc_engine::{Event, Key};
use bc_proto::{Content, Model};
use std::fmt::Write;
use std::fs;
use std::path::Path;

/// Lines that say nothing in the conversation `session`, while the answer to request `id` is awaited or just came.
pub fn garbage(session: &str, id: u64) -> Vec<Vec<u8>> {
    let mut lines: Vec<Vec<u8>> = [
        "not json",
        "null",
        "[]",
        "42",
        "{}",
        r#"{"method":"session/update"}"#,
        r#"{"method":"session/update","params":[]}"#,
        r#"{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"x"}}}}"#,
        r#"{"method":"session/update","params":{"sessionId":7,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"x"}}}}"#,
        r#"{"method":"session/update","params":{"sessionId":"another","update":{"sessionUpdate":"tool_call","toolCallId":"x","title":"x"}}}"#,
        r#"{"method":"$/new","params":{}}"#,
        r#"{"method":7}"#,
        r#"{"id":null,"method":"session/request_permission","params":{}}"#,
        r#"{"id":[1],"method":"session/request_permission","params":{}}"#,
        r#"{"id":99999,"result":{"stopReason":"end_turn"}}"#,
        r#"{"id":99999,"error":{"code":-32000,"message":"x"}}"#,
        r#"{"result":{"stopReason":"end_turn"}}"#,
        r#"{"id":null,"result":{"stopReason":"end_turn"}}"#,
    ]
    .map(Into::into)
    .to_vec();
    for answer in [
        String::new(),
        r#","error":"x""#.into(),
        r#","error":null"#.into(),
    ] {
        lines.push(format!(r#"{{"id":{id}{answer}}}"#).into());
    }
    lines.push(format!(r#"{{"id":"{id}","result":{{"stopReason":"end_turn"}}}}"#).into());
    for update in [
        "null",
        "[]",
        r#"{"sessionUpdate":7}"#,
        r#"{"sessionUpdate":"new","content":{"type":"text","text":"x"}}"#,
        r#"{"sessionUpdate":"agent_message_chunk"}"#,
        r#"{"sessionUpdate":"agent_message_chunk","content":"x"}"#,
        r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":7}}"#,
        r#"{"sessionUpdate":"agent_thought_chunk","content":{"type":"image","data":"x"}}"#,
        r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"x"}}"#,
        r#"{"sessionUpdate":"tool_call","title":"x"}"#,
        r#"{"sessionUpdate":"tool_call_update","toolCallId":7,"status":"completed"}"#,
        r#"{"sessionUpdate":"plan"}"#,
        r#"{"sessionUpdate":"plan","entries":[null,7,{"content":7}]}"#,
        r#"{"sessionUpdate":"config_option_update","configOptions":7}"#,
    ] {
        lines.push(
            format!(r#"{{"method":"session/update","params":{{"sessionId":"{session}","update":{update}}}}}"#).into(),
        );
    }
    lines.push(format!("{}0{}", "[".repeat(2000), "]".repeat(2000)).into());
    lines.push(b"\xff".to_vec());
    lines
}

fn model(out: &mut String, m: &Model) {
    let efforts = match m.efforts_later {
        true => "later".into(),
        false => m.efforts.join(" "),
    };
    write!(out, " {} {:?} [{efforts}]", m.id, m.name).unwrap();
}

pub fn listing(steps: Vec<Step>) -> String {
    let mut out = String::new();
    let mut append: Option<(Key, String)> = None;
    let flush = |out: &mut String, append: &mut Option<(Key, String)>| {
        if let Some((key, text)) = append.take() {
            writeln!(out, "+{} {text:?}", key.0).unwrap();
        }
    };
    for step in steps {
        if !step.told.is_null() {
            flush(&mut out, &mut append);
            writeln!(out, "< {}", step.told).unwrap();
        }
        for line in step.lines {
            flush(&mut out, &mut append);
            writeln!(out, "> {line}").unwrap();
        }
        for event in step.events {
            // The menu is separate from the transcript. Check it against each agent below.
            if matches!(event, Event::Commands(_)) {
                continue;
            }
            if let Event::Append { key, text } = event {
                if let Some((last, body)) = &mut append
                    && *last == key
                {
                    body.push_str(&text);
                } else {
                    flush(&mut out, &mut append);
                    append = Some((key, text));
                }
                continue;
            }
            flush(&mut out, &mut append);
            match event {
                Event::Models(models) => {
                    out.push_str("Models");
                    models.iter().for_each(|m| model(&mut out, m));
                }
                Event::Model(m) => {
                    out.push_str("Model");
                    model(&mut out, &m);
                }
                Event::Item {
                    key,
                    status,
                    content,
                    parts,
                    ..
                } => {
                    write!(out, "#{} {status:?} ", key.0).unwrap();
                    match content {
                        Content::Tool(t) => {
                            write!(
                                out,
                                "{} {:?} {:?} {:?} {:?}",
                                t.name, t.kind, t.label, t.detail, t.note
                            )
                            .unwrap();
                            if let Some(c) = t.changed {
                                write!(out, " +{} -{}", c.added, c.removed).unwrap();
                            }
                        }
                        other => write!(out, "{other:?}").unwrap(),
                    }
                    for part in parts.into_iter().flatten() {
                        if let Some(picture) = part.picture {
                            write!(out, " | {picture:?}").unwrap();
                            continue;
                        }
                        write!(out, " | {:?} {:?}", part.format, part.text).unwrap();
                    }
                }
                other => write!(out, "{other:?}").unwrap(),
            }
            out.push('\n');
        }
    }
    flush(&mut out, &mut append);
    out
}

#[test]
fn golden() {
    let update = std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1");
    let mut wrong = Vec::new();
    for name in fixtures() {
        let actual = listing(replay(&name, false));
        let path = Path::new("tests/golden").join(format!("{name}.txt"));
        if update {
            fs::write(&path, &actual).unwrap();
        }
        let expected = fs::read_to_string(&path).unwrap_or_default();
        if actual != expected {
            wrong.push(name);
        }
    }
    assert!(wrong.is_empty(), "these changed: {wrong:?}");
}

#[test]
fn live_sessions_advertise_their_own_commands() {
    for (agent, first) in [
        ("kimi", "/compact"),
        ("grok", "/compact"),
        ("antigravity", "/goal"),
        ("gemini", "/memory"),
        ("opencode", "/init"),
        ("muse", "/compact"),
    ] {
        let steps = replay(&format!("{agent}_work"), false);
        let list = steps
            .into_iter()
            .flat_map(|step| step.events)
            .find_map(|event| match event {
                Event::Commands(list) => Some(list),
                _ => None,
            })
            .unwrap();
        assert_eq!(list[0].name, first, "{agent}");
    }
}
