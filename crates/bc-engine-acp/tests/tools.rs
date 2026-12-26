#![cfg(test)]

mod common;
#[path = "common/talk.rs"]
mod talk;

use bc_engine::{Event, Key, NewPart, NewPicture};
use bc_proto::{Ask, Changed, Content, Format, Status, Tool, ToolKind};
use serde_json::{Value, json};
use talk::Talk;

/// Nothing here was recorded: the frames are what the protocol allows.
mod from_the_protocol {
    use super::*;

    fn shown(events: Vec<Event>) -> (Key, Status, Tool, Vec<NewPart>) {
        let [
            Event::Item {
                key,
                parent: None,
                status,
                content: Content::Tool(tool),
                parts: Some(parts),
            },
        ] = &events[..]
        else {
            panic!("{events:?}")
        };
        (*key, *status, tool.clone(), parts.clone())
    }

    /// A call that is told at once and has ended.
    fn ended(mut call: Value) -> (Status, Tool, Vec<NewPart>) {
        call["sessionUpdate"] = "tool_call".into();
        call["toolCallId"] = "c".into();
        if call["status"].is_null() {
            call["status"] = "completed".into();
        }
        let (_, status, tool, parts) = shown(Talk::turn("gemini").update(call));
        (status, tool, parts)
    }

    fn text(text: &str) -> Value {
        json!({"type":"content","content":{"type":"text","text":text}})
    }

    fn part(format: Format, text: &str) -> NewPart {
        NewPart {
            format,
            text: text.into(),
            total: None,
            file: None,
            picture: None,
        }
    }

    #[test]
    fn a_row_says_what_the_call_does_and_says_it_once() {
        use ToolKind::*;
        let at = |path: &str| json!([{"path":path}]);
        for (call, kind, label, detail) in [
            (
                json!({"kind":"execute","title":"cargo test"}),
                Command,
                "Run",
                "cargo test",
            ),
            (
                json!({"kind":"execute","title":"Running: cargo test","rawInput":{"command":"cargo test"}}),
                Command,
                "Run",
                "cargo test",
            ),
            (
                json!({"kind":"execute","title":"Run the tests","rawInput":{"CommandLine":"cargo test\nls"}}),
                Command,
                "Run the tests",
                "cargo test",
            ),
            (
                json!({"kind":"read","title":"x","locations":at("/home/me/project/src/lib.rs")}),
                Read,
                "Read lib.rs",
                "src",
            ),
            (
                json!({"kind":"read","title":"x","rawInput":{"absolutePath":"/home/me/other/a.rs"}}),
                Read,
                "Read a.rs",
                "~/other",
            ),
            (
                json!({"kind":"read","title":"Look at the page"}),
                Read,
                "Look at the page",
                "",
            ),
            (
                json!({"kind":"delete","title":"x","locations":at("/home/me/project/a.rs")}),
                Edit,
                "Delete a.rs",
                "",
            ),
            (
                json!({"kind":"move","title":"x","locations":at("/home/me/project/a.rs")}),
                Edit,
                "Move a.rs",
                "",
            ),
            (json!({"kind":"edit","title":"patch"}), Edit, "Edit", ""),
            (
                json!({"kind":"search","title":"x","rawInput":{"pattern":"fn main","path":"/home/me/project/src"}}),
                Search,
                "Search",
                "fn main in src",
            ),
            (
                json!({"kind":"search","title":"x","rawInput":{"query":"main","include":"*.rs"}}),
                Search,
                "Search",
                "main in *.rs",
            ),
            (
                json!({"kind":"search","title":"Find 'main'"}),
                Search,
                "Search",
                "Find 'main'",
            ),
            (
                json!({"kind":"fetch","title":"x","rawInput":{"url":"https://example.com/a"}}),
                Fetch,
                "Fetch example.com",
                "https://example.com/a",
            ),
            (
                json!({"kind":"fetch","title":"x","rawInput":{"query":"weather"}}),
                Fetch,
                "Search the web",
                "weather",
            ),
            (
                json!({"kind":"think","title":"Look around","rawInput":{"prompt":"Go","subagent_type":"explore","description":"Look around"}}),
                Agent,
                "Agent: Look around",
                "explore",
            ),
            (
                json!({"kind":"switch_mode","title":"Plan first"}),
                Other,
                "Plan first",
                "",
            ),
            (
                json!({"title":"tracker: list","rawInput":{"query":"open"}}),
                Other,
                "tracker: list",
                "open",
            ),
            (
                json!({"kind":"new","title":"Open open","rawInput":{"query":"open"}}),
                Other,
                "Open open",
                "",
            ),
            (json!({"kind":7,"title":[]}), Other, "Tool", ""),
        ] {
            let (status, tool, _) = ended(call.clone());
            assert_eq!(status, Status::Done);
            assert_eq!(
                (tool.kind, &*tool.label, &*tool.detail, &*tool.note),
                (kind, label, detail, ""),
                "{call}"
            );
        }
    }

    #[test]
    fn an_edit_shows_what_changed_in_each_file() {
        let diff = |path: &str, old: Value, new: &str| json!({"type":"diff","path":path,"oldText":old,"newText":new});
        let (_, tool, parts) = ended(json!({"kind":"edit","title":"x","content":[
            diff("/home/me/project/a.rs", "one\ntwo\n".into(), "one\n2\n"),
            diff("/home/me/project/src/b.rs", "x\n".into(), "x\ny\n"),
            diff("/home/me/project/a.rs", "three\n".into(), "3\n"),
        ]}));
        assert_eq!(tool.label, "Edit 2 files");
        assert_eq!(
            tool.changed,
            Some(Changed {
                added: 3,
                removed: 2
            })
        );
        assert_eq!(
            parts,
            [
                part(Format::Plain, "a.rs"),
                part(
                    Format::Diff,
                    "@@ -1,2 +1,2 @@\n one\n-two\n+2\n@@ -1,1 +1,1 @@\n-three\n+3\n"
                ),
                part(Format::Plain, "src/b.rs"),
                part(Format::Diff, "@@ -1,1 +1,2 @@\n x\n+y\n"),
            ]
        );

        let new = diff("/home/me/project/a.rs", Value::Null, "one\ntwo\n");
        let (_, tool, parts) = ended(json!({"kind":"edit","title":"x","content":[new]}));
        assert_eq!((&*tool.label, &*tool.note), ("Create a.rs", "2 lines"));
        assert_eq!(parts, [part(Format::Source { from: 1 }, "one\ntwo\n")]);

        let same = diff("/home/me/project/a.rs", "one\n".into(), "one\n");
        let (_, tool, parts) =
            ended(json!({"kind":"edit","title":"x","content":[same,text("Nothing to do.")]}));
        assert_eq!(tool.changed, None);
        assert_eq!(parts, [part(Format::Plain, "Nothing to do.")]);
    }

    #[test]
    fn a_failed_call_says_why() {
        for (output, words, note) in [
            (json!({"exit_code":3}), "no such thing", "exit 3"),
            (json!({"metadata":{"exit":3}}), "no such thing", "exit 3"),
            (
                Value::Null,
                "no such thing\nThe command ended with exit code: 3.",
                "exit 3",
            ),
            (
                Value::Null,
                "exit code 99999999999999999999",
                "exit 999999999",
            ),
            (Value::Null, "timed out", "failed"),
        ] {
            let (status, tool, parts) = ended(json!({
                "kind":"execute","title":"true","status":"failed","rawOutput":output,"content":[text(words)]
            }));
            assert_eq!((status, &*tool.note), (Status::Failed, note));
            assert_eq!(
                parts,
                [part(Format::Command, "true"), part(Format::Output, words)]
            );
        }
        // What a command prints is not about the command.
        for printed in ["tests.rs: exit code 3", r#"{"exit_code":1}"#] {
            let (status, tool, _) = ended(json!({
                "kind":"execute","title":"cat log","content":[text(printed)],"rawOutput":printed
            }));
            assert_eq!((status, &*tool.note), (Status::Done, ""));
        }

        let (status, tool, parts) = ended(json!({
            "kind":"edit","title":"x","status":"failed","content":[
                {"type":"diff","path":"/a.rs","oldText":"a","newText":"b"}, text("It changed since.")
            ]
        }));
        assert_eq!((status, &*tool.note), (Status::Failed, "failed"));
        assert_eq!(parts, [part(Format::Plain, "It changed since.")]);
    }

    #[test]
    fn a_plan_is_one_row_that_changes_in_its_place() {
        let mut talk = Talk::turn("gemini");
        let mut plan = |done: usize, steps: usize| {
            let entries: Vec<_> = (0..steps)
                .map(|n| {
                    let status = if n < done { "completed" } else { "pending" };
                    json!({"content":format!("Step\n{n}"),"priority":"low","status":status})
                })
                .collect();
            talk.update(json!({"sessionUpdate":"plan","entries":entries}))
        };
        let (key, status, tool, parts) = shown(plan(1, 2));
        assert_eq!((key, status), (Key(1), Status::Done));
        assert_eq!((&*tool.label, &*tool.note), ("Plan", "1 of 2"));
        let steps = "- [x] Step 0\n- [ ] Step 1";
        assert_eq!(parts, [part(Format::Markdown, steps)]);
        assert_eq!(plan(1, 2), []);
        assert_eq!(plan(0, 0), []);
        let (key, _, tool, _) = shown(plan(3000, 5000));
        assert_eq!((key, &*tool.note), (Key(1), "3000 of 5000"));
        talk.answer(json!({"stopReason":"end_turn"}));
        talk.message(2);
        let plan = json!({"sessionUpdate":"plan","entries":[{"content":"Again"}]});
        assert_eq!(shown(talk.update(plan)).0, Key(2));
    }

    #[test]
    fn a_plan_ends_the_text_before_it() {
        let mut talk = Talk::turn("antigravity");
        let mut say = |update: &str| {
            talk.update(json!({
                "sessionUpdate":update,"content":{"type":"text","text":"x"},"entries":[{"content":"Look"}]
            }))
        };
        assert_eq!(say("agent_message_chunk").len(), 1);
        let events = say("plan");
        assert!(matches!(
            events[..],
            [
                Event::Item {
                    key: Key(1),
                    status: Status::Done,
                    content: Content::Text(_),
                    ..
                },
                Event::Item {
                    key: Key(2),
                    content: Content::Tool(_),
                    ..
                }
            ]
        ));
        assert!(matches!(
            say("agent_message_chunk")[..],
            [Event::Item {
                key: Key(3),
                status: Status::Running,
                ..
            }]
        ));
    }

    #[test]
    fn a_result_is_the_text_of_all_its_blocks() {
        let block = |content: Value| json!({"type":"content","content":content});
        let read = |blocks: &[Value]| {
            let (_, _, parts) = ended(json!({"kind":"read","title":"x","content":blocks}));
            parts
        };
        let file = block(json!({"type":"resource","resource":{"uri":"file:///a","text":"one"}}));
        let link = block(json!({"type":"resource_link","uri":"file:///b","name":"b"}));
        let blocks = [file, link, text("two\n"), text("three")];
        let words = "one\nfile:///b\ntwo\nthree";
        assert_eq!(read(&blocks), [part(Format::Plain, words)]);
    }

    fn picture(picture: NewPicture) -> NewPart {
        NewPart {
            picture: Some(picture),
            ..part(Format::Plain, "")
        }
    }

    #[test]
    fn the_pictures_and_the_texts_of_a_result_keep_their_order() {
        let block = |content: Value| json!({"type":"content","content":content});
        let image = block(
            json!({"type":"image","data":"AAAA","mimeType":"image/png","uri":"file:///home/me/m1.png"}),
        );
        let shot = json!({"uri":"shot://1","blob":"BBBB","mimeType":"image/webp"});
        let shot = block(json!({"type":"resource","resource":shot}));
        let none = block(json!({"type":"image","mimeType":"image/png"}));
        let blocks = [text("one"), text("two"), image, none, shot, text("three")];
        let sent = |base64: &str, kind: &str, file: &str| {
            picture(NewPicture::Sent {
                base64: base64.into(),
                media_type: kind.into(),
                file: Some(file.into()),
                original: None,
            })
        };
        let (png, webp) = (
            sent("AAAA", "image/png", "file:///home/me/m1.png"),
            sent("BBBB", "image/webp", "shot://1"),
        );
        for (kind, format, status) in [
            ("other", Format::Plain, Status::Done),
            ("other", Format::Plain, Status::Failed),
            ("execute", Format::Output, Status::Done),
        ] {
            let word = match status {
                Status::Done => "completed",
                _ => "failed",
            };
            let (is, _, parts) =
                ended(json!({"kind":kind,"title":"look","status":word,"content":blocks}));
            let all = [
                part(format, "one\ntwo"),
                png.clone(),
                webp.clone(),
                part(format, "three"),
            ];
            assert_eq!(is, status);
            assert!(parts.ends_with(&all), "{parts:?}");
        }
    }

    #[test]
    fn a_picture_that_was_read_without_its_bytes_is_the_file_that_the_call_names() {
        let read = |path: &str, status: &str, content: Value| {
            let at = json!([{"path":path}]);
            let (_, tool, parts) = ended(
                json!({"kind":"read","title":"x","locations":at,"status":status,"content":content}),
            );
            let named = parts.into_iter().find_map(|part| part.picture);
            (tool.note, named)
        };
        let done = |path| read(path, "completed", Value::Null);
        for (path, whole) in [
            ("/tmp/m1.png", "/tmp/m1.png"),
            ("shots/M1.JPEG", "/home/me/project/shots/M1.JPEG"),
        ] {
            assert_eq!(
                done(path),
                ("image".into(), Some(NewPicture::Named(whole.into())))
            );
        }
        for path in ["/tmp/m1.svg", "/tmp/png", "/tmp/.png", "/tmp/a.rs"] {
            assert_eq!(done(path).1, None, "{path}");
        }
        assert_eq!(read("/tmp/m1.png", "failed", Value::Null).1, None);
        let bytes = json!([{"type":"content","content":{"type":"image","data":"AAAA"}}]);
        let (_, sent) = read("/tmp/m1.png", "completed", bytes);
        assert!(matches!(sent, Some(NewPicture::Sent { .. })), "{sent:?}");
    }

    #[test]
    fn thousands_of_calls_keep_their_rows_and_end_with_the_turn() {
        const CALLS: u64 = 5000;
        let mut talk = Talk::turn("gemini");
        let id = |n: u64| format!("call-{n}");
        for n in 1..=CALLS {
            let events = talk.update(json!({
                "sessionUpdate":"tool_call","toolCallId":id(n),"title":format!("echo {n}"),"kind":"execute"
            }));
            assert_eq!(shown(events).0, Key(n));
        }
        let end =
            |n| json!({"sessionUpdate":"tool_call_update","toolCallId":id(n),"status":"completed"});
        for n in (2..=CALLS).step_by(2) {
            let (key, status, tool, _) = shown(talk.update(end(n)));
            assert_eq!((key, status), (Key(n), Status::Done));
            assert_eq!(tool.detail, format!("echo {n}"));
            // A late word about it is no other row.
            assert_eq!(talk.update(end(n)), []);
        }
        let events = talk.answer(json!({"stopReason":"end_turn"}));
        let stopped: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Event::Item {
                    key,
                    status: Status::Stopped,
                    ..
                } => Some(key.0),
                _ => None,
            })
            .collect();
        assert_eq!(stopped, (1..=CALLS).step_by(2).collect::<Vec<_>>());
        assert_eq!(events.len(), stopped.len() + 1);
    }

    #[test]
    fn a_late_word_is_no_row_and_a_new_call_may_have_an_old_id() {
        let mut talk = Talk::turn("gemini");
        let word = |kind: &str, status: &str| {
            json!({
                "sessionUpdate":kind,"toolCallId":"c","title":"ls","kind":"execute","status":status
            })
        };
        assert_eq!(talk.update(word("tool_call_update", "in_progress")), []);
        for n in 1..3 {
            assert_eq!(shown(talk.update(word("tool_call", "pending"))).0, Key(n));
            let (key, status, ..) = shown(talk.update(word("tool_call_update", "completed")));
            assert_eq!((key, status), (Key(n), Status::Done));
            assert_eq!(talk.update(word("tool_call_update", "completed")), []);
        }
    }

    #[test]
    fn a_call_that_never_ended_shows_what_it_said_and_no_change() {
        let said = |call: Value| {
            let mut talk = Talk::turn("gemini");
            let mut call = call;
            call["sessionUpdate"] = "tool_call".into();
            call["toolCallId"] = "c".into();
            talk.update(call);
            let mut events = talk.answer(json!({"stopReason":"end_turn"}));
            events.pop();
            let (_, status, tool, parts) = shown(events);
            assert_eq!((status, &*tool.note), (Status::Stopped, ""));
            assert_eq!(tool.changed, None);
            parts
        };
        for (call, output) in [
            (
                json!({"rawInput":{"command":"make"},"content":[text("half of it")]}),
                Some("half of it"),
            ),
            // One tells the command and its purpose there.
            (
                json!({"rawInput":{"command":"make\n"},"content":[text("make")]}),
                None,
            ),
            (
                json!({"title":"make","content":[text("make\n"), text("`make`")]}),
                None,
            ),
            (
                json!({
                    "rawInput":{"command":"make","description":"Build it"},"content":[text("Build it")]
                }),
                None,
            ),
            // Another tells its input before it runs.
            (
                json!({"title":"make","status":"in_progress","content":[text("{\"command\":\"ma")]}),
                None,
            ),
        ] {
            let mut call = call;
            call["kind"] = "execute".into();
            let command = call["rawInput"]["command"].as_str().unwrap_or("make");
            let mut parts = vec![part(Format::Command, command)];
            parts.extend(output.map(|text| part(Format::Output, text)));
            assert_eq!(said(call), parts);
        }
        let diff = json!({"type":"diff","path":"/a.rs","oldText":"a","newText":"b"});
        assert_eq!(said(json!({"kind":"edit","content":[diff]})), []);
    }

    #[test]
    fn a_call_about_several_files_counts_them() {
        let at = |paths: &[&str]| -> Value { paths.iter().map(|p| json!({"path":p})).collect() };
        let two = at(&["/home/me/project/src/a.rs", "/b.rs", "/b.rs"]);
        for (call, label, detail) in [
            (
                json!({"kind":"delete","locations":two}),
                "Delete 2 files",
                "",
            ),
            (json!({"kind":"read","locations":two}), "Read 2 files", ""),
            (json!({"kind":"move","locations":two}), "Move a.rs", "src"),
        ] {
            let (_, tool, _) = ended(call);
            assert_eq!((&*tool.label, &*tool.detail), (label, detail));
        }

        const FILES: usize = 20_000;
        let diffs: Vec<_> = (0..FILES)
            .map(|n| json!({"type":"diff","path":format!("/{n}"),"oldText":"a\n","newText":"b\n"}))
            .collect();
        let call = json!({"toolCallId":"c","kind":"edit","title":"x","content":diffs});
        let events = Talk::turn("gemini").says(json!({
            "id":1,"method":"session/request_permission","params":{
                "toolCall":call,"options":[{"kind":"allow_once","optionId":"a"}]
            }
        }));
        let Event::Asked {
            what: Ask::Approval { title, subject, .. },
            ..
        } = &events[1]
        else {
            panic!("{:?}", events[1])
        };
        assert_eq!(title, "Edit 20000 files");
        assert_eq!(subject.lines().count(), FILES);
        let (_, tool, parts) = ended(call);
        assert_eq!(tool.label, "Edit 20000 files");
        assert_eq!(parts.len(), 2 * FILES);
    }

    #[test]
    fn a_call_is_what_its_input_says() {
        let input = json!({"job":7,"stop":true});
        let (_, tool, parts) =
            ended(json!({"kind":"execute","title":"Stop the job","rawInput":input}));
        assert_eq!((tool.kind, &*tool.label), (ToolKind::Other, "Stop the job"));
        assert_eq!(
            parts,
            [part(Format::Plain, "{\n  \"job\": 7,\n  \"stop\": true\n}")]
        );

        let diff = json!({"type":"diff","path":"/a.rs","oldText":"a\n","newText":"b\n"});
        for kind in [json!("other"), Value::Null] {
            let (_, tool, parts) = ended(json!({"kind":kind,"title":"patch","content":[diff]}));
            assert_eq!((tool.kind, &*tool.label), (ToolKind::Edit, "Edit a.rs"));
            assert_eq!(parts[0].format, Format::Diff);
        }

        for (input, shown) in [
            (json!("a patch\nof two lines"), "a patch\nof two lines"),
            (json!([1]), "[\n  1\n]"),
        ] {
            let (_, _, parts) = ended(json!({"title":"apply","rawInput":input}));
            assert_eq!(parts, [part(Format::Plain, shown)]);
        }
        for nothing in [Value::Null, json!({}), json!("")] {
            let (_, _, parts) = ended(json!({"title":"apply","rawInput":nothing}));
            assert_eq!(parts, []);
        }
    }

    #[test]
    fn a_very_large_result_arrives_whole() {
        let output = "a line of the output\n".repeat(200_000);
        let (_, _, parts) =
            ended(json!({"kind":"execute","title":"cat log","content":[text(&output)]}));
        assert_eq!(parts[1].text.len(), output.len());

        let old: String = (0..60_000).map(|n| format!("line {n}\n")).collect();
        let new = old.replace("line 30000\n", "another line\n");
        let (_, tool, parts) = ended(json!({"kind":"edit","title":"x","content":[
            {"type":"diff","path":"/a.txt","oldText":old,"newText":new}
        ]}));
        assert_eq!(
            tool.changed,
            Some(Changed {
                added: 1,
                removed: 1
            })
        );
        assert!(parts[0].text.starts_with("@@ -29998,7 +29998,7 @@\n"));
    }

    #[test]
    fn a_running_call_is_shown_again_only_when_its_row_changes() {
        let mut talk = Talk::turn("gemini");
        let call = |more: Value| {
            let mut call = json!({"sessionUpdate":"tool_call_update","toolCallId":"c"});
            for (key, value) in more.as_object().unwrap() {
                call[key] = value.clone();
            }
            call
        };
        assert_eq!(
            talk.update(call(
                json!({"sessionUpdate":"tool_call","title":"cat log","kind":"execute"})
            ))
            .len(),
            1
        );
        for n in 0..1000 {
            let output = json!({"status":"in_progress","content":[text(&format!("line {n}"))]});
            assert_eq!(talk.update(call(output)), []);
        }
        let purpose = json!({"rawInput":{"command":"cat log","description":"Read the log"}});
        assert_eq!(shown(talk.update(call(purpose))).2.label, "Read the log");
        let (key, _, _, parts) = shown(talk.update(call(json!({"status":"completed"}))));
        assert_eq!(key, Key(1));
        assert_eq!(parts[1], part(Format::Output, "line 999"));
    }
}
