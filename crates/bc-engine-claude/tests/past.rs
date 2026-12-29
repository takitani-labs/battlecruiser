//! Session files written by hand. What `claude --resume` made of files like these is what is expected here.

#![cfg(test)]

use bc_engine::{Engine, Event};
use bc_engine_claude::Claude;
use bc_proto::{Content, Failure, Millis, Notice, Outcome, Status};
use serde_json::{Value, json};
use std::{fs, io};

#[path = "past/list.rs"]
mod list;

const ID: &str = "00000000-0000-4000-8000-000000000001";

#[derive(Default)]
struct Rows(Vec<Value>);

impl Rows {
    fn row(&mut self, id: &str, parent: &str, rest: Value) -> &mut Self {
        let minute = self.0.len() / 60;
        let second = self.0.len() % 60;
        let mut row = json!({
            "uuid": id,
            "parentUuid": if parent.is_empty() { None } else { Some(parent) },
            "timestamp": format!("2026-12-01T10:{minute:02}:{second:02}.000Z"),
            "cwd": "/home/dev/demo",
            "entrypoint": "cli",
        });
        for (key, value) in rest.as_object().unwrap() {
            row[key] = value.clone();
        }
        self.0.push(row);
        self
    }

    fn user(&mut self, id: &str, parent: &str, content: impl Into<Value>) -> &mut Self {
        let content = content.into();
        self.row(
            id,
            parent,
            json!({"type": "user", "message": {"role": "user", "content": content}}),
        )
    }

    fn block(&mut self, id: &str, parent: &str, message: &str, block: Value) -> &mut Self {
        let stop = if block["type"] == "tool_use" {
            "tool_use"
        } else {
            "end_turn"
        };
        self.row(
            id,
            parent,
            json!({"type": "assistant", "message": {"id": message, "content": [block], "stop_reason": stop}}),
        )
    }

    fn agent(&mut self, id: &str, parent: &str, text: &str) -> &mut Self {
        self.block(id, parent, id, json!({"type": "text", "text": text}))
    }

    fn call(&mut self, id: &str, parent: &str, message: &str) -> &mut Self {
        let input = json!({"command": id});
        self.block(
            id,
            parent,
            message,
            json!({"type": "tool_use", "id": id, "name": "Bash", "input": input}),
        )
    }

    fn result(&mut self, id: &str, parent: &str, call: &str) -> &mut Self {
        let content = format!("from {call}");
        self.row(
            id,
            parent,
            json!({
                "type": "user",
                "message": {"content": [{"type": "tool_result", "tool_use_id": call, "content": content}]},
                "toolUseResult": content,
            }),
        )
    }

    fn boundary(&mut self, id: &str, logical: &str, tail: &str) -> &mut Self {
        self.row(
            id,
            "",
            json!({
                "type": "system",
                "subtype": "compact_boundary",
                "logicalParentUuid": logical,
                "compactMetadata": {
                    "trigger": "auto", "preTokens": 9, "postTokens": 1,
                    "preservedSegment": {"tailUuid": tail},
                },
            }),
        );
        self.row(
            &format!("{id}-summary"),
            id,
            json!({"type": "user", "isCompactSummary": true, "message": {"content": "what happened"}}),
        )
    }

    fn line(&mut self, line: Value) -> &mut Self {
        self.0.push(line);
        self
    }

    fn leaf(&mut self, id: impl Into<Value>) -> &mut Self {
        let id = id.into();
        self.line(json!({"type": "last-prompt", "lastPrompt": "x", "leafUuid": id}))
    }

    fn rewind(&mut self, id: impl Into<Value>) -> &mut Self {
        let id = id.into();
        self.line(json!({"type": "last-prompt", "leafUuid": id, "explicit": true}))
    }

    fn bytes(&self) -> Vec<u8> {
        let lines: Vec<_> = self.0.iter().map(Value::to_string).collect();
        lines.join("\n").into_bytes()
    }

    fn told(&self) -> Vec<(Millis, Event)> {
        told(&self.bytes())
    }

    /// Everything said, in one line.
    fn said(&self) -> String {
        said(&self.told())
    }
}

fn told(file: &[u8]) -> Vec<(Millis, Event)> {
    let person = tempfile::tempdir().unwrap();
    let folder = person.path().join(".claude/projects/-home-dev-demo");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(format!("{ID}.jsonl")), file).unwrap();
    let homes = [person.path().join(".claude")];
    let told = Claude.tell(&homes, &[], ID, None).unwrap();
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
        assert!(text.contains("before your first message"), "{text}");
    }
    told
}

fn said(events: &[(Millis, Event)]) -> String {
    let mut said = vec![];
    for (_, event) in events {
        said.push(match event {
            Event::Item {
                status, content, ..
            } if *status != Status::Running => match content {
                Content::User(prompt) => format!("> {}", prompt.text),
                Content::Text(text) | Content::Thinking(text) => text.clone(),
                Content::Tool(tool) => format!("[{}]", tool.detail),
                Content::Notice(Notice::Said { text, .. }) => format!("({text})"),
                Content::Notice(_) => "(compacted)".into(),
            },
            Event::TurnEnded(Outcome::Completed) => ".".into(),
            Event::TurnEnded(Outcome::Stopped) => "!".into(),
            Event::TurnEnded(Outcome::Failed(Failure::Agent { message })) => format!("? {message}"),
            _ => continue,
        });
    }
    said.join(" ")
}

fn two_lines() -> Rows {
    let mut rows = Rows::default();
    rows.user("u1", "", "one").agent("a1", "u1", "ONE");
    rows.user("u2", "a1", "two").agent("a2", "u2", "TWO");
    rows.user("u3", "a1", "three").agent("a3", "u3", "THREE");
    rows
}

const TWO: &str = "> one ONE . > two TWO .";
const THREE: &str = "> one ONE . > three THREE .";

#[test]
fn of_two_lines_the_one_goes_on_that_was_written_last() {
    assert_eq!(two_lines().said(), THREE);
    // Not the one with the latest time.
    let mut rows = two_lines();
    rows.0[3]["timestamp"] = json!("2027-12-01T10:00:00.000Z");
    assert_eq!(rows.said(), THREE);
    // What a subagent wrote is no part of either.
    let side =
        json!({"type": "assistant", "isSidechain": true, "message": {"id": "s", "content": []}});
    rows.row("side", "a2", side);
    assert_eq!(rows.said(), THREE);
}

#[test]
fn the_line_that_claude_code_names_goes_on_unless_the_last_one_goes_on_from_there() {
    assert_eq!(two_lines().leaf("a2").said(), TWO);
    assert_eq!(two_lines().leaf("a3").leaf("a2").said(), TWO);
    assert_eq!(two_lines().leaf("u2").said(), "> one ONE . > two !");
    // The last line goes on from it, or there is no such row.
    for id in [json!("u1"), json!("a1"), json!("gone"), Value::Null] {
        assert_eq!(two_lines().leaf(id.clone()).said(), THREE, "{id}");
    }
}

#[test]
fn what_was_written_after_the_name_of_a_line_is_not_lost() {
    // Claude Code names a result while other calls of the message still run, and was killed later.
    let calls = || {
        let mut rows = Rows::default();
        rows.user("u1", "", "go");
        rows.call("c1", "u1", "m").call("c2", "c1", "m");
        rows
    };
    let mut rows = calls();
    rows.result("r1", "c1", "c1").leaf("r1");
    assert_eq!(rows.said(), "> go [c1] [c2] !");
    rows.result("r2", "c2", "c2");
    assert_eq!(rows.said(), "> go [c1] [c2] !");
    rows.agent("a1", "r2", "both are done");
    assert_eq!(rows.said(), "> go [c1] [c2] both are done .");

    // The last row can hang behind the call that was named.
    let mut rows = calls();
    rows.leaf("c2").result("r1", "c1", "c1");
    rows.agent("a1", "r1", "one is done");
    assert_eq!(rows.said(), "> go [c1] one is done [c2] .");
}

#[test]
fn a_message_that_was_kept_and_goes_on_is_not_where_the_session_goes_on() {
    let mut rows = Rows::default();
    rows.user("u1", "", "one").agent("a1", "u1", "ONE");
    rows.boundary("b1", "a1", "a1");
    rows.user("u2", "a1", "two").agent("a2", "u2", "TWO");
    rows.user("u3", "a2", "three").leaf("u2");
    rows.user("u4", "a1", "four");
    assert_eq!(rows.said(), "> one ONE . (compacted) > four !");
    rows.leaf("u3");
    let three = "> one ONE . (compacted) > two TWO . > three !";
    assert_eq!(rows.said(), three);
}

#[test]
fn a_person_who_went_back_goes_on_from_there_until_something_new_is_written() {
    assert_eq!(two_lines().rewind("a1").said(), "> one ONE .");
    // The same place again, or none, does not undo it.
    for id in [json!("a1"), Value::Null] {
        assert_eq!(two_lines().rewind("a1").leaf(id).said(), "> one ONE .");
    }
    assert_eq!(two_lines().rewind("gone").said(), THREE);
    let two = "> one ONE . > two !";
    assert_eq!(two_lines().rewind("a1").leaf("u2").said(), two);
    assert_eq!(two_lines().rewind("a1").leaf("a3").said(), THREE);
    assert_eq!(two_lines().rewind("a1").leaf("a2").said(), TWO);
    assert_eq!(two_lines().rewind(Value::Null).said(), "");
    let mut rows = two_lines();
    rows.rewind("a1").user("u4", "a1", "four");
    assert_eq!(rows.said(), "> one ONE . > four !");
}

#[test]
fn a_row_whose_parent_is_gone_begins_the_conversation_and_a_circle_ends_it() {
    let mut rows = Rows::default();
    rows.user("u1", "gone", "one").agent("a1", "u1", "ONE");
    assert_eq!(rows.said(), "> one ONE .");
    rows.0[0]["parentUuid"] = json!("a1");
    assert_eq!(rows.said(), "> one ONE .");
    rows.0[0]["parentUuid"] = json!("u1");
    assert_eq!(rows.said(), "> one ONE .");
}

#[test]
fn of_two_rows_with_one_id_the_later_counts() {
    let mut rows = Rows::default();
    rows.user("u1", "", "one").user("u1", "", "better");
    rows.agent("a1", "u1", "ONE").agent("a1", "u1", "TWO");
    assert_eq!(rows.said(), "> better TWO .");
}

#[test]
fn rows_of_other_kinds_link_the_conversation_and_say_nothing() {
    let mut rows = Rows::default();
    rows.user("u1", "", "one");
    rows.row("p1", "u1", json!({"type": "progress", "data": {}}));
    rows.row("n1", "p1", json!({"type": "of next year"}));
    rows.row(
        "s1",
        "n1",
        json!({"type": "system", "subtype": "new", "content": "no"}),
    );
    rows.agent("a1", "s1", "ONE");
    assert_eq!(rows.said(), "> one ONE .");
}

#[test]
fn calls_at_once_all_belong_to_the_conversation_with_their_results() {
    let mut rows = Rows::default();
    rows.user("u1", "", "go");
    rows.call("c1", "u1", "m1").call("c2", "c1", "m1");
    rows.call("c3", "c2", "m1");
    rows.result("r1", "c1", "c1").result("r3", "c3", "c3");
    rows.result("r2", "c2", "c2").agent("a1", "r2", "done");
    // An attempt that hangs beside them is another line.
    rows.0.insert(5, {
        let mut other = Rows::default();
        other.user("x", "c1", "no");
        other.0.remove(0)
    });
    assert_eq!(rows.said(), "> go [c1] [c3] [c2] done .");
}

#[test]
fn the_conversation_goes_back_through_every_compaction() {
    // The row before is not always the one that it names.
    for logical in ["a1", "gone", "a2"] {
        let mut rows = Rows::default();
        rows.user("u1", "", "one").agent("a1", "u1", "ONE");
        rows.boundary("b1", logical, "")
            .user("u2", "b1-summary", "two");
        rows.agent("a2", "u2", "TWO").boundary("b2", "a2", "");
        rows.user("u3", "b2-summary", "three");
        let all = "> one ONE . (compacted) > two TWO . (compacted) > three !";
        assert_eq!(rows.said(), all, "{logical}");
    }
}

#[test]
fn a_compaction_stands_where_it_happened_when_messages_were_kept() {
    // The next message hangs behind the last one that was kept, so that the compaction is on no line.
    let mut rows = Rows::default();
    rows.user("u1", "", "one").agent("a1", "u1", "ONE");
    rows.boundary("b1", "a1", "a1").user("u2", "a1", "two");
    assert_eq!(rows.said(), "> one ONE . (compacted) > two !");

    // Those that were kept can be written after it.
    let mut rows = Rows::default();
    rows.boundary("b1", "gone", "a1");
    rows.user("u1", "b1-summary", "one")
        .agent("a1", "u1", "ONE");
    rows.user("u2", "a1", "two");
    rows.0[2]["timestamp"] = json!("2026-12-01T09:00:00.000Z");
    rows.0[3]["timestamp"] = json!("2026-12-01T09:00:01.000Z");
    let all = format!("{ELSEWHERE} > one ONE . (compacted) > two !");
    assert_eq!(rows.said(), all);
}

const ELSEWHERE: &str =
    "(This conversation began in another session. What was said there is not shown here.)";

#[test]
fn a_session_that_begins_at_a_compaction_says_that_there_was_more() {
    let mut rows = Rows::default();
    rows.boundary("b1", "gone", "");
    rows.user("u1", "b1-summary", "one")
        .agent("a1", "u1", "ONE");
    // Only the first compaction is where it began.
    rows.boundary("b2", "a1", "");
    let all = format!("{ELSEWHERE} (compacted) > one ONE . (compacted)");
    assert_eq!(rows.said(), all);
}

#[test]
fn a_name_from_before_the_compaction_says_nothing_about_what_came_after() {
    let mut rows = two_lines();
    rows.leaf("a2").boundary("b1", "a3", "");
    rows.user("u4", "b1-summary", "four");
    assert_eq!(rows.said(), format!("{THREE} (compacted) > four !"));
    rows.leaf("a2");
    assert_eq!(rows.said(), TWO);
}

#[test]
fn a_message_holds_the_words_that_the_person_typed() {
    let reminder = "<system-reminder>\nnot the person\n</system-reminder>";
    for (content, words) in [
        (json!("  as it is\n\n<b> "), "  as it is\n\n<b> "),
        (json!(format!("{reminder}\nafter")), "\nafter"),
        (json!(format!("before\n{reminder}")), "before\n"),
        (
            json!("what does <system-reminder> mean"),
            "what does <system-reminder> mean",
        ),
        (
            json!([{"type": "text", "text": reminder}, {"type": "text", "text": "mine"}]),
            "mine",
        ),
        (
            json!("see \n<pasted_content id=\"a1\">\n<p>x</p>\n</pasted_content id=\"a1\">\n and"),
            "see \n<p>x</p>\n and",
        ),
        (
            json!(
                "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args>opus</command-args>"
            ),
            "/model opus",
        ),
        (
            json!(
                "<command-message>review</command-message>\n<command-name>/review</command-name>"
            ),
            "/review",
        ),
        (json!("<bash-input>ls</bash-input>"), "! ls"),
    ] {
        let mut rows = Rows::default();
        rows.user("u1", "", content.clone()).agent("a1", "u1", "");
        let told = rows.told();
        let words = Content::User(words.to_owned().into());
        let found = told.iter().filter_map(|(_, event)| match event {
            Event::Item { content, .. } => Some(content),
            _ => None,
        });
        assert_eq!(found.collect::<Vec<_>>(), [&words], "{content}");
    }
    for nothing in [
        json!(reminder),
        json!("<local-command-caveat>x</local-command-caveat>"),
        json!(" "),
        json!([]),
        json!(4),
    ] {
        let mut rows = Rows::default();
        rows.user("u1", "", nothing.clone()).agent("a1", "u1", "x");
        assert_eq!(rows.said(), "x .", "{nothing}");
    }
}

#[test]
fn a_long_message_of_nothing_but_marks_is_read_at_once() {
    for mark in [
        "<pasted_content id=\"",
        "<system-reminder>",
        "</system-reminder>\n",
    ] {
        let many = mark.repeat(1 << 19);
        let mut rows = Rows::default();
        rows.user("u1", "", many.as_str());
        assert!(rows.said() == format!("> {many} !"), "{mark}");
    }
    let added = "\n<ide_selection></ide_selection>".repeat(1 << 18);
    let mut rows = Rows::default();
    rows.user("u1", "", format!("<system-reminder>{added}"));
    assert_eq!(rows.said(), "> <system-reminder>\n !");
}

#[test]
fn a_file_that_gets_shorter_while_it_is_read_is_an_error_and_not_the_end() {
    let mut rows = Rows::default();
    rows.user("u1", "", "one").agent("a1", "u1", "ONE");
    let person = tempfile::tempdir().unwrap();
    let folder = person.path().join(".claude/projects/-home-dev-demo");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{ID}.jsonl"));
    fs::write(&path, rows.bytes()).unwrap();
    let homes = [person.path().join(".claude")];
    let (_, told) = Claude.tell(&homes, &[], ID, None).unwrap().unwrap();
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_len(rows.bytes().len() as u64 - 1).unwrap();
    let bc_engine::Telling::File(told) = told else {
        panic!()
    };
    let told: Vec<_> = told.collect();
    let (error, before) = told.split_last().unwrap();
    assert_eq!(
        error.as_ref().unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
    let before = before.iter().map(|told| told.as_ref().unwrap().clone());
    assert_eq!(said(&before.collect::<Vec<_>>()), "> one");
}

#[test]
fn a_command_prints_its_notice_and_ends_its_turn() {
    let mut rows = Rows::default();
    rows.user("u1", "", "<command-name>/cost</command-name>");
    rows.user(
        "o1",
        "u1",
        "<local-command-stdout>\u{1b}[1m$1\u{1b}[22m</local-command-stdout>",
    );
    rows.user("u2", "o1", "<bash-input>ls</bash-input>");
    rows.user(
        "o2",
        "u2",
        "<bash-stdout>a &amp; b</bash-stdout><bash-stderr>no</bash-stderr>",
    );
    rows.user("u3", "o2", "<command-name>/clear</command-name>");
    rows.user("u4", "u3", "go");
    let all = "> /cost ($1) . > ! ls (a & b\nno) . > /clear . > go !";
    assert_eq!(rows.said(), all);
}

#[test]
fn an_answer_that_claude_code_made_up_is_not_told() {
    let mut rows = Rows::default();
    let words = "No response requested.";
    rows.user("u1", "", "one").agent("a1", "u1", words);
    assert_eq!(rows.said(), format!("> one {words} ."));
    rows.0[1]["message"]["model"] = json!("<synthetic>");
    assert_eq!(rows.said(), "> one !");
}

#[test]
fn a_turn_ends_the_way_it_ended() {
    let mut rows = Rows::default();
    // Never answered, stopped by the person, ended by an error, ended by Claude Code, and cut off.
    rows.user("u1", "", "one");
    rows.user("u2", "u1", "two").agent("a2", "u2", "half");
    rows.user("i2", "a2", "[Request interrupted by user]");
    rows.user("u3", "i2", "three");
    let error = json!([{"type": "text", "text": "API Error: no"}]);
    rows.row("e3", "u3", json!({"type": "assistant", "isApiErrorMessage": true, "message": {"model": "<synthetic>", "content": error}}));
    rows.user("u4", "e3", "four").agent("a4", "u4", "FOUR");
    rows.row(
        "t4",
        "a4",
        json!({"type": "system", "subtype": "turn_duration"}),
    );
    // The agent goes on by itself.
    rows.agent("a5", "t4", "FIVE").call("c5", "a5", "m5");
    assert_eq!(
        rows.said(),
        "> one ! > two half ! > three ? API Error: no > four FOUR . FIVE [c5] !"
    );
    let told = rows.told();
    let turns = told.iter().filter_map(|(at, event)| match event {
        Event::TurnStarted { by_agent } => Some((*by_agent, at % 60_000 / 1000)),
        Event::TurnEnded(_) => Some((false, at % 60_000 / 1000)),
        _ => None,
    });
    let times = [
        (false, 0),
        (false, 0),
        (false, 1),
        (false, 3),
        (false, 4),
        (false, 5),
        (false, 6),
        (false, 8),
        (true, 9),
        (false, 10),
    ];
    assert_eq!(turns.collect::<Vec<_>>(), times);
}

#[test]
fn what_is_said_between_two_turns_has_its_own_time() {
    let mut rows = Rows::default();
    rows.user("u1", "", "one").agent("a1", "u1", "ONE");
    let end = json!({"type": "system", "subtype": "turn_duration"});
    let words = json!({"type": "system", "subtype": "informational", "content": "careful"});
    rows.row("t1", "a1", end).row("i1", "t1", words);
    assert_eq!(rows.said(), "> one ONE . (careful)");
    let (at, _) = rows.told().pop().unwrap();
    assert_eq!(at % 60_000 / 1000, 3);
}

#[test]
fn a_line_can_be_large_or_broken_and_the_others_still_count() {
    let mut rows = Rows::default();
    let large = "word ".repeat(10 << 20);
    rows.user("u1", "", "one").agent("a1", "u1", &large);
    rows.user("u2", "a1", "two");
    let mut file = rows.bytes();
    let two = file.windows(5).rposition(|w| w == b"\"two\"").unwrap();
    // No UTF-8, one half of an emoji, and a line that is being written.
    file.splice(two + 4..two + 4, *b"\xff\\ud83d");
    file.extend_from_slice(b"\nnot json\n\n\x00\n{\"type\":\"user\",\"uuid\":\"u3\",\"par");
    let all = said(&told(&file));
    assert_eq!(all, format!("> one {large} . > two\u{fffd}\u{fffd} !"));

    let deep = format!(
        "\n{{\"type\":\"user\",\"uuid\":\"u3\",\"message\":{}",
        "[".repeat(1 << 20)
    );
    file.extend_from_slice(deep.as_bytes());
    assert_eq!(said(&told(&file)), all);
}

#[test]
fn a_file_without_a_conversation_tells_nothing() {
    let mut rows = Rows::default();
    rows.leaf("x").row(
        "s",
        "",
        json!({"type": "system", "subtype": "local_command", "content": 3}),
    );
    assert_eq!(rows.told(), []);
    assert_eq!(told(b""), []);
    assert_eq!(told(&[0; 5000]), []);
}

#[test]
fn what_nobody_typed_is_not_a_message_of_the_person() {
    let old =
        "Another Claude session sent a message:\n<teammate-message>\nhello\n</teammate-message>";
    let with = |kind: &str, text: &str| {
        let picture = json!({"type": "image", "source": {}});
        json!({
            "type": "user",
            "origin": {"kind": kind},
            "message": {"content": [{"type": "text", "text": text}, picture]},
        })
    };
    let queued = |origin: Value| {
        let queued = json!({"type": "queued_command", "origin": origin, "prompt": "look again"});
        json!({"type": "attachment", "attachment": queued})
    };
    let mut rows = Rows::default();
    rows.user("u1", "", "go").call("c1", "u1", "m");
    rows.result("r1", "c1", "c1");
    // It comes into the turn that runs.
    rows.row("q1", "r1", queued(json!({"kind": "auto-continuation"})));
    rows.agent("a1", "q1", "done");
    // It begins a turn of the agent.
    rows.user("u2", "a1", old).agent("a2", "u2", "hello back");
    rows.row("u3", "a2", with("task-notification", "it is over"));
    rows.agent("a3", "u3", "good");
    let all = "> go [c1] done . hello back . good .";
    assert_eq!(rows.said(), all);

    rows.row("u4", "a3", with("human", old));
    rows.row("q4", "u4", queued(json!({"kind": "human"})));
    rows.row("q5", "q4", queued(Value::Null));
    let picture = "(This message had 1 picture. It is not shown here.)";
    let all = format!("{all} > {old} {picture} > look again > look again !");
    assert_eq!(rows.said(), all);

    // Messages that waited together are one row.
    let mut rows = Rows::default();
    let both = [old, "and mine"].map(|text| json!({"type": "text", "text": text}));
    rows.user("u1", "", both.to_vec()).agent("a1", "u1", "yes");
    assert_eq!(rows.said(), "> and mine yes .");
}

#[test]
fn a_row_that_is_on_its_way_into_the_file_is_not_read_as_two_broken_halves() {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
    use std::time::{Duration, Instant};

    let person = tempfile::tempdir().unwrap();
    let folder = person.path().join(".claude/projects/-home-dev-demo");
    fs::create_dir_all(&folder).unwrap();
    let homes = [person.path().join(".claude")];
    let id = |round: u64| format!("00000000-0000-4000-8000-{round:012}");
    let file = |round: u64| folder.join(format!("{}.jsonl", id(round)));

    let (mut rows, mut last) = (Rows::default(), "u1".to_owned());
    rows.user("u1", "", "first");
    for n in 2..=40 {
        let row = format!("r{n}");
        match n % 2 {
            0 => rows.agent(&row, &last, &"x".repeat(20_000)),
            _ => rows.user(&row, &last, "later"),
        };
        last = row;
    }
    let lines: Vec<_> = rows.0.iter().map(|row| format!("{row}\n")).collect();

    // One session after the other is written without a pause, in pieces, while others read the one that grows.
    let end = Instant::now() + Duration::from_millis(150);
    let (grows, reads, lost) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for round in 1.. {
                if Instant::now() > end {
                    break;
                }
                let mut session = fs::File::options()
                    .append(true)
                    .create(true)
                    .open(file(round))
                    .unwrap();
                for (n, line) in lines.iter().enumerate() {
                    for piece in line.as_bytes().chunks(512) {
                        session.write_all(piece).unwrap();
                    }
                    if n == 1 {
                        grows.store(round, SeqCst);
                    }
                }
                let _ = fs::remove_file(file(round.saturating_sub(3)));
            }
        });
        for _ in 0..4 {
            scope.spawn(|| {
                while Instant::now() < end {
                    // One that is gone by now, or was not there yet, is not what this is about.
                    let Ok(Some((_, bc_engine::Telling::File(told)))) =
                        Claude.tell(&homes, &[], &id(grows.load(SeqCst)), None)
                    else {
                        std::thread::yield_now();
                        continue;
                    };
                    let Ok(told) = told.collect::<Result<Vec<_>, _>>() else {
                        continue;
                    };
                    reads.fetch_add(1, SeqCst);
                    if !said(&told).starts_with("> first ") {
                        lost.fetch_add(1, SeqCst);
                    }
                }
            });
        }
    });
    assert!(reads.into_inner() > 0);
    assert_eq!(lost.into_inner(), 0, "threads without their beginning");
}
