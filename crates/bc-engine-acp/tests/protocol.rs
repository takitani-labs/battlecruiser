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
            "sessionId":"s","options":options,
            "toolCall":{"toolCallId":"c","title":"rm notes.txt","kind":"execute","rawInput":{"command":"rm notes.txt"}}
        }})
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
                assert_eq!(
                    talk.says(permission(id.clone(), options)),
                    [Event::Asked {
                        ask: ask.clone(),
                        what: Ask::Approval {
                            title: "Run a command".into(),
                            subject: "rm notes.txt".into(),
                            reason: String::new(),
                        }
                    }]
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
        assert_eq!(
            talk.says(permission(json!(2), &[("allow_once", "a".into())]))
                .len(),
            1
        );
        talk.written();
        assert_eq!(
            talk.answer(json!({"stopReason":"end_turn"})),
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
        assert_eq!(
            talk.refuse(json!({"code":-32603,"message":"Aborted"})),
            expected
        );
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
        talk.answer(json!({}));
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
            assert_eq!(talk.answer(json!({"agentCapabilities":can})), []);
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
            talk.answer(json!({"agentCapabilities":{}})),
            [ended(Failure::NoSession), unread(1)]
        );
        assert_eq!(talk.message(2), [unread(2)]);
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
            talk.answer(json!({"agentCapabilities":{
                "loadSession":true,"sessionCapabilities":{"resume":{}}
            }}));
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
        talk.answer(json!({"agentCapabilities":{"promptCapabilities":{"image":true}}}));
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
        talk.answer(json!({}));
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
        talk.answer(json!({}));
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
