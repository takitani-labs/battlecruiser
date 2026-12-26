use super::*;
use bc_engine::{Engine as _, NewPicture};
use bc_engine_claude::Claude;
use bc_proto::Original;

fn image(kind: &str, base64: &str) -> Value {
    json!({"type":"image","source":{"type":"base64","media_type":kind,"data":base64}})
}

fn text(text: &str) -> Value {
    json!({"type":"text","text":text})
}

fn sent(kind: &str, base64: &str, file: Option<&str>, original: Option<Original>) -> NewPicture {
    NewPicture::Sent {
        base64: base64.into(),
        media_type: kind.into(),
        file: file.map(str::to_owned),
        original,
    }
}

/// The parts in words: a picture is its bytes.
fn said(parts: &[NewPart]) -> Vec<&str> {
    let word = |part| match part {
        &NewPart {
            picture: Some(NewPicture::Sent { ref base64, .. }),
            ..
        } => base64.as_str(),
        NewPart { text, .. } => text,
    };
    parts.iter().map(word).collect()
}

#[test]
fn the_pictures_and_the_texts_of_a_result_keep_their_order() {
    let blocks = [
        text("one"),
        text("two"),
        image("image/png", "AAAA"),
        image("image/jpeg", "BBBB"),
        text("three"),
        json!({"type":"image","source":{"type":"url","url":"https://example.org/a.png"}}),
        json!({"type":"image","source":{"type":"base64","data":7}}),
        json!({"type":"image"}),
        image("", ""),
    ];
    for data in [json!(blocks), Value::Null, json!("something else")] {
        let (_, parts) = tool("mcp__camera__look", json!({}), json!(blocks), data);
        assert_eq!(
            said(&parts),
            ["{}", "one\ntwo", "AAAA", "BBBB", "three", ""]
        );
        assert_eq!(
            parts[2].picture,
            Some(sent("image/png", "AAAA", None, None))
        );
    }
}

#[test]
fn a_file_that_was_read_says_its_name_and_its_own_size_if_that_was_larger() {
    let read = |file: Value| {
        let input = json!({"file_path":"/home/dev/demo/m1.png"});
        let data = json!({"type":"image","file":file});
        let (row, parts) = tool("Read", input, json!([image("image/png", "AAAABBBB")]), data);
        assert_eq!((&*row.label, &*row.note), ("Read m1.png", ""));
        let [
            NewPart {
                picture: Some(NewPicture::Sent { file, original, .. }),
                ..
            },
        ] = &parts[..]
        else {
            panic!("{parts:?}")
        };
        assert_eq!(file.as_deref(), Some("/home/dev/demo/m1.png"));
        *original
    };
    let sides = |a: Value, b: Value| json!({"originalWidth":a,"originalHeight":b,"displayWidth":40,"displayHeight":30});
    let original = |width, height, bytes| {
        Some(Original {
            width,
            height,
            bytes,
        })
    };
    for (file, expected) in [
        (Value::Null, None),
        (
            json!({"originalSize":6,"dimensions":sides(json!(40), json!(30))}),
            None,
        ),
        (
            json!({"originalSize":6,"dimensions":sides(json!(80), json!(60))}),
            original(80, 60, 6),
        ),
        (
            json!({"originalSize":900,"dimensions":sides(json!(40), json!(30))}),
            original(40, 30, 900),
        ),
        (json!({"originalSize":u64::MAX}), original(0, 0, u64::MAX)),
        (
            json!({"originalSize":-5,"dimensions":sides(json!(-1), json!("x"))}),
            None,
        ),
        (
            json!({"dimensions":sides(json!(u64::MAX), json!(1.5))}),
            None,
        ),
        (json!({"dimensions":[1, 2]}), None),
    ] {
        assert_eq!(read(file.clone()), expected, "{file}");
    }
}

#[test]
fn a_command_a_report_and_a_failure_can_have_pictures() {
    let (_, parts) = tool(
        "Bash",
        json!({"command":"cat shot"}),
        json!([image("image/png", "AAAA")]),
        json!({"stdout":"data:image/png;base64,AAAA","stderr":"","isImage":true}),
    );
    assert_eq!(said(&parts), ["cat shot", "AAAA"]);

    // The last part of a subagent is its report.
    let (_, parts) = tool(
        "Agent",
        json!({"prompt":"Look","description":"d"}),
        json!([text("Seen."), image("image/png", "AAAA")]),
        json!({"status":"completed","content":[text("Seen.")]}),
    );
    assert_eq!(said(&parts), ["Look", "AAAA", "Seen."]);

    let mut wire = common::wire();
    feed(wire.as_mut(), call("mcp__camera__look", "t", json!({})));
    let block = json!({"type":"tool_result","tool_use_id":"t","is_error":true,
        "content":[text("Only half of it"), image("image/png", "AAAA")]});
    let mut events = feed(
        wire.as_mut(),
        json!({"type":"user","message":{"content":[block]},"tool_use_result":"Error: Only half of it"}),
    );
    let Some(Event::Item {
        status: Status::Failed,
        parts: Some(parts),
        ..
    }) = events.pop()
    else {
        panic!()
    };
    assert_eq!(said(&parts), ["{}", "Only half of it", "AAAA"]);
}

/// Leaves what a build that knew nothing of pictures saved of a session.
fn older(saved: &mut Value, gone: &mut usize) {
    match saved {
        Value::Object(fields) => {
            let is_call = fields.contains_key("parts");
            for name in ["picture", "file"] {
                if (name == "picture" || is_call) && fields.remove(name).is_some() {
                    *gone += 1;
                }
            }
            fields.values_mut().for_each(|value| older(value, gone));
        }
        Value::Array(all) => all.iter_mut().for_each(|value| older(value, gone)),
        _ => {}
    }
}

#[test]
fn calls_that_began_in_a_build_without_pictures_end_with_theirs() {
    let mut wire = common::wire();
    let path = json!({"file_path":"/home/dev/demo/m1.png"});
    feed(wire.as_mut(), call("Read", "read", path));
    let command = json!({"command":"cat shot"});
    feed(wire.as_mut(), call("Bash", "bash", command));
    let (mut saved, mut gone) = (wire.save().unwrap(), 0);
    older(&mut saved, &mut gone);
    assert_eq!(gone, 3, "the file of both calls, and the picture of a part");
    let mut wire = Claude.restore(saved).unwrap();
    for (id, words) in [("read", vec!["AAAA"]), ("bash", vec!["cat shot", "AAAA"])] {
        let block =
            json!({"type":"tool_result","tool_use_id":id,"content":[image("image/png", "AAAA")]});
        let frame = json!({"type":"user","message":{"content":[block]}});
        let mut events = feed(wire.as_mut(), frame);
        let Some(Event::Item {
            status: Status::Done,
            parts: Some(parts),
            ..
        }) = events.pop()
        else {
            panic!("{id}")
        };
        assert_eq!(said(&parts), words);
        let picture = parts.into_iter().find_map(|part| part.picture);
        assert_eq!(picture, Some(sent("image/png", "AAAA", None, None)));
    }
}
