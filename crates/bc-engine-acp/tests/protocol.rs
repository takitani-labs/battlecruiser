#![cfg(test)]

mod common;
#[path = "common/talk.rs"]
mod talk;

use bc_engine::{Command, Event, Image, Key};
use bc_proto::{Answer, Ask, Content, Failure, Model, Notice, Outcome, RequestId, Status};
use serde_json::{Value, json};
use talk::Talk;

impl Talk {
    fn refuse(&mut self, error: Value) -> Vec<Event> {
        self.says(json!({"jsonrpc":"2.0","id":self.id,"error":error}))
    }

    fn written(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.lines)
    }
}

fn read(n: u128) -> Vec<Event> {
    let request = RequestId::from_u128(n);
    vec![Event::TurnStarted { by_agent: false }, Event::Read(request)]
}

fn unread(n: u128) -> Event {
    Event::Unread(RequestId::from_u128(n))
}

fn ended(failure: Failure) -> Event {
    Event::TurnEnded(Outcome::Failed(failure))
}

fn agent(message: &str) -> Failure {
    let message = message.into();
    Failure::Agent { message }
}

fn said(key: u64, warning: bool, text: &str) -> Event {
    Event::Item {
        key: Key(key),
        parent: None,
        status: Status::Done,
        content: Content::Notice(Notice::Said {
            warning,
            text: text.into(),
        }),
        parts: None,
    }
}

/// Nothing here was recorded: the frames are what the protocol allows.
mod from_the_protocol {
    use super::*;

    fn permission(id: Value, options: &[(&str, Value)]) -> Value {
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

    fn asked(ask: &str, title: &str, subject: &str, reason: &str) -> Event {
        Event::Asked {
            ask: ask.into(),
            what: Ask::Approval {
                title: title.into(),
                subject: subject.into(),
                reason: reason.into(),
            },
        }
    }

    /// The rows among the events: the number of each, its state, and its words.
    fn rows(events: &[Event]) -> Vec<(u64, Status, String)> {
        let row = |event: &Event| match event {
            Event::Item {
                key,
                status,
                content: Content::Tool(tool),
                ..
            } => {
                let words = [&*tool.label, &*tool.detail, &*tool.note];
                let words: Vec<_> = words.into_iter().filter(|w| !w.is_empty()).collect();
                Some((key.0, *status, words.join(" | ")))
            }
            _ => None,
        };
        events.iter().filter_map(row).collect()
    }

    fn row(key: u64, status: Status, words: &str) -> (u64, Status, String) {
        (key, status, words.into())
    }

    fn text(text: &str) -> Value {
        json!({"type":"content","content":{"type":"text","text":text}})
    }

    fn outcome(id: Value, option: Option<&str>) -> Value {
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
    fn a_question_that_outlives_its_turn_is_withdrawn_and_answered() {
        let mut talk = Talk::open("gemini");
        // Work that goes on after a turn can ask too.
        assert_eq!(
            talk.says(permission(json!(1), &[("allow_once", "a".into())]))
                .len(),
            1
        );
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
            let events = talk.update(
                json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":status}),
            );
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
        let events = talk.update(
            json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"completed"}),
        );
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
        let done =
            || json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"completed"});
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
    fn a_stop_ends_with_its_turn() {
        let mut talk = Talk::turn("gemini");
        for n in 1..4 {
            let call = json!({
                "sessionUpdate":"tool_call","toolCallId":"c","title":"ls","kind":"execute","status":"completed"
            });
            assert_eq!(rows(&talk.update(call)), [row(n, Status::Done, "Run | ls")]);
            talk.written();
            talk.told(Command::Interrupt);
            assert_eq!(talk.written()[0]["method"], "session/cancel");
            assert_eq!(
                talk.answer(json!({"stopReason":"cancelled"})),
                [Event::TurnEnded(Outcome::Stopped)]
            );
            let ask = json!(n);
            let options = [("allow_once", "a".into())];
            assert_eq!(
                talk.says(permission(ask.clone(), &options)),
                [asked(&ask.to_string(), "Run a command", "rm notes.txt", "")]
            );
            talk.told(Command::Answer {
                ask: ask.to_string(),
                answer: Answer::Allow,
            });
            assert_eq!(talk.written(), [outcome(ask, Some("a"))]);
            assert_eq!(talk.message(n.into()), read(n.into()));
        }
    }

    #[test]
    fn a_stopped_command_did_not_fail_and_an_edit_that_was_made_stays_made() {
        for (kind, status, shown) in [
            ("execute", "completed", Status::Stopped),
            ("execute", "failed", Status::Stopped),
            ("edit", "completed", Status::Done),
            ("edit", "failed", Status::Stopped),
        ] {
            let mut talk = Talk::turn("gemini");
            talk.update(json!({
                "sessionUpdate":"tool_call","toolCallId":"c","title":"x","kind":kind
            }));
            talk.told(Command::Interrupt);
            let events = talk.update(json!({
                "sessionUpdate":"tool_call_update","toolCallId":"c","status":status,
                "rawOutput":{"exit_code":130}
            }));
            let rows = rows(&events);
            assert_eq!((rows[0].0, rows[0].1), (1, shown), "{kind} {status}");
            assert!(!rows[0].2.contains("exit"), "{rows:?}");
        }
    }

    #[test]
    fn a_failure_after_which_the_agent_goes_on_is_a_warning() {
        let say = |text: &str| json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}});
        let mut talk = Talk::turn("antigravity");
        assert_eq!(
            talk.update(say("⚠ agent executor error: the network is gone")),
            []
        );
        assert_eq!(
            talk.answer(json!({"stopReason":"end_turn"})),
            [ended(agent("the network is gone"))]
        );
        let call =
            json!({"sessionUpdate":"tool_call","toolCallId":"c","title":"ls","kind":"execute"});
        for (n, more) in [(2, say("Hello")), (3, call)] {
            talk.message(n);
            assert_eq!(
                talk.update(say("⚠ agent executor error: the network is gone")),
                []
            );
            let events = talk.update(more);
            let Event::Item { key: Key(key), .. } = events[0] else {
                panic!("{events:?}")
            };
            assert_eq!(events[0], said(key, true, "the network is gone"));
            assert_eq!(events.len(), 2);
            let events = talk.answer(json!({"stopReason":"end_turn"}));
            assert_eq!(events.last(), Some(&Event::TurnEnded(Outcome::Completed)));
        }
    }

    #[test]
    fn an_interrupt_cancels_the_turn_and_gives_back_all_that_waits() {
        let mut talk = Talk::turn("gemini");
        for n in 2..5000 {
            assert_eq!(talk.message(n), []);
        }
        talk.says(permission(json!(7), &[("allow_once", "a".into())]));
        assert_eq!(talk.written(), [Value::Null; 0]);
        let mut expected: Vec<_> = (2..5000).map(unread).collect();
        expected.push(Event::AskWithdrawn("7".into()));
        assert_eq!(talk.told(Command::Interrupt), expected);
        let cancel = json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"s"}});
        assert_eq!(talk.written(), [cancel, outcome(json!(7), None)]);

        assert_eq!(talk.told(Command::Interrupt), []);
        assert_eq!(
            talk.says(permission(json!(8), &[("allow_once", "a".into())])),
            []
        );
        assert_eq!(talk.written(), [outcome(json!(8), None)]);
        // A message after the interrupt is for the next turn.
        assert_eq!(talk.message(5000), []);
        let mut expected = vec![Event::TurnEnded(Outcome::Stopped)];
        expected.extend(read(5000));
        let events = talk.refuse(json!({"code":-32603,"message":"Aborted"}));
        assert_eq!(
            rows(&events),
            [row(1, Status::Stopped, "Run | rm notes.txt")]
        );
        assert_eq!(events[1..], expected);
        assert_eq!(talk.written().len(), 1);
        assert_eq!(
            talk.answer(json!({"stopReason":"end_turn"})),
            [Event::TurnEnded(Outcome::Completed)]
        );
        assert_eq!(talk.told(Command::Interrupt), []);
        assert_eq!(talk.written(), [Value::Null; 0]);
    }

    #[test]
    fn an_interrupt_before_the_prompt_was_sent_gives_the_message_back() {
        let mut talk = Talk::new(json!({"agent":"kimi"}));
        assert_eq!(talk.message(1), []);
        assert_eq!(talk.told(Command::Interrupt), [unread(1)]);
        talk.hello(json!({}));
        assert_eq!(talk.message(2), []);
        assert_eq!(talk.told(Command::Interrupt), [unread(2)]);
        assert_eq!(talk.answer(json!({"sessionId":"s"})).len(), 1);
        assert_eq!(talk.message(3), []);
        assert_eq!(talk.told(Command::Interrupt), [unread(3)]);
        assert_eq!(talk.message(4), []);
        assert_eq!(talk.answer(json!({})), read(4));
        let methods: Vec<_> = talk.written().iter().map(|l| l["method"].clone()).collect();
        assert_eq!(
            methods,
            [
                "initialize",
                "session/new",
                "session/set_mode",
                "session/prompt"
            ]
        );
    }

    #[test]
    fn a_waiting_message_can_be_taken_back_and_one_that_was_read_cannot() {
        let mut talk = Talk::turn("gemini");
        for n in 2..5 {
            talk.message(n);
        }
        let mut take_back = |n| talk.told(Command::TakeBack(RequestId::from_u128(n)));
        assert_eq!(take_back(3), [unread(3)]);
        assert_eq!(take_back(3), []);
        assert_eq!(take_back(1), []);
        for n in [2, 4] {
            let events = talk.answer(json!({"stopReason":"end_turn"}));
            assert_eq!(events[1..], read(n));
            let prompt = &talk.written()[0]["params"]["prompt"];
            assert_eq!(*prompt, json!([{"type":"text","text":n.to_string()}]));
        }
        assert_eq!(
            talk.answer(json!({"stopReason":"end_turn"})),
            [Event::TurnEnded(Outcome::Completed)]
        );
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
    fn an_old_conversation_opens_in_the_way_that_the_agent_offers() {
        let both = json!({"loadSession":true,"sessionCapabilities":{"resume":{}}});
        let resume = json!({"sessionCapabilities":{"resume":{}}});
        let load = json!({"loadSession":true});
        for (can, methods) in [
            (&both, &["session/resume"][..]),
            (&resume, &["session/resume"]),
            (&load, &["session/load"]),
        ] {
            let mut talk = Talk::new(json!({"agent":"gemini","resume":"s"}));
            talk.message(1);
            talk.written();
            assert_eq!(talk.hello(can.clone()), []);
            // It tells the old conversation again.
            for kind in [
                "user_message_chunk",
                "agent_message_chunk",
                "agent_thought_chunk",
            ] {
                let update = json!({"sessionUpdate":kind,"content":{"type":"text","text":"old"}});
                assert_eq!(talk.update(update), []);
            }
            let call = json!({"sessionUpdate":"tool_call","toolCallId":"c","title":"old"});
            assert_eq!(talk.update(call), []);
            let mut events = vec![Event::Session("s".into())];
            events.extend(read(1));
            assert_eq!(talk.answer(json!({})), events);
            let written = talk.written();
            let written: Vec<_> = written.iter().map(|line| &line["method"]).collect();
            assert_eq!(written[..written.len() - 1], *methods);
        }

        let mut talk = Talk::new(json!({"agent":"gemini","resume":"s"}));
        talk.message(1);
        assert_eq!(
            talk.hello(json!({})),
            [ended(Failure::NoSession), unread(1)]
        );
        for n in 2..4 {
            assert_eq!(talk.message(n), [ended(Failure::NoSession), unread(n)]);
        }
    }

    #[test]
    fn a_conversation_that_did_not_open_says_why_to_every_message() {
        let other = agent("Gemini speaks another version of its protocol than Battlecruiser.");
        for version in [json!(2), json!("1"), Value::Null] {
            let mut talk = Talk::new(json!({"agent":"gemini"}));
            assert_eq!(
                talk.answer(json!({"protocolVersion":version})),
                [ended(other.clone())]
            );
            assert_eq!(talk.message(1), [ended(other.clone()), unread(1)]);
        }
        let mut talk = Talk::new(json!({"agent":"gemini"}));
        talk.hello(json!({}));
        talk.written();
        let full = json!({"code":-32603,"message":"disk full"});
        assert_eq!(talk.refuse(full), [ended(agent("disk full"))]);
        assert_eq!(talk.message(1), [ended(agent("disk full")), unread(1)]);
        assert_eq!(talk.told(Command::Interrupt), []);
        assert_eq!(talk.message(2), [ended(agent("disk full")), unread(2)]);
        assert_eq!(talk.written(), [Value::Null; 0]);
    }

    #[test]
    fn only_a_conversation_that_is_not_there_is_lost() {
        for (error, failure) in [
            (json!({"code":-32002,"message":"x"}), Failure::NoSession),
            (
                json!({"code":-32603,"message":"disk full"}),
                agent("disk full"),
            ),
        ] {
            let mut talk = Talk::new(json!({"agent":"gemini","resume":"s"}));
            talk.hello(json!({"loadSession":true,"sessionCapabilities":{"resume":{}}}));
            assert_eq!(talk.refuse(error.clone()), []);
            assert_eq!(talk.lines.last().unwrap()["method"], "session/load");
            assert_eq!(talk.refuse(error), [ended(failure)]);
        }
    }

    #[test]
    fn a_picture_that_the_agent_does_not_take_comes_back() {
        let picture = |n| Command::Message {
            request: RequestId::from_u128(n),
            text: " ".into(),
            pictures: vec![Image {
                media_type: "image/webp",
                base64: "AAAA".into(),
            }],
        };
        let mut talk = Talk::open("gemini");
        assert_eq!(
            talk.told(picture(1)),
            [said(1, true, "Gemini does not take pictures."), unread(1)]
        );
        assert_eq!(talk.message(2), read(2));

        let mut talk = Talk::new(json!({"agent":"gemini"}));
        talk.hello(json!({"promptCapabilities":{"image":true}}));
        talk.answer(json!({"sessionId":"s"}));
        talk.written();
        assert_eq!(talk.told(picture(1)), read(1));
        assert_eq!(
            talk.written()[0]["params"],
            json!({"sessionId":"s","prompt":[{"type":"image","mimeType":"image/webp","data":"AAAA"}]})
        );
    }

    #[test]
    fn models_and_efforts_come_from_what_the_session_offers() {
        let model = |id: &str, name: &str, efforts: &[&str]| Model {
            id: id.into(),
            name: name.into(),
            efforts: efforts.iter().map(|e| (*e).into()).collect(),
        };
        let mut talk = Talk::new(json!({"agent":"gemini","model":"c","effort":"high"}));
        talk.hello(json!({}));
        let models = |now: &str| {
            json!({"id":"m","category":"model","currentValue":now,"options":[
                {"group":"one","name":"One","options":[{"value":"a","name":"A"},{"value":"b"}]},
                {"group":"two","name":"Two","options":[{"value":"c","name":"C"}]}
            ]})
        };
        let efforts = |ids: &[&str]| {
            let options: Vec<_> = ids.iter().map(|id| json!({"value":id,"name":id})).collect();
            json!({"id":"e","category":"thought_level","currentValue":"low","options":options})
        };
        let events = talk.answer(json!({
            "sessionId":"s","configOptions":[models("b"),efforts(&["default","low"])]
        }));
        let low = &["low"];
        assert_eq!(
            events,
            [
                Event::Session("s".into()),
                Event::Models(vec![
                    model("b", "b", low),
                    model("a", "A", low),
                    model("c", "C", low),
                ])
            ]
        );
        let set = |line: &Value| (line["method"].clone(), line["params"].clone());
        let option = "session/set_config_option";
        assert_eq!(
            set(talk.lines.last().unwrap()),
            (
                option.into(),
                json!({"configId":"m","value":"c","sessionId":"s"})
            )
        );
        // The other model has the effort.
        talk.answer(json!({"configOptions":[models("c"),efforts(&["low","high"])]}));
        assert_eq!(
            set(talk.lines.last().unwrap()),
            (
                option.into(),
                json!({"configId":"e","value":"high","sessionId":"s"})
            )
        );
        let refused = talk.refuse(json!({"code":-32603,"message":"not today"}));
        assert_eq!(
            refused,
            [said(1, true, "Gemini did not take \"high\": not today")]
        );
        assert_eq!(talk.message(1), read(1));
    }

    #[test]
    fn what_is_not_offered_is_skipped_with_a_word_about_it() {
        let mut talk = Talk::new(json!({"agent":"kimi","model":"x","effort":"y"}));
        talk.message(1);
        talk.hello(json!({}));
        talk.answer(json!({"sessionId":"s"}));
        let mut expected = vec![
            said(
                1,
                true,
                "Kimi may ask before it acts. It did not take full access: no such mode",
            ),
            said(
                2,
                true,
                "Kimi has no model \"x\" here, so it runs on its own.",
            ),
            said(
                3,
                true,
                "Kimi has no effort \"y\" for this model, so it runs on its own.",
            ),
        ];
        expected.extend(read(1));
        assert_eq!(
            talk.refuse(json!({"code":-32602,"message":"no such mode"})),
            expected
        );
    }

    #[test]
    fn every_end_of_a_turn_has_its_outcome() {
        let failed = |text: &str| Outcome::Failed(agent(text));
        for (reason, outcome) in [
            ("end_turn", Outcome::Completed),
            ("something_new", Outcome::Completed),
            ("cancelled", Outcome::Stopped),
            ("refusal", failed("Gemini declined to answer this.")),
            (
                "max_tokens",
                failed("Gemini reached the longest answer that its model can give."),
            ),
            (
                "max_turn_requests",
                failed("Gemini reached its limit of steps in one turn."),
            ),
        ] {
            let mut talk = Talk::turn("gemini");
            assert_eq!(
                talk.answer(json!({"stopReason":reason})),
                [Event::TurnEnded(outcome)]
            );
        }
    }

    #[test]
    fn errors_say_whom_they_are_about() {
        let limit = |until| Failure::Limit {
            name: "usage limit".into(),
            until,
        };
        let signed_out = Failure::SignedOut {
            command: "gemini".into(),
        };
        for (name, error, failure) in [
            ("gemini", json!({"code":-32000,"message":"x"}), signed_out),
            (
                "gemini",
                json!({"code":1,"message":"Quota exceeded. It resets at 2026-01-02T03:04:05Z."}),
                limit(Some(1_767_323_045_000)),
            ),
            (
                "gemini",
                json!({"message":"x","data":{"status":"RESOURCE_EXHAUSTED","reset":"99999-01-01T00:00:00Z"}}),
                limit(None),
            ),
            (
                // What its program says to a person. It was never seen to say it here.
                "muse",
                json!({"message":"This turn stopped because your usage limit was reached."}),
                limit(None),
            ),
            (
                "gemini",
                json!({"message":"Internal error","data":{"details":"Internal error: no space left"}}),
                agent("no space left"),
            ),
            (
                "gemini",
                json!({"message":"{\"error\":{\"message\":\"Too long.\"}}"}),
                agent("Too long."),
            ),
            ("gemini", json!({}), agent("The agent gave no reason.")),
            (
                "gemini",
                json!({"code":"x","message":7,"data":[[]]}),
                agent("The agent gave no reason."),
            ),
        ] {
            let mut talk = Talk::turn(name);
            assert_eq!(talk.refuse(error), [ended(failure)]);
        }
    }

    #[test]
    fn what_is_said_outside_of_a_turn_is_a_notice() {
        let mut talk = Talk::open("gemini");
        let mut chunk = |text: &str| {
            talk.update(json!({
                "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}
            }))
        };
        assert_eq!(chunk("A new version"), [said(1, false, "A new version")]);
        assert_eq!(chunk(" is out."), [said(1, false, "A new version is out.")]);
        let long = "x".repeat(4000);
        let whole = format!("A new version is out.{long}");
        assert_eq!(chunk(&long), [said(1, false, &whole)]);
        assert_eq!(chunk("More"), [said(2, false, "More")]);
        for quiet in [
            json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"x"}]}),
            json!({"sessionUpdate":"current_mode_update","currentModeId":"x"}),
            json!({"sessionUpdate":"usage_update","used":1,"size":2}),
            json!({"sessionUpdate":"tool_call","toolCallId":"c","title":"x"}),
        ] {
            assert_eq!(talk.update(quiet), []);
        }
        // The answer to a message is no part of it.
        talk.message(1);
        let events = talk.update(json!({
            "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hello"}
        }));
        assert!(matches!(
            &events[..],
            [Event::Item { key: Key(3), content: Content::Text(text), .. }] if text == "Hello"
        ));
    }

    #[test]
    fn half_an_emoji_does_not_lose_its_line() {
        for (written, shown) in [
            (r"a \ud83d b", "a \u{fffd} b"),
            (r"a \ude00\ud83d\ude00", "a \u{fffd}\u{1f600}"),
            (r"\\ud83d \ud83d", "\\ud83d \u{fffd}"),
        ] {
            let mut talk = Talk::turn("gemini");
            let line = format!(
                r#"{{"method":"session/update","params":{{"sessionId":"s","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"{written}"}}}}}}}}"#
            );
            let events = talk.raw(line.as_bytes());
            assert!(
                matches!(&events[..], [Event::Item { content: Content::Text(text), .. }] if text == shown),
                "{events:?}"
            );
        }
    }
}
