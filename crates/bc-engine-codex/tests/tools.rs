#![cfg(test)]

mod common;

use bc_engine::{Cx, Event, NewPart, NewPicture};
use bc_proto::{Changed, Content, Format, Status, Tool, ToolKind};
use serde_json::{Value, json};
use std::path::Path;

/// The row and the parts of one finished item.
fn show(item: Value) -> (Status, Tool, Vec<NewPart>) {
    let mut wire = common::opened(common::spec(Path::new("/home/me")));
    let mut item = item;
    item["id"] = "x".into();
    let mut cx = Cx::default();
    for method in ["item/started", "item/completed"] {
        let line = json!({"method":method,"params":{"threadId":"main","item":item}});
        wire.line(&serde_json::to_vec(&line).unwrap(), &mut cx);
    }
    assert!(cx.lines.is_empty());
    let Some(Event::Item {
        status,
        content: Content::Tool(tool),
        parts: Some(parts),
        ..
    }) = cx
        .events
        .into_iter()
        .rfind(|event| matches!(event, Event::Item { .. }))
    else {
        panic!("no row")
    };
    (status, tool, parts)
}

fn command(command: &str, action: Value, output: &str, code: i64) -> (Status, Tool, Vec<NewPart>) {
    show(json!({
        "type":"commandExecution","command":command,"commandActions":[action],
        "status":if code == 0 {"completed"} else {"failed"},"aggregatedOutput":output,"exitCode":code
    }))
}

fn texts(parts: &[NewPart]) -> Vec<(Format, &str)> {
    parts.iter().map(|p| (p.format, &*p.text)).collect()
}

#[test]
fn a_command_is_shown_as_the_agent_wrote_it() {
    let unknown = json!({"type":"unknown"});
    for (command_line, script) in [
        (r"/usr/bin/zsh -lc 'ls -la'", "ls -la"),
        (r#"/bin/bash -lc "echo 'a' && b""#, "echo 'a' && b"),
        (r"/bin/sh -c x", "x"),
        (r"bash -lc 'not closed", "bash -lc 'not closed"),
        ("python3 -c 'print(1)'", "python3 -c 'print(1)'"),
        ("", ""),
    ] {
        let (_, tool, parts) = command(command_line, unknown.clone(), "", 0);
        assert_eq!((&*tool.label, &*tool.detail), ("Run", script));
        let command = parts.iter().find(|p| p.format == Format::Command);
        assert_eq!(command.map_or("", |p| &*p.text), script);
    }
    let (_, tool, parts) = command("bash -lc '\n\nfirst\nsecond'", unknown.clone(), "", 0);
    assert_eq!(tool.detail, "first");
    assert_eq!(parts[0].text, "\n\nfirst\nsecond");
    let colours = "\u{1b}[31mred\u{1b}[0m\r\n10%\r100%\n";
    let (_, _, parts) = command("bash -lc x", unknown, colours, 0);
    assert_eq!(parts[1].text, "red\n100%\n");
}

#[test]
fn reading_a_file_shows_its_lines_and_anything_else_the_command() {
    let read = json!({"type":"read","name":"a.rs","path":"/home/me/demo/src/a.rs"});
    for (line, note, from) in [
        ("cat src/a.rs", "2 lines", Some(1)),
        ("head src/a.rs", "lines 1-2", Some(1)),
        ("head -n 2 src/a.rs", "lines 1-2", Some(1)),
        ("sed -n 40,41p src/a.rs", "lines 40-41", Some(40)),
        ("sed -n 40p src/a.rs", "lines 40-41", Some(40)),
        ("sed -n '/x/p' src/a.rs", "", None),
        ("sed -n 4294967296p src/a.rs", "", None),
        ("sed -n 1,2p src/a.rs | rev", "", None),
        ("tail -n 2 src/a.rs", "", None),
        ("cat -n src/a.rs", "", None),
    ] {
        let line = format!("bash -lc \"{line}\"");
        let (_, tool, parts) = command(&line, read.clone(), "a\nb\n", 0);
        assert_eq!(tool.kind, ToolKind::Read);
        assert_eq!((&*tool.label, &*tool.detail), ("Read a.rs", "src"));
        assert_eq!(tool.note, note, "{line}");
        let last = parts.last().unwrap();
        let format = from.map_or(Format::Output, |from| Format::Source { from });
        assert_eq!((last.format, &*last.text), (format, "a\nb\n"), "{line}");
    }
    let (status, tool, parts) = command("bash -lc 'cat src/a.rs'", read.clone(), "cat: no", 1);
    assert_eq!((status, &*tool.note), (Status::Failed, "exit 1"));
    assert_eq!(
        texts(&parts),
        [
            (Format::Command, "cat src/a.rs"),
            (Format::Output, "cat: no")
        ]
    );
    let (_, tool, parts) = command("bash -lc 'cat src/a.rs'", read, "", 0);
    assert_eq!((&*tool.note, parts.len()), ("0 lines", 0));
}

#[test]
fn searches_and_lists_say_what_and_where() {
    let search = json!({"type":"search","query":"needle","path":"/home/me/demo"});
    let (status, tool, _) = command("bash -lc 'rg needle'", search.clone(), "", 1);
    assert_eq!((status, tool.kind), (Status::Done, ToolKind::Search));
    assert_eq!(
        (&*tool.label, &*tool.detail, &*tool.note),
        ("Search", "needle", "no matches found")
    );
    let (status, tool, _) = command("bash -lc 'rg needle'", search, "rg: bad", 2);
    assert_eq!((status, &*tool.note), (Status::Failed, "exit 2"));
    let list = json!({"type":"listFiles","path":"/home/me/other"});
    let (_, tool, _) = command("bash -lc 'ls ../other'", list, "a", 0);
    assert_eq!((&*tool.label, &*tool.detail), ("List files", "~/other"));
    let nothing = json!({"type":"search","query":null,"path":null});
    let (_, tool, _) = command("bash -lc 'rg --files'", nothing, "a", 0);
    assert_eq!((&*tool.label, &*tool.detail), ("Run", "rg --files"));
}

fn change(path: &str, kind: Value, diff: &str) -> Value {
    json!({"path":path,"kind":kind,"diff":diff})
}

#[test]
fn unrecorded_edits_of_all_kinds_and_places() {
    let edit =
        |changes: Value| show(json!({"type":"fileChange","status":"completed","changes":changes}));
    let update = json!({"type":"update","move_path":null});
    let (_, tool, parts) = edit(json!([change(
        "/home/me/demo/a.rs",
        update.clone(),
        "@@ -1 +1,2 @@\n-a\n+b\n+-c\n\\ No newline at end of file\n"
    )]));
    let changed = |added, removed| Some(Changed { added, removed });
    assert_eq!(tool.changed, changed(2, 1));
    assert_eq!(parts.len(), 1);

    // The words that Codex adds for a move also fit in a file.
    let moved = json!({"type":"update","move_path":"/home/me/b.rs"});
    let diff = "@@ -1 +1 @@\n-x\n+\n\nMoved to: y\n\nMoved to: /home/me/b.rs";
    let (_, tool, parts) = edit(json!([change("/etc/a.rs", moved.clone(), diff)]));
    assert_eq!((&*tool.label, &*tool.detail), ("Move a.rs", "to ~/b.rs"));
    assert!(parts[0].text.ends_with("Moved to: y"));
    let (_, _, parts) = edit(json!([change("/etc/a.rs", update.clone(), diff)]));
    assert!(parts[0].text.ends_with("/home/me/b.rs"));

    let (_, tool, parts) = edit(json!([
        change("/etc/a.rs", moved, "@@ -1 +1 @@\n-x\n+y\n"),
        change("/home/me/demo/empty", json!({"type":"add"}), ""),
    ]));
    assert_eq!(tool.label, "Edit 2 files");
    assert_eq!(tool.detail, "/etc/a.rs to ~/b.rs, empty");
    assert_eq!(parts[1].text, "empty (new)\n@@ -0,0 +1,0 @@\n");

    for state in ["failed", "declined"] {
        let (status, tool, _) = show(json!({
            "type":"fileChange","status":state,"changes":[change("/a", update.clone(), "")]
        }));
        let note = if state == "failed" { state } else { "denied" };
        assert_eq!((status, &*tool.note), (Status::Failed, note));
    }
    let (_, tool, _) = edit(json!([]));
    assert_eq!(tool.label, "Edit 0 files");
}

#[test]
fn unrecorded_calls_keep_strange_input_out() {
    let data = "A".repeat(100_000);
    let (_, tool, parts) = show(json!({
        "type":"mcpToolCall","server":"shots","tool":"look","status":"completed",
        "arguments":{"image":{"type":"base64","data":data},"url":format!("data:image/png;base64,{data}"),"text":"a\nb","page":"home"},
        "result":{"content":[{"type":"image","data":data},{"type":"text","text":"Seen"}],"structuredContent":null}
    }));
    assert_eq!(
        (&*tool.name, &*tool.label),
        ("mcp__shots__look", "shots: look")
    );
    assert_eq!(tool.detail, "home");
    assert!(parts.iter().all(|p| p.text.len() < 1000), "{parts:?}");
    assert_eq!(parts[1].picture, Some(sent(&data, "", None)));
    assert_eq!(parts[2].text, "Seen");
    let (_, _, parts) = show(json!({
        "type":"mcpToolCall","server":"s","tool":"t","status":"completed","arguments":null,
        "result":{"content":[],"structuredContent":{"count":2}}
    }));
    assert_eq!(texts(&parts), [(Format::Plain, "{\n  \"count\": 2\n}")]);
    let (status, tool, parts) = show(json!({
        "type":"mcpToolCall","server":"s","tool":"t","status":"failed","error":{"message":"Gone"}
    }));
    assert_eq!((status, &*tool.note), (Status::Failed, "failed"));
    assert_eq!(parts[0].text, "Gone");
}

#[test]
fn unrecorded_items_of_any_kind_get_a_row() {
    let (_, tool, parts) = show(json!({
        "type":"dynamicToolCall","tool":"lookup","namespace":null,"arguments":{"a":1},"status":"completed",
        "startedAtMs":5
    }));
    assert_eq!((&*tool.name, &*tool.label), ("dynamicToolCall", "lookup"));
    assert_eq!(
        parts[0].text,
        "{\n  \"tool\": \"lookup\",\n  \"arguments\": {\n    \"a\": 1\n  }\n}"
    );
    let (_, tool, _) = show(json!({"type":"enteredReviewMode","review":"x"}));
    assert_eq!(tool.label, "enteredReviewMode");
    let (_, tool, parts) = show(json!({
        "type":"imageGeneration","status":"completed","revisedPrompt":"A cat","result":"AAAA","savedPath":"/tmp/a.png"
    }));
    assert_eq!((&*tool.label, &*tool.detail), ("Make a picture", "A cat"));
    assert_eq!(parts[0].picture, Some(sent("AAAA", "", Some("/tmp/a.png"))));
    assert_eq!(parts[1].text, "/tmp/a.png");
}

fn sent(base64: &str, media_type: &str, file: Option<&str>) -> NewPicture {
    NewPicture::Sent {
        base64: base64.into(),
        media_type: media_type.into(),
        file: file.map(str::to_owned),
        original: None,
    }
}

#[test]
fn unrecorded_pictures_come_as_bytes_or_as_the_name_of_a_file() {
    let image = |data: &str| json!({"type":"image","data":data,"mimeType":"image/png"});
    let text = |text: &str| json!({"type":"text","text":text});
    let (_, _, parts) = show(json!({
        "type":"mcpToolCall","server":"shots","tool":"look","status":"completed","arguments":null,
        "result":{"content":[text("a"), image("AAAA"), text("b"), image("BBBB"), {"type":"image"}]}
    }));
    let pictures: Vec<_> = parts.iter().map(|p| p.picture.clone()).collect();
    let png = |data| Some(sent(data, "image/png", None));
    assert_eq!(pictures, [None, png("AAAA"), None, png("BBBB")]);
    assert_eq!((&*parts[0].text, &*parts[2].text), ("a", "b"));

    let named = |path: &str| Some(NewPicture::Named(path.into()));
    let look = |item: Value| {
        let (_, _, parts) = show(item);
        parts.into_iter().find_map(|part| part.picture)
    };
    for (path, picture) in [
        ("/tmp/m1.png", named("/tmp/m1.png")),
        ("shots/m1.png", named("/home/me/demo/shots/m1.png")),
        ("", None),
    ] {
        assert_eq!(look(json!({"type":"imageView","path":path})), picture);
    }
    let made = |result: Value, file: Value| {
        look(
            json!({"type":"imageGeneration","status":"completed","result":result,"savedPath":file}),
        )
    };
    assert_eq!(
        made(json!("AAAA"), Value::Null),
        Some(sent("AAAA", "", None))
    );
    assert_eq!(made(json!(""), json!("/tmp/a.png")), named("/tmp/a.png"));
    assert_eq!(made(Value::Null, Value::Null), None);
}

#[test]
fn long_words_are_cut_only_in_the_row() {
    let long = "é".repeat(5000);
    let line = format!("bash -lc 'echo {long}'");
    let (_, tool, parts) = command(&line, json!({"type":"unknown"}), &long, 0);
    assert!(tool.detail.chars().count() < 300 && tool.detail.ends_with('…'));
    assert_eq!(parts[0].text, format!("echo {long}"));
    assert_eq!(parts[1].text, long);
}
