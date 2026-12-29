#![cfg(test)]

mod common;

use bc_engine::{Command, Cx, Event, Image, NewPart, Protocol};
use bc_proto::{Content, Format, RequestId, Status};
use serde_json::{Value, json};
use std::path::Path;

fn opened() -> Box<dyn Protocol> {
    common::opened(common::spec(Path::new("/home/me")))
}

fn feed(wire: &mut dyn Protocol, method: &str, mut params: Value) -> Cx {
    params["threadId"] = "main".into();
    let line = json!({"method":method,"params":params});
    let mut cx = Cx::default();
    wire.line(&serde_json::to_vec(&line).unwrap(), &mut cx);
    cx
}

fn parts(cx: Cx) -> Vec<NewPart> {
    let Some(Event::Item {
        parts: Some(parts), ..
    }) = cx.events.into_iter().next()
    else {
        panic!("no item")
    };
    parts
}

#[test]
fn an_output_that_codex_cut_is_no_file_with_line_numbers() {
    // Recorded: of more than 1 MiB both ends are kept, with this between them.
    let end = "a line\n".repeat((1 << 19) / 7);
    let cut = format!("{end}\n... 1640319 bytes omitted ...\n{end}a line\na line\n");
    assert!(cut.len() > 1 << 20);
    let total = Some(cut.len() as u64 + 1_640_319);
    for (output, format, total) in [
        (&cut, Format::Output, total),
        (&end, Format::Source { from: 1 }, None),
    ] {
        let mut wire = opened();
        let item = json!({
            "type":"commandExecution","id":"x","command":"bash -lc 'cat big.txt'","status":"completed",
            "commandActions":[{"type":"read","name":"big.txt","path":"/home/me/demo/big.txt"}],
            "aggregatedOutput":output,"exitCode":0
        });
        let parts = parts(feed(wire.as_mut(), "item/completed", json!({"item":item})));
        let part = parts.last().unwrap();
        assert_eq!((part.format, &part.text), (format, output));
        assert_eq!(part.total, total);
    }
}

#[test]
fn pictures_reach_no_event_and_are_passed_on_once() {
    let data = "A".repeat(15 * 1024 * 1024);
    let mut wire = opened();
    let result = json!({"content":[{"type":"image","mimeType":"image/png","data":data}]});
    let item = json!({
        "type":"mcpToolCall","id":"x","server":"shots","tool":"take","arguments":{"image":{"type":"image","data":data}},
        "status":"completed","result":result
    });
    let shown = parts(feed(wire.as_mut(), "item/completed", json!({"item":item})));
    assert!(shown.iter().map(|p| p.text.len()).sum::<usize>() < 1000);

    let mut cx = Cx::default();
    let message = Command::Message {
        request: RequestId::from_u128(1),
        history: None,
        text: "Look".into(),
        pictures: vec![Image {
            media_type: "image/png",
            base64: data.clone(),
        }],
    };
    wire.command(message, &mut cx);
    assert_eq!(cx.lines.len(), 1);
    assert!(cx.lines[0].len() < data.len() + 500 && !cx.lines[0].contains('\n'));
}

#[test]
fn thousands_of_calls_at_once_and_a_text_in_a_hundred_thousand_pieces() {
    const CALLS: usize = 5000;
    let mut wire = opened();
    let w = wire.as_mut();
    feed(w, "turn/started", json!({"turn":{"id":"one"}}));
    let call = |n: usize, status: &str| {
        json!({"item":{
            "type":"mcpToolCall","id":format!("call {n}"),"server":"s","tool":"t","status":status
        }})
    };
    for n in 0..CALLS {
        feed(w, "item/started", call(n, "inProgress"));
    }
    for n in (0..CALLS).rev() {
        let cx = feed(w, "item/completed", call(n, "completed"));
        let [Event::Item { key, status, .. }] = cx.events.as_slice() else {
            panic!("{:?}", cx.events)
        };
        assert_eq!((key.0, *status), (n as u64 + 1, Status::Done));
    }

    let item = |text: &str| json!({"item":{"type":"agentMessage","id":"m","text":text}});
    feed(w, "item/started", item(""));
    let mut text = String::new();
    for n in 0..100_000 {
        let delta = format!("{n} ");
        let cx = feed(
            w,
            "item/agentMessage/delta",
            json!({"itemId":"m","delta":delta}),
        );
        let new = match cx.events.as_slice() {
            [Event::Append { text, .. }] => text,
            [
                Event::Item {
                    content: Content::Text(text),
                    ..
                },
            ] => text,
            other => panic!("{other:?}"),
        };
        text.push_str(new);
    }
    let cx = feed(w, "item/completed", item(&text));
    assert!(matches!(
        cx.events.as_slice(),
        [Event::Item { content: Content::Text(whole), status: Status::Done, .. }] if *whole == text
    ));
}
