//! Sessions that ran without Battlecruiser, as Codex tells them.

use super::{GARBAGE, Step, golden, plain, store};
use bc_engine::{Batch, Engine as _, Event, Teller, Telling};
use bc_engine_codex::Codex;
use bc_proto::{Content, Failure, Millis, Outcome, Status};
use serde_json::{Value, json};
use std::{fs, io};

const NOW: Millis = 1_800_000_000_000;

fn teller(id: &str) -> Box<dyn Teller> {
    let person = tempfile::tempdir().unwrap();
    let home = store::sample(person.path(), "personal");
    let program = std::env::current_exe().unwrap().into();
    let env = [("BATTLECRUISER_CODEX".into(), program)];
    let (_, telling) = Codex.tell(&[home], &env, id, None).unwrap().unwrap();
    let Telling::Agent(_, teller) = telling else {
        panic!()
    };
    teller
}

fn records(name: &str) -> Vec<Value> {
    let recording = fs::read_to_string(format!("tests/told/{name}.ndjson")).unwrap();
    let records = recording.lines().map(serde_json::from_str);
    records.map(Result::unwrap).collect()
}

/// Plays a recording, with other lines before each. What is written must be what was recorded.
fn play(id: &str, name: &str, others: &[Vec<u8>]) -> Vec<(Millis, Event)> {
    let mut teller = teller(id);
    let mut written = teller.open();
    let mut told = vec![];
    let mut done = false;
    for record in records(name) {
        for line in others {
            let Batch {
                lines,
                events,
                done,
            } = teller.line(line, NOW).unwrap();
            assert!(lines.is_empty() && events.is_empty() && !done);
        }
        if let Some(line) = record.get("in") {
            let next: Value = serde_json::from_str(&plain(&written.remove(0))).unwrap();
            let line: Value = serde_json::from_str(&plain(&line.to_string())).unwrap();
            assert_eq!(next, line);
        } else if let Some(frame) = record.get("out") {
            assert!(!done && written.is_empty());
            let batch = teller.line(frame.to_string().as_bytes(), NOW).unwrap();
            (written, done) = (batch.lines, batch.done);
            told.extend(batch.events);
        }
    }
    assert!(done && written.is_empty());
    told
}

/// The answers to the requests, one after the other.
fn answers(answers: &[Value]) -> io::Result<(Vec<(Millis, Event)>, bool)> {
    let mut teller = teller(store::PARTS);
    teller.open();
    let (mut told, mut done) = (vec![], false);
    for (id, answer) in [json!({"result":{}})].iter().chain(answers).enumerate() {
        assert!(!done);
        let mut answer = answer.clone();
        answer["id"] = (id + 1).into();
        let batch = teller.line(answer.to_string().as_bytes(), NOW)?;
        assert_eq!(
            batch.done,
            !batch.lines.iter().any(|line| line.contains("threadId"))
        );
        told.extend(batch.events);
        done = batch.done;
    }
    Ok((told, done))
}

fn page(all: Value, next: &Value) -> Value {
    json!({"result":{"data":all,"nextCursor":next}})
}

fn turn(status: &str, error: &Value) -> Value {
    json!([{"id":"t","status":status,"items":[],"error":error,"startedAt":5,"completedAt":null}])
}

#[test]
fn recordings() {
    for (id, name) in [(store::PARTS, "parts"), (store::WHOLE, "whole")] {
        let told = play(id, name, &[]);
        assert!(told.is_sorted_by_key(|(at, _)| *at));
        let mut open = false;
        let mut out = String::new();
        for (n, (at, event)) in told.iter().enumerate() {
            match event {
                Event::TurnStarted { by_agent: false } => {
                    assert!(!std::mem::replace(&mut open, true));
                }
                Event::TurnEnded(_) => assert!(std::mem::take(&mut open)),
                Event::Item { status, .. } => {
                    assert!((open || n + 1 == told.len()) && *status != Status::Running);
                }
                other => panic!("{other:?}"),
            }
            let step = Step {
                events: vec![event.clone()],
                ..Step::default()
            };
            out += &format!("{at} {}", golden::listing(vec![step]));
        }
        golden::compare(&format!("{name}_told"), &out);

        let garbage = GARBAGE.iter().map(|line| line.as_bytes().to_vec());
        let garbage: Vec<_> = garbage.chain([b"\xff".to_vec()]).collect();
        assert!(told == play(id, name, &garbage));
    }
}

#[test]
fn an_odd_value_in_any_place_does_no_harm() {
    fn spoil(value: &mut Value, at: &mut usize, odd: &Value) {
        if *at == 0 {
            value.clone_from(odd);
        }
        *at = at.wrapping_sub(1);
        match value {
            Value::Array(values) => values.iter_mut().for_each(|v| spoil(v, at, odd)),
            Value::Object(fields) => fields.values_mut().for_each(|v| spoil(v, at, odd)),
            _ => {}
        }
    }
    let odd = [
        Value::Null,
        json!(-1.5),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(""),
        json!("é"),
        json!([7, "x", {}]),
        json!({}),
    ];
    let mut dice = 1_u64;
    let mut roll = |sides: usize| {
        dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (dice >> 33) as usize % sides
    };
    for name in ["parts", "whole"] {
        let records = records(name);
        for _ in 0..50 {
            let mut teller = teller(store::PARTS);
            teller.open();
            for frame in records.iter().filter_map(|record| record.get("out")) {
                let mut frame = frame.clone();
                if roll(3) == 0 {
                    spoil(&mut frame, &mut roll(60), &odd[roll(odd.len())]);
                }
                let _ = teller.line(frame.to_string().as_bytes(), NOW);
            }
        }
    }
}

#[test]
fn a_long_turn_comes_in_parts_until_a_page_comes_again() {
    let none = &Value::Null;
    let said = |text: &str, at: Value| {
        let content = json!([{"type":"text","text":text}]);
        json!([{"item":{"type":"userMessage","content":content},"startedAtMs":at}, 7, {}])
    };
    let (told, done) = answers(&[
        page(turn("completed", none), &"2".into()),
        page(said("one", 9000.into()), &"b".into()),
        page(said("two", 8000.into()), none),
        page(turn("completed", none), &"2".into()),
        page(said("three", Value::Null), none),
    ])
    .unwrap();
    assert!(done);
    let words = told.iter().filter_map(|(at, event)| match event {
        Event::Item {
            content: Content::User(prompt),
            ..
        } => Some((*at, &*prompt.text)),
        _ => None,
    });
    // Time does not go back.
    let expected = [(9000, "one"), (9000, "two"), (9000, "three")];
    assert_eq!(words.collect::<Vec<_>>(), expected);
    let turns = told
        .iter()
        .filter(|(_, e)| matches!(e, Event::TurnEnded(_)));
    assert_eq!(turns.count(), 2);
}

#[test]
fn a_turn_says_how_it_ended_and_what_an_agent_did_is_left_out() {
    let none = &Value::Null;
    let agent = |id: &str, kind: &str| {
        json!({"item":{
            "type":"subAgentActivity","id":id,"kind":kind,"agentThreadId":"t","agentPath":"/root/count_lines"
        }})
    };
    let items = json!([
        agent("c", "started"), agent("d", "completed"), {"item":{"type":"contextCompaction","id":"z"}}
    ]);
    let error = json!({"message":"The model is gone.","codexErrorInfo":"other"});
    let (told, done) = answers(&[
        page(turn("completed", none), &"2".into()),
        page(items, none),
        page(turn("interrupted", none), &"3".into()),
        page(json!([]), none),
        page(turn("failed", &error), none),
        page(json!([]), none),
    ])
    .unwrap();
    assert!(done);
    let mut ends = vec![];
    let mut notices = 0;
    let mut agent = None;
    for (at, event) in told {
        match event {
            Event::TurnEnded(outcome) => {
                assert_eq!(at, 5000);
                ends.push(outcome);
            }
            Event::Item {
                key,
                parent,
                content,
                ..
            } => match content {
                Content::Tool(_) => agent = Some(key),
                Content::Notice(_) => {
                    notices += 1;
                    assert!(parent.is_none() || parent == agent);
                }
                other => panic!("{other:?}"),
            },
            _ => {}
        }
    }
    let message = "The model is gone.".into();
    let failed = Outcome::Failed(Failure::Agent { message });
    assert_eq!(ends, [Outcome::Completed, Outcome::Stopped, failed]);
    // What the agent did is not read, the summary, and that it goes on here.
    assert!(agent.is_some() && notices == 3);
}

#[test]
fn what_codex_does_not_tell_is_an_error() {
    let none = &Value::Null;
    let why = |all: &[Value]| answers(all).err().unwrap().to_string();
    let nothing = "With this account, Codex tells nothing of what is in it.";
    assert_eq!(why(&[page(json!([]), none)]), nothing);
    let refused = |code: i64, message: Value| json!({"error":{"code":code,"message":message}});
    assert_eq!(
        why(&[refused(-32600, "No such thread.".into())]),
        "No such thread."
    );
    assert_eq!(
        why(&[refused(-32601, Value::Null)]),
        "Codex gave no reason."
    );
    let begun = page(turn("completed", none), none);
    assert_eq!(why(&[begun, refused(-32603, "Broken.".into())]), "Broken.");
}
