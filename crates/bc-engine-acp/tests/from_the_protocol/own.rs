use super::asks::permission;
use crate::*;

mod meanwhile;

const EVERY: [&str; 4] = ["kimi", "grok", "opencode", "muse"];

fn chunk(message: &str, text: &str) -> Value {
    json!({
        "sessionUpdate":"agent_message_chunk","messageId":message,"content":{"type":"text","text":text}
    })
}

fn call(id: &str) -> Value {
    json!({
        "sessionUpdate":"tool_call","toolCallId":id,"title":"shell","kind":"execute",
        "rawInput":{"command":format!("make {id}")}
    })
}

fn done(id: &str) -> Value {
    json!({"sessionUpdate":"tool_call_update","toolCallId":id,"status":"completed"})
}

fn busy() -> Value {
    json!({"code":-32600,"message":"Invalid request","data":{"code":"turn.agent_busy"}})
}

fn started(by_agent: bool) -> Event {
    Event::TurnStarted { by_agent }
}

fn over(outcome: Outcome) -> Event {
    Event::TurnEnded(outcome)
}

fn background(calls: &[&str]) -> Event {
    Event::Background(calls.iter().map(|call| (*call).into()).collect())
}

/// Without the rows.
fn turns(mut events: Vec<Event>) -> Vec<Event> {
    events.retain(|event| !matches!(event, Event::Item { .. } | Event::Append { .. }));
    events
}

impl Talk {
    /// In its first turn, with an agent that can close and resume as the real one does.
    fn first(agent: &str) -> Self {
        let mut talk = Self::new(json!({"agent":agent}));
        talk.hello(match agent {
            "muse" => json!({}),
            _ => json!({"sessionCapabilities":{"close":{},"resume":{}}}),
        });
        talk.answer(json!({"sessionId":"s"}));
        if talk.lines.last().unwrap()["method"] == "session/set_mode" {
            talk.answer(json!({}));
        }
        talk.message(1);
        talk.lines.clear();
        talk
    }

    fn completed(&mut self) -> Vec<Event> {
        self.answer(json!({"stopReason":"end_turn"}))
    }

    /// Between two turns.
    fn rested(agent: &str) -> Self {
        let mut talk = Self::first(agent);
        talk.completed();
        talk
    }

    fn grok(&mut self, update: Value) -> Vec<Event> {
        let params = json!({"sessionId":"s","update":update});
        self.says(json!({"method":"_x.ai/session_notification","params":params}))
    }

    /// How the agent says that it is done with what it did by itself. OpenCode does not.
    fn rests(&mut self, agent: &str) -> Vec<Event> {
        match agent {
            "kimi" | "muse" => {
                self.update(json!({"sessionUpdate":"usage_update","used":1,"size":2}))
            }
            "grok" => self.grok(json!({"sessionUpdate":"turn_completed"})),
            _ => Vec::new(),
        }
    }

    /// A call that runs on, in the way of the agent.
    fn runs_on(&mut self, agent: &str, id: &str) -> Vec<Event> {
        let mut word = call(id);
        if agent == "kimi" {
            word["status"] = "in_progress".into();
            word["rawInput"]["run_in_background"] = true.into();
            return self.update(word);
        }
        self.update(word);
        let mut word = done(id);
        word["rawOutput"] = match agent {
            "grok" => json!({"type":"BackgroundTaskStarted"}),
            "opencode" => json!({"output":"x","metadata":{"status":"running"}}),
            _ => json!(r#"{"terminal_status":"background_running"}"#),
        };
        let said = format!("It runs as task-{id}.");
        word["content"] = json!([{"type":"content","content":{"type":"text","text":said}}]);
        self.update(word)
    }

    fn methods(&mut self) -> Vec<Value> {
        let lines = self.written().into_iter();
        lines.map(|mut line| line["method"].take()).collect()
    }
}

#[test]
fn what_an_agent_does_by_itself_is_a_turn() {
    for agent in EVERY {
        let mut talk = Talk::rested(agent);
        assert_eq!(talk.rests(agent), []);
        for n in [0, 2, 4] {
            let events = talk.update(call("c"));
            assert_eq!(events[0], started(true), "{agent}");
            assert_eq!(rows(&events), [row(n + 1, Status::Running, "Run | make c")]);
            let events = talk.update(done("c"));
            assert_eq!(rows(&events), [row(n + 1, Status::Done, "Run | make c")]);
            assert_eq!(events.len(), 1);
            let mut events = talk.update(chunk("m", "Done."));
            events.extend(talk.rests(agent));
            assert!(
                matches!(
                    &events[..],
                    [
                        Event::Item { status: Status::Running, .. },
                        Event::Item { status: Status::Done, content: Content::Text(text), .. },
                        Event::TurnEnded(Outcome::Completed)
                    ] if text == "Done."
                ),
                "{agent}: {events:?}"
            );
            assert_eq!(talk.rests(agent), []);
        }
        assert_eq!(talk.written(), [Value::Null; 0]);
        // In a turn of the person none of this ends it.
        assert_eq!(talk.message(2), read(2));
        let mut events = talk.update(chunk("n", "Yes."));
        events.extend(talk.rests(agent));
        assert_eq!(events.len(), 1, "{agent}");
        assert_eq!(turns(talk.completed()), [over(Outcome::Completed)]);
    }
}

#[test]
fn a_step_is_not_the_end_of_what_the_agent_does() {
    let mut talk = Talk::rested("muse");
    talk.update(json!({
        "sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Hm."}
    }));
    assert_eq!(talk.rests("muse"), []);
    talk.update(chunk("m", "I look."));
    talk.update(call("c"));
    assert_eq!(talk.rests("muse"), []);
    talk.update(chunk("o", "It still runs."));
    assert_eq!(talk.rests("muse"), []);
    talk.update(done("c"));
    talk.update(call("d"));
    talk.update(done("d"));
    assert_eq!(talk.rests("muse"), []);
    for text in ["It ", "is ", "fine."] {
        assert_eq!(turns(talk.update(chunk("n", text))), []);
    }
    assert_eq!(turns(talk.rests("muse")), [over(Outcome::Completed)]);

    // An empty line is not what it writes last.
    let mut talk = Talk::rested("opencode");
    talk.update(call("c"));
    talk.update(done("c"));
    assert_eq!(talk.update(chunk("m", "\n")), []);
    let events = turns(talk.update(chunk("m", "Fine.")));
    assert_eq!(events, [over(Outcome::Completed)]);
}

#[test]
fn what_another_conversation_does_ends_nothing() {
    for (agent, update) in [("kimi", "usage_update"), ("grok", "turn_completed")] {
        let mut talk = Talk::rested(agent);
        talk.update(chunk("m", "On it."));
        let params = json!({"sessionId":"helper","update":{"sessionUpdate":update}});
        assert_eq!(
            talk.says(json!({"method":"session/update","params":params})),
            []
        );
        assert_eq!(turns(talk.rests(agent)), [over(Outcome::Completed)]);
    }
}

#[test]
fn a_question_or_a_failure_can_begin_what_the_agent_does_by_itself() {
    let mut talk = Talk::rested("grok");
    let events = talk.says(permission(json!(1), &[("allow_once", "a".into())]));
    assert_eq!(events[0], started(true));
    assert!(matches!(events.last(), Some(Event::Asked { .. })));

    let mut talk = Talk::rested("antigravity");
    let events = talk.update(chunk("m", "⚠ agent executor error: disk full"));
    assert_eq!(events[0], started(true));
    assert!(matches!(
        &events[1],
        Event::Item { content: Content::Text(text), .. } if text.ends_with("disk full")
    ));
}

#[test]
fn a_turn_of_its_own_begins_with_something_to_show() {
    for agent in EVERY {
        let mut talk = Talk::rested(agent);
        let menu = talk.update(
            json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"x"}]}),
        );
        assert!(
            matches!(&menu[..], [Event::Commands(list)] if list.len() == 1 && list[0].name == "/x")
        );
        for quiet in [
            json!({"sessionUpdate":"current_mode_update","currentModeId":"x"}),
            json!({"sessionUpdate":"plan","entries":[]}),
            json!({"sessionUpdate":"tool_call","title":"x"}),
            json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":" \n"}}),
            chunk("m", "\n"),
            done("c"),
        ] {
            assert_eq!(talk.update(quiet.clone()), [], "{agent} {quiet}");
        }
        assert_eq!(talk.message(2), read(2));
    }
}

#[test]
fn the_rest_of_a_message_stays_with_it() {
    let shown = |events: Vec<Event>| match &events[..] {
        [
            Event::Item {
                key,
                status: Status::Done,
                content: Content::Text(text) | Content::Thinking(text),
                ..
            },
        ] => (key.0, text.clone()),
        _ => panic!("{events:?}"),
    };
    let long = "x".repeat(4000);
    for kind in ["agent_message_chunk", "agent_thought_chunk"] {
        let say = |message: &str, text: &str| {
            let mut say = chunk(message, text);
            say["sessionUpdate"] = kind.into();
            say
        };
        let mut talk = Talk::first("opencode");
        talk.update(say("m", "One"));
        talk.completed();
        assert_eq!(shown(talk.update(say("m", " two"))), (1, "One two".into()));
        // Each piece writes the whole row again, so a long one goes on in another, but only at a new line.
        let mut whole = format!("One two{long}");
        assert_eq!(shown(talk.update(say("m", &long))), (1, whole.clone()));
        whole.push_str(" more");
        assert_eq!(shown(talk.update(say("m", " more"))), (1, whole.clone()));
        whole.push_str(".\n");
        let events = talk.update(say("m", ".\nNext"));
        let [end, next] = <[Event; 2]>::try_from(events).unwrap();
        assert_eq!(shown(vec![end]), (1, whole));
        assert_eq!(shown(vec![next]), (2, "Next".into()));
        assert_eq!(talk.update(say("n", "New"))[0], started(true));
    }
    // Antigravity thinks and writes under one id.
    let mut talk = Talk::first("antigravity");
    talk.update(chunk("m", "One"));
    talk.completed();
    let mut thought = chunk("m", "Two");
    thought["sessionUpdate"] = "agent_thought_chunk".into();
    assert_eq!(talk.update(thought)[0], started(true));
    // Without an id nothing says that it is the same one.
    let mut talk = Talk::first("kimi");
    talk.update(chunk("", "One"));
    talk.completed();
    assert_eq!(talk.update(chunk("", "two"))[0], started(true));
}

#[test]
fn a_long_text_after_the_turn_keeps_its_code_whole() {
    for (begin, end) in [
        ("```rust\n", "```\n"),
        ("  ~~~\n", "  ~~~\n"),
        ("````md\n```\n", "````\n"),
        ("- one\n  ```\n~~~\n", "  ```\n"),
        ("```\n```rust\n", "```\n"),
    ] {
        let mut whole = begin.to_owned();
        for n in 0..2000 {
            whole.push_str(&format!("let n{n} = \"é\"; // ``` is not the end\n"));
        }
        whole.push_str(end);
        for n in 0..400 {
            whole.push_str(&format!("``Line {n}`` é.\n"));
        }
        // While the turn lasts it is one row that grows.
        let mut talk = Talk::first("opencode");
        talk.update(chunk("m", "Look:\n"));
        talk.update(chunk("m", &whole));
        let more = Event::Append {
            key: Key(1),
            text: "More.\nAnd more.".into(),
        };
        assert_eq!(talk.update(chunk("m", "More.\nAnd more.")), [more]);

        let mut talk = Talk::first("opencode");
        talk.update(chunk("m", "Look:\n"));
        talk.completed();
        let mut rows: Vec<(u64, String)> = Vec::new();
        let letters: Vec<_> = whole.chars().collect();
        for piece in letters.chunks(97) {
            for event in talk.update(chunk("m", &String::from_iter(piece))) {
                match event {
                    Event::Item {
                        key,
                        status: Status::Done,
                        content: Content::Text(text),
                        ..
                    } => match rows.last_mut().filter(|row| row.0 == key.0) {
                        Some(row) => {
                            assert!(text.starts_with(&row.1));
                            row.1 = text;
                        }
                        None => rows.push((key.0, text)),
                    },
                    event => panic!("{event:?}"),
                }
            }
        }
        let texts: Vec<_> = rows.iter().map(|row| row.1.as_str()).collect();
        assert_eq!(texts.concat(), format!("Look:\n{whole}"));
        assert!(texts[0].ends_with(end), "{begin}");
        assert!(texts.len() > 1 && texts[1..].iter().all(|text| text.len() < 4200));
        assert!(texts.iter().all(|text| text.ends_with('\n')));
    }
}

#[test]
fn a_stop_ends_what_the_agent_does_by_itself() {
    for agent in ["kimi", "grok"] {
        for closes in [true, false] {
            let mut talk = Talk::first(agent);
            talk.runs_on(agent, "a");
            talk.completed();
            talk.update(call("c"));
            for n in 2..2000 {
                talk.message(n);
            }
            let events = talk.told(Command::Interrupt);
            assert_eq!(
                rows(&events),
                [
                    row(2, Status::Stopped, "Run | make c"),
                    row(1, Status::Stopped, "Run | make a")
                ]
            );
            // What the command was stays to be read.
            let kept = |event: &Event| {
                matches!(
                    event,
                    Event::Item {
                        key: Key(1),
                        parts: None,
                        ..
                    }
                )
            };
            assert!(events.iter().any(kept));
            let mut expected: Vec<_> = (2..2000).map(unread).collect();
            expected.extend([over(Outcome::Stopped), background(&[])]);
            assert_eq!(turns(events), expected);
            // It hears of a stop only while it answers a message.
            assert_eq!(talk.methods(), ["session/close"]);
            assert_eq!(talk.told(Command::Interrupt), []);
            assert_eq!(talk.update(chunk("m", "Still here.")), []);
            assert_eq!(talk.message(3000), []);
            assert_eq!(talk.written(), [Value::Null; 0]);
            assert_eq!(
                if closes {
                    talk.answer(json!({}))
                } else {
                    talk.refuse(json!({"code":-32603,"message":"x"}))
                },
                []
            );
            assert_eq!(talk.methods(), ["session/resume"]);
            let mut events = talk.answer(json!({}));
            if agent == "kimi" {
                assert_eq!(talk.methods(), ["session/set_mode"]);
                events = talk.answer(json!({}));
            }
            assert_eq!(events, read(3000));
        }
    }
}

#[test]
fn what_goes_on_after_a_stop_stays_in_the_list() {
    let mut talk = Talk::first("opencode");
    for id in ["a", "b", "c"] {
        talk.runs_on("opencode", id);
    }
    talk.completed();
    talk.update(call("d"));
    let events = talk.told(Command::Interrupt);
    // The agent is at work because one is over, and the others do not end with the conversation.
    assert_eq!(
        rows(&events),
        [
            row(4, Status::Stopped, "Run | make d"),
            row(3, Status::Done, "Run | make c")
        ]
    );
    let left = background(&["make a", "make b"]);
    assert_eq!(turns(events), [over(Outcome::Stopped), left]);
    let stop = talk.written();
    assert_eq!(stop[0]["method"], "session/prompt");
    assert_eq!(stop[0]["params"], json!({"sessionId":"s","prompt":[]}));
    assert_eq!(stop[1]["method"], "session/list");
    // The old work goes on for a moment, and a message waits until that is over.
    assert_eq!(talk.update(chunk("m", "Still here.")), []);
    assert_eq!(talk.message(2), []);
    assert_eq!(talk.written(), [Value::Null; 0]);
    // It has read the prompt once it answers the next request.
    assert_eq!(talk.refuse(json!({"code":-32603,"message":"x"})), []);
    assert_eq!(talk.methods(), ["session/cancel"]);
    talk.id = stop[0]["id"].clone();
    assert_eq!(talk.answer(json!({"stopReason":"cancelled"})), read(2));
    assert_eq!(talk.methods(), ["session/prompt"]);
    talk.completed();
    // It is still heard when the next one ends.
    let events = turns(talk.update(call("e")));
    assert_eq!(events, [started(true)]);
}

#[test]
fn a_late_answer_cancels_no_message() {
    let mut talk = Talk::first("opencode");
    talk.runs_on("opencode", "a");
    talk.completed();
    talk.update(call("b"));
    talk.told(Command::Interrupt);
    let stop = talk.written();
    talk.id = stop[0]["id"].clone();
    assert_eq!(talk.answer(json!({"stopReason":"end_turn"})), []);
    assert_eq!(talk.message(2), read(2));
    talk.written();
    talk.id = stop[1]["id"].clone();
    assert_eq!(talk.answer(json!({"sessions":[]})), []);
    assert_eq!(talk.written(), [Value::Null; 0]);
}

#[test]
fn an_agent_that_cannot_close_is_told_to_cancel() {
    let mut talk = Talk::first("muse");
    talk.runs_on("muse", "a");
    talk.completed();
    talk.update(call("c"));
    let events = talk.told(Command::Interrupt);
    assert_eq!(rows(&events), [row(2, Status::Stopped, "Run | make c")]);
    assert_eq!(turns(events), [over(Outcome::Stopped)]);
    assert_eq!(talk.methods(), ["session/cancel"]);
    assert_eq!(talk.told(Command::Interrupt), []);
    assert_eq!(talk.written(), [Value::Null; 0]);

    // What was on its way when it heard of the stop.
    talk.update(chunk("m", "One"));
    talk.told(Command::Interrupt);
    let events = talk.update(chunk("m", " two"));
    assert!(matches!(
        &events[..],
        [Event::Item { status: Status::Stopped, content: Content::Text(text), .. }] if text == "One two"
    ));
    assert_eq!(talk.message(2), read(2));
}

#[test]
fn what_the_agent_does_by_itself_can_fail() {
    let limit = json!({"code":-32003,"message":"Rate limited","data":"status 429"});
    let broken = json!({"code":-32603,"message":"Internal error","data":{"message":"not valid"}});
    let limited = Failure::Limit {
        name: "usage limit".into(),
        until: None,
    };
    for (error, failure) in [(limit, limited), (broken, agent("not valid"))] {
        let failed = |talk: &mut Talk| {
            let update = json!({"sessionUpdate":"turn_completed","error":error});
            turns(talk.grok(update))
        };
        // Before it said anything, and in the middle of it.
        let mut talk = Talk::rested("grok");
        assert_eq!(failed(&mut talk), [started(true), ended(failure.clone())]);
        talk.update(call("c"));
        talk.message(2);
        let mut expected = vec![ended(failure.clone())];
        expected.extend(read(2));
        assert_eq!(failed(&mut talk), expected);
        // In a turn of the person the answer says it.
        assert_eq!(failed(&mut talk), []);
        assert_eq!(turns(talk.completed()), [over(Outcome::Completed)]);
        // It tries again after an error that is not the end.
        let again = json!({"sessionUpdate":"retry_state","error":error});
        assert_eq!(talk.grok(again), []);
        // The rest of what was stopped comes while the conversation closes.
        talk.update(call("d"));
        talk.told(Command::Interrupt);
        assert_eq!(failed(&mut talk), []);
    }
}

#[test]
fn a_command_that_runs_on_keeps_its_row() {
    for agent in EVERY {
        let mut talk = Talk::first(agent);
        for (key, id, calls) in [
            (Key(1), "a", &["make a"][..]),
            (Key(2), "b", &["make a", "make b"]),
        ] {
            let events = talk.runs_on(agent, id);
            let words = format!("Run | make {id} | background");
            assert_eq!(rows(&events).pop().unwrap().1, Status::Running, "{agent}");
            assert_eq!(rows(&events).pop().unwrap().2, words, "{agent}");
            let sort = Sort::Command;
            let left = Event::LeftRunning { key, sort };
            assert_eq!(turns(events), [left, background(calls)]);
            assert_eq!(turns(talk.runs_on(agent, id)), []);
        }
        assert_eq!(talk.completed(), [over(Outcome::Completed)]);
        // What it prints meanwhile is for the end.
        for n in 0..1000 {
            let text = json!([{"type":"content","content":{"type":"text","text":n.to_string()}}]);
            let word = json!({"sessionUpdate":"tool_call_update","toolCallId":"a","content":text});
            assert_eq!(talk.update(word), []);
        }
        // Kimi can still refuse it.
        let begun = if agent == "kimi" { vec![] } else { read(2) };
        assert_eq!(talk.message(2), begun);
        talk.completed();

        // Two agents say which one is over. The others do something by themselves then.
        let events = match agent {
            "muse" => talk.update(done("b")),
            "grok" => talk.grok(
                json!({"sessionUpdate":"task_completed","task_snapshot":{"task_id":"task-b"}}),
            ),
            _ => {
                let mut events = talk.update(chunk("m", "b is over."));
                events.extend(talk.rests(agent));
                events
            }
        };
        assert_eq!(
            rows(&events),
            [row(2, Status::Done, "Run | make b")],
            "{agent}"
        );
        let events = turns(events);
        assert!(events.contains(&background(&["make a"])), "{agent}");
        // And a turn of its own says nothing about the others.
        let mut events = Vec::new();
        for n in ["n", "o"] {
            events.extend(talk.update(chunk(n, "Well.")));
            events.extend(talk.rests(agent));
        }
        let left = !matches!(agent, "kimi" | "opencode");
        assert_eq!(rows(&events).is_empty(), left, "{agent}");
    }
}

#[test]
fn a_command_that_the_agent_ended_is_not_ended_twice() {
    let mut talk = Talk::first("kimi");
    for id in ["a", "b", "c"] {
        talk.runs_on("kimi", id);
    }
    let events = talk.update(done("b"));
    assert_eq!(rows(&events), [row(2, Status::Done, "Run | make b")]);
    assert_eq!(turns(events), [background(&["make a", "make c"])]);
    talk.completed();
    // This one is still about it.
    let mut own = |n: &str| {
        let mut events = talk.update(chunk(n, "It is over."));
        events.extend(talk.rests("kimi"));
        rows(&events)
    };
    assert_eq!(own("m"), []);
    assert_eq!(own("n"), [row(3, Status::Done, "Run | make c")]);
    assert_eq!(own("o"), [row(1, Status::Done, "Run | make a")]);
    assert_eq!(own("p"), []);
}

#[test]
fn a_helper_of_grok_that_runs_on_is_over_when_it_says_so() {
    let mut talk = Talk::first("grok");
    let input = json!({"description":"Nap","prompt":"Sleep"});
    for id in ["one", "two", "three"] {
        talk.update(json!({"sessionUpdate":"tool_call","toolCallId":id,"title":"spawn","kind":"other","rawInput":input}));
        let said = format!("Subagent started in background\nsubagent_id: {id}");
        let mut word = done(id);
        word["rawOutput"] = json!({"type":"Text","text":said});
        word["content"] = json!([{"type":"content","content":{"type":"text","text":said}}]);
        talk.update(word);
    }
    talk.completed();
    // The row, and what is below it: the prompt and what it reported, not that it had started.
    let mut finished = |id: &str, status: &str, output: Value| {
        let events = talk.grok(json!({"sessionUpdate":"subagent_finished","subagent_id":id,"status":status,"output":output}));
        let parts = events.iter().find_map(|event| match event {
            Event::Item { parts, .. } => parts.clone(),
            _ => None,
        });
        let parts = parts.into_iter().flatten().map(|part| part.text);
        let left = turns(events.clone());
        (rows(&events), parts.collect::<Vec<_>>(), left)
    };
    let nap = "Agent: Nap";
    assert_eq!(
        finished("another", "completed", "I napped.".into()),
        (vec![], vec![], vec![])
    );
    assert_eq!(
        finished("two", "completed", "I napped.".into()),
        (
            vec![row(2, Status::Done, nap)],
            vec!["Sleep".into(), "I napped.".into()],
            vec![background(&[nap, nap])]
        )
    );
    assert_eq!(
        finished("one", "completed", Value::Null),
        (
            vec![row(1, Status::Done, nap)],
            vec!["Sleep".into()],
            vec![background(&[nap])]
        )
    );
    assert_eq!(
        finished("three", "failed", "No bed.".into()),
        (
            vec![row(3, Status::Failed, "Agent: Nap | failed")],
            vec!["Sleep".into(), "No bed.".into()],
            vec![background(&[])]
        )
    );
}

#[test]
fn a_thousand_commands_run_on_and_end_one_by_one() {
    const CALLS: usize = 1000;
    let mut talk = Talk::first("opencode");
    for n in 0..CALLS {
        talk.runs_on("opencode", &n.to_string());
    }
    assert_eq!(talk.completed(), [over(Outcome::Completed)]);
    for left in (0..CALLS).rev() {
        let events = talk.update(chunk(&left.to_string(), "One more."));
        let calls = events.iter().find_map(|event| match event {
            Event::Background(calls) => Some(calls.len()),
            _ => None,
        });
        assert_eq!(calls, Some(left));
        assert_eq!(rows(&events)[0].0, left as u64 + 1);
    }
}
