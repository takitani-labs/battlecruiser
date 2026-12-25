use crate::*;

pub fn permission(id: Value, options: &[(&str, Value)]) -> Value {
    let options: Vec<_> = options
        .iter()
        .map(|(kind, id)| json!({"optionId":id,"name":"x","kind":kind}))
        .collect();
    json!({"id":id,"method":"session/request_permission","params":{
        "sessionId":"s","options":options,"toolCall":{
            "toolCallId":"c","title":"rm notes.txt","kind":"execute",
            "rawInput":{"command":"rm notes.txt"}
        }
    }})
}

fn permission_for(id: u64, call: Value) -> Value {
    let options = [("allow_once", "a".into()), ("reject_once", "r".into())];
    let mut request = permission(id.into(), &options);
    request["params"]["toolCall"] = call;
    request
}

pub fn asked(ask: &str, title: &str, subject: &str, reason: &str) -> Event {
    Event::Asked {
        ask: ask.into(),
        what: Ask::Approval {
            title: title.into(),
            subject: subject.into(),
            reason: reason.into(),
        },
    }
}

fn text(text: &str) -> Value {
    json!({"type":"content","content":{"type":"text","text":text}})
}

pub fn outcome(id: Value, option: Option<&str>) -> Value {
    let outcome = match option {
        Some(id) => json!({"outcome":"selected","optionId":id}),
        None => json!({"outcome":"cancelled"}),
    };
    json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}})
}

#[test]
fn an_answer_takes_the_option_of_its_kind() {
    let once = [
        ("allow_always", "a+".into()),
        ("reject_always", "r+".into()),
        ("reject_once", "r".into()),
        ("allow_once", "a".into()),
    ];
    let always = &once[..2];
    for (options, answer, chosen) in [
        (&once[..], Answer::Allow, Some("a")),
        (&once[..], Answer::Deny, Some("r")),
        (always, Answer::Allow, Some("a+")),
        (always, Answer::Deny, Some("r+")),
        (&once[..1], Answer::Deny, None),
        (&once[1..2], Answer::Allow, None),
    ] {
        for id in [json!(0), json!("0")] {
            let mut talk = Talk::turn("gemini");
            let ask = id.to_string();
            let events = talk.says(permission(id.clone(), options));
            assert_eq!(
                rows(&events),
                [row(1, Status::Running, "Run | rm notes.txt")]
            );
            assert_eq!(
                events[1..],
                [asked(&ask, "Run a command", "rm notes.txt", "")]
            );
            assert_eq!(talk.says(permission(id.clone(), options)), []);
            assert_eq!(talk.written(), [Value::Null; 0]);
            for _ in 0..2 {
                let answer = answer.clone();
                let ask = ask.clone();
                assert_eq!(talk.told(Command::Answer { ask, answer }), []);
            }
            assert_eq!(talk.written(), [outcome(id, chosen)], "{chosen:?}");
        }
    }
}

#[test]
fn a_question_is_about_the_newest_word_and_all_that_is_known() {
    let mut talk = Talk::turn("gemini");
    talk.update(json!({
        "sessionUpdate":"tool_call","toolCallId":"c","title":"x","kind":"execute",
        "rawInput":{"command":"cargo test"},"content":[text("so far")]
    }));
    // Less than what is known, and a reason.
    assert_eq!(
        talk.says(permission_for(
            1,
            json!({"toolCallId":"c","title":"Bash","content":[text("It runs programs.")]})
        )),
        [asked(
            "1",
            "Run a command",
            "cargo test",
            "It runs programs."
        )]
    );
    let events = talk.says(permission_for(
        2,
        json!({"toolCallId":"c","rawInput":{"command":"cargo test --all"}}),
    ));
    assert_eq!(
        rows(&events),
        [row(1, Status::Running, "Run | cargo test --all")]
    );
    assert_eq!(
        events[1..],
        [asked("2", "Run a command", "cargo test --all", "")]
    );
    // The reason is no output, and what it did say is not lost.
    let events = talk
        .update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"completed"}));
    let [Event::Item { parts, .. }] = &events[..] else {
        panic!("{events:?}")
    };
    assert_eq!(parts.as_ref().unwrap()[1].text, "so far");

    // A call without a name is known by its question alone.
    assert_eq!(
        talk.says(permission_for(
            3,
            json!({"title":"Look","kind":"other","rawInput":{"where":"here"}})
        )),
        [asked("3", "Use Look", "{\n  \"where\": \"here\"\n}", "")]
    );
    for call in [Value::Null, json!("c"), json!(["c"])] {
        let events = talk.says(permission_for(4, call));
        assert_eq!(events, [asked("4", "Use Tool", "", "")]);
        talk.told(Command::Answer {
            ask: "4".into(),
            answer: Answer::Deny,
        });
    }
}

#[test]
fn a_question_can_be_the_first_word_about_a_call() {
    let deny = |ask: &str| Command::Answer {
        ask: ask.into(),
        answer: Answer::Deny,
    };
    let done = || json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"completed"});
    let mut talk = Talk::turn("gemini");
    talk.says(permission(json!(1), &[("reject_once", "r".into())]));
    talk.told(deny("1"));
    assert_eq!(
        rows(&talk.update(done())),
        [row(1, Status::Failed, "Run | rm notes.txt | denied")]
    );
    // It asks once more, and the answer is another one.
    talk.says(permission(json!(2), &[("allow_once", "a".into())]));
    talk.told(deny("2"));
    talk.says(permission(json!(3), &[("allow_once", "a".into())]));
    talk.told(Command::Answer {
        ask: "3".into(),
        answer: Answer::Allow,
    });
    assert_eq!(
        rows(&talk.update(done())),
        [row(2, Status::Done, "Run | rm notes.txt")]
    );
}

#[test]
fn a_question_that_outlives_its_turn_is_withdrawn_and_answered() {
    let mut talk = Talk::open("gemini");
    talk.says(permission(json!(1), &[("allow_once", "a".into())]));
    talk.message(1);
    talk.says(permission(json!(2), &[("allow_once", "a".into())]));
    talk.written();
    let events = talk.answer(json!({"stopReason":"end_turn"}));
    assert_eq!(
        rows(&events),
        [row(1, Status::Stopped, "Run | rm notes.txt")]
    );
    assert_eq!(
        events[1..],
        [
            Event::AskWithdrawn("1".into()),
            Event::AskWithdrawn("2".into()),
            Event::TurnEnded(Outcome::Completed)
        ]
    );
    assert_eq!(
        talk.written(),
        [outcome(json!(1), None), outcome(json!(2), None)]
    );
}

#[test]
fn an_agent_can_take_its_question_back() {
    for id in [json!(1), json!("1")] {
        let mut talk = Talk::turn("gemini");
        talk.says(permission(id.clone(), &[("allow_once", "a".into())]));
        let cancel = json!({"method":"$/cancel_request","params":{"requestId":id}});
        let ask = id.to_string();
        assert_eq!(talk.says(cancel.clone()), [Event::AskWithdrawn(ask)]);
        assert_eq!(talk.written(), [outcome(id, None)]);
        assert_eq!(talk.says(cancel), []);
        assert_eq!(talk.written(), [Value::Null; 0]);
    }
}

#[test]
fn a_denied_call_fails_whatever_the_agent_says_of_it() {
    for status in ["failed", "completed"] {
        let mut talk = Talk::turn("gemini");
        let call = json!({"sessionUpdate":"tool_call","toolCallId":"c","title":"rm notes.txt","kind":"execute","status":"pending"});
        assert_eq!(talk.update(call).len(), 1);
        talk.says(permission(json!(7), &[("reject_once", "r".into())]));
        talk.told(Command::Answer {
            ask: "7".into(),
            answer: Answer::Deny,
        });
        let events = talk
            .update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":status}));
        let [
            Event::Item {
                key: Key(1),
                status: Status::Failed,
                content: Content::Tool(tool),
                ..
            },
        ] = &events[..]
        else {
            panic!("{events:?}")
        };
        assert_eq!(tool.note, "denied");
    }
}

#[test]
fn a_request_that_nobody_knows_gets_an_error() {
    let mut talk = Talk::turn("gemini");
    for (id, method, code) in [
        (json!(1), "fs/read_text_file", -32601),
        (json!("a"), "terminal/create", -32601),
        (json!(1.5), "_vendor/ask", -32601),
        (json!(2), "session/request_permission", -32602),
    ] {
        let params = json!({"options":[{"kind":"allow_once"},7]});
        assert_eq!(
            talk.says(json!({"id":id,"method":method,"params":params})),
            []
        );
        let written = talk.written();
        assert_eq!(written.len(), 1);
        assert_eq!(written[0]["id"], id);
        assert_eq!(written[0]["error"]["code"], code);
    }
}

#[test]
fn a_question_says_its_command_once() {
    for (words, reason) in [
        ("cargo test", ""),
        ("```\ncargo test\n```", ""),
        ("`cargo test`", ""),
        ("cargo test\n", ""),
        ("cargo test is slow", "cargo test is slow"),
    ] {
        let mut talk = Talk::turn("gemini");
        let call = json!({
            "toolCallId":"c","title":"cargo test","kind":"execute",
            "rawInput":{"command":"cargo test"},"content":[text(words)]
        });
        assert_eq!(
            talk.says(permission_for(1, call))[1..],
            [asked("1", "Run a command", "cargo test", reason)]
        );
    }
}

#[test]
fn a_question_without_a_conversation_is_answered_at_once() {
    let mut talk = Talk::new(json!({"agent":"gemini"}));
    let asks = |talk: &mut Talk, n: u64| {
        talk.written();
        let events = talk.says(permission(n.into(), &[("allow_once", "a".into())]));
        assert_eq!(events, []);
        assert_eq!(talk.written(), [outcome(n.into(), None)]);
    };
    asks(&mut talk, 1);
    talk.hello(json!({}));
    asks(&mut talk, 2);
    talk.refuse(json!({"code":-32603,"message":"disk full"}));
    asks(&mut talk, 3);
    assert_eq!(talk.message(1), [ended(agent("disk full")), unread(1)]);
}
