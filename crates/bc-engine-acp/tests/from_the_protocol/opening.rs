use crate::*;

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
        assert_eq!(talk.session, None);
        assert_eq!(talk.answer(json!({})), read(1));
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
fn models_and_efforts_come_from_what_the_session_offers() {
    let model = |id: &str, name: &str, efforts: Option<&[&str]>| Model {
        id: id.into(),
        name: name.into(),
        efforts: (efforts.unwrap_or_default().iter())
            .map(|e| (*e).into())
            .collect(),
        efforts_later: efforts.is_none(),
        effort: None,
        ultracode: false,
    };
    let mut talk = Talk::new(json!({"agent":"opencode","model":"c","effort":"high"}));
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
    let at = |effort: &str, model: Model| Model {
        effort: Some(effort.into()),
        ..model
    };
    // It says nothing about the efforts of the others.
    assert_eq!(
        events,
        [Event::Models(vec![
            at("low", model("b", "b", Some(&["low"]))),
            model("a", "A", None),
            model("c", "C", None),
        ])]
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
    assert_eq!(
        talk.answer(json!({"configOptions":[models("c"),efforts(&["low","high"])]})),
        [Event::Model(at(
            "low",
            model("c", "C", Some(&["low", "high"]))
        ))]
    );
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
        [said(1, true, "OpenCode did not take \"high\": not today")]
    );
    assert_eq!(talk.message(1), read(1));

    // What it was set to is not what it has by itself.
    let mut talk = Talk::new(json!({"agent":"opencode","effort":"high"}));
    talk.hello(json!({}));
    let all = &["low", "high"];
    talk.answer(json!({"sessionId":"s","configOptions":[models("b"),efforts(all)]}));
    let mut set = efforts(all);
    set["currentValue"] = "high".into();
    assert_eq!(
        talk.answer(json!({"configOptions":[models("b"),set]})),
        [Event::Model(at("low", model("b", "b", Some(all))))]
    );

    // One that never has any does not promise them.
    let mut talk = Talk::new(json!({"agent":"gemini"}));
    talk.hello(json!({}));
    let events = talk.answer(json!({"sessionId":"s","configOptions":[models("a")]}));
    let none: &[&str] = &[];
    let all = [("a", "A"), ("b", "b"), ("c", "C")].map(|(id, name)| model(id, name, Some(none)));
    assert_eq!(events, [Event::Models(all.into())]);
}

#[test]
fn an_old_conversation_tells_only_about_the_model_that_it_runs_on() {
    let mut talk = Talk::new(json!({"agent":"kimi","resume":"s"}));
    talk.hello(json!({"sessionCapabilities":{"resume":{}}}));
    let options = json!([
        {"id":"m","category":"model","currentValue":"b","options":[{"value":"a"},{"value":"b"}]},
        {"id":"e","category":"thought_level","currentValue":"on","options":[{"value":"off"},{"value":"on"}]}
    ]);
    assert_eq!(
        talk.answer(json!({"configOptions":options})),
        [Event::Model(Model {
            id: "b".into(),
            name: "b".into(),
            efforts: vec!["off".into(), "on".into()],
            efforts_later: false,
            effort: None,
            ultracode: false,
        })]
    );
    // This answer says nothing new.
    assert_eq!(talk.answer(json!({})), []);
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
    let mode = |name: &str, full| {
        let name = name.into();
        Some(Mode { name, full })
    };
    assert_eq!(talk.mode, mode("may ask", false));
    assert_eq!(Talk::open("kimi").mode, mode("auto", true));
    assert_eq!(Talk::open("muse").mode, mode("allow all", true));
    // Nobody asked this one, and it cannot tell.
    assert_eq!(Talk::open("antigravity").mode, None);
}

#[test]
fn a_conversation_is_named_once_the_agent_keeps_it() {
    let words = json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"x"}});
    // Gemini forgets one in which it never answered.
    let mut talk = Talk::open("gemini");
    for n in 1..4 {
        talk.message(n);
        talk.refuse(json!({"code":500,"message":"x"}));
        assert_eq!(talk.session, None);
    }
    talk.message(4);
    talk.update(words.clone());
    assert_eq!(talk.session.as_deref(), Some("s"));
    for agent in ["kimi", "grok", "antigravity", "opencode", "muse"] {
        let mut talk = Talk::open(agent);
        assert_eq!(talk.session, None);
        talk.message(1);
        assert_eq!(talk.session.as_deref(), Some("s"), "{agent}");
        talk.answer(json!({"stopReason":"end_turn"}));
        talk.message(2);
    }
}

#[test]
fn a_session_without_an_id_did_not_open() {
    for answer in [
        json!({}),
        json!({"sessionId":" "}),
        json!({"sessionId":7}),
        Value::Null,
    ] {
        let mut talk = Talk::new(json!({"agent":"gemini"}));
        talk.hello(json!({}));
        let failure = agent("Gemini did not open a conversation.");
        assert_eq!(talk.answer(answer), [ended(failure.clone())]);
        assert_eq!(talk.message(1), [ended(failure), unread(1)]);
    }
}

/// The settings that the engine makes when an old conversation opens on the model `b` and the effort `high`.
fn set_back(mut open: Value, efforts: &[&str]) -> Vec<Value> {
    open["agent"] = "opencode".into();
    let choice = |id: &str, category: &str, now: &str, values: &[&str]| {
        let options: Vec<_> = values.iter().map(|v| json!({"value":v})).collect();
        json!({"id":id,"category":category,"currentValue":now,"options":options})
    };
    let options = json!([
        choice("model", "model", "b", &["a", "b"]),
        choice("effort", "thought_level", "high", efforts)
    ]);
    let mut talk = Talk::new(open);
    talk.hello(json!({"sessionCapabilities":{"resume":{}}}));
    talk.written();
    let mut set = Vec::new();
    let mut events = talk.answer(json!({"sessionId":"s","configOptions":options}));
    events.retain(|event| !matches!(event, Event::Models(_) | Event::Model(_)));
    while let Some(line) = talk.written().pop() {
        assert_eq!(line["method"], "session/set_config_option");
        set.push(line["params"]["value"].clone());
        events.extend(talk.answer(json!({})));
    }
    // Nobody chose the default, so nothing is said about it.
    assert_eq!(events, []);
    set
}

#[test]
fn an_old_conversation_goes_back_to_the_default() {
    let efforts = &["default", "high"];
    for (open, set) in [
        (
            json!({"resume":"s","first_model":"a"}),
            &["a", "default"][..],
        ),
        (json!({"resume":"s","first_model":"b"}), &["default"]),
        (json!({"resume":"s","first_model":"gone"}), &["default"]),
        (json!({"resume":"s"}), &["default"]),
        (
            json!({"resume":"s","first_model":"a","model":"b","effort":"high"}),
            &[],
        ),
        (json!({"first_model":"a"}), &[]),
    ] {
        assert_eq!(set_back(open.clone(), efforts), set, "{open}");
    }
    let open = json!({"resume":"s","first_model":"a"});
    assert_eq!(set_back(open, &["high", "low"]), ["a"]);
    // Many have no word for the default, only the effort that it is.
    for (own, set) in [("low", &["low"][..]), ("high", &[]), ("gone", &[])] {
        let open = json!({"resume":"s","own_effort":own});
        assert_eq!(set_back(open, &["high", "low"]), set, "{own}");
    }
    let open = json!({"resume":"s","own_effort":"low","effort":"high"});
    assert_eq!(set_back(open, &["high", "low"]), [""; 0]);
}

#[test]
fn a_default_that_the_agent_does_not_take_is_said() {
    let mut talk = Talk::new(json!({"agent":"grok","resume":"s","first_model":"a"}));
    talk.hello(json!({"sessionCapabilities":{"resume":{}}}));
    let models = json!({"currentModelId":"b","availableModels":[{"modelId":"a"},{"modelId":"b"}]});
    let efforts = json!([{"id":"e","category":"thought_level","currentValue":"high","options":[{"value":"default"}]}]);
    talk.answer(json!({"models":models,"configOptions":efforts}));
    assert_eq!(talk.lines.last().unwrap()["params"]["modelId"], "a");
    let mut refused = || talk.refuse(json!({"code":-32603,"message":"not today"}));
    assert_eq!(
        refused(),
        [said(1, true, "Grok did not take \"a\": not today")]
    );
    let effort = "Grok did not go back to its default effort: not today";
    assert_eq!(refused(), [said(2, true, effort)]);
}

#[test]
fn an_agent_that_waits_for_a_sign_in_is_given_up() {
    let asks = b"\x1b[2JPlease visit the following URL to authorize the application:\n";
    let signed_out = || {
        ended(Failure::SignedOut {
            command: "gemini".into(),
        })
    };
    let begin = |agent: &str| {
        let mut talk = Talk::new(json!({"agent":agent}));
        talk.message(1);
        talk
    };
    let mut talk = begin("gemini");
    assert_eq!(talk.raw(asks), [signed_out(), unread(1)]);
    assert_eq!(talk.raw(asks), []);
    // It takes what we write for the code that it waits for.
    talk.written();
    assert_eq!(talk.message(2), [signed_out(), unread(2)]);
    assert_eq!(talk.written(), [Value::Null; 0]);

    let mut talk = begin("gemini");
    talk.hello(json!({}));
    assert_eq!(talk.raw(asks), [signed_out(), unread(1)]);

    // Where it is not about the sign-in, or where the agent does not say it that way.
    let mut talk = begin("gemini");
    assert_eq!(talk.raw(b"Ignore file not found\n"), []);
    talk.hello(json!({}));
    assert_eq!(talk.answer(json!({"sessionId":"s"})), read(1));
    assert_eq!(talk.raw(asks), []);
    for agent in ["kimi", "grok", "antigravity", "opencode", "muse"] {
        assert_eq!(begin(agent).raw(asks), [], "{agent}");
    }
}

fn copy(name: &str) -> Talk {
    let mut talk = Talk::new(json!({"agent":name,"resume":"s","copy_of":"s"}));
    talk.message(1);
    talk.written();
    talk
}

#[test]
fn never_prompts_the_original_if_the_agent_can_copy() {
    for name in ["kimi", "opencode", "antigravity", "grok"] {
        if name != "grok" {
            let mut talk = copy(name);
            let events =
                talk.hello(json!({"loadSession":true,"sessionCapabilities":{"resume":{}}}));
            assert!(
                matches!(&events[0],Event::TurnEnded(Outcome::Failed(Failure::Agent{message})) if message.contains("copy"))
            );
            assert!(talk.written().is_empty());
        }
        for answer in [json!({}), json!({"sessionId":"s","newSessionId":"s"})] {
            let mut talk = copy(name);
            talk.hello(json!({"loadSession":true,"sessionCapabilities":{"fork":{},"resume":{}}}));
            assert_eq!(talk.written().len(), 1);
            let events = talk.answer(answer);
            assert!(
                matches!(&events[0],Event::TurnEnded(Outcome::Failed(Failure::Agent{message})) if message.contains("new session id"))
            );
            assert_eq!(events[1], unread(1));
            assert!(talk.written().is_empty());
        }
    }
}

#[test]
fn an_interrupt_during_a_fork_withdraws_the_prompt() {
    let mut talk = copy("opencode");
    talk.hello(json!({"sessionCapabilities":{"fork":{}}}));
    assert_eq!(talk.told(Command::Interrupt), [unread(1)]);
    talk.written();
    talk.answer(json!({"sessionId":"new"}));
    assert_eq!(talk.session.as_deref(), Some("new"));
    assert!(talk.written().is_empty());
    talk.message(2);
    assert_eq!(talk.session.as_deref(), Some("new"));
}

#[test]
fn a_missing_original_is_distinct_from_a_failed_fork() {
    for (name, missing) in [
        ("kimi", json!({"message":"Unknown sessionId"})),
        ("antigravity", json!({"code":-32002})),
        ("grok", json!({"code":-32603,"data":{"code":"not_found"}})),
        (
            "opencode",
            json!({"code":-32602,"message":"Invalid params: session not found: ses_1"}),
        ),
    ] {
        for (error, why) in [
            (missing, Failure::NoSession),
            (json!({"message":"busy"}), agent("busy")),
        ] {
            let mut talk = copy(name);
            talk.hello(json!({"loadSession":true,"sessionCapabilities":{"fork":{}}}));
            talk.written();
            assert_eq!(talk.refuse(error), [ended(why), unread(1)]);
            assert!(talk.written().is_empty());
        }
    }
}

#[test]
fn a_resume_answer_cannot_send_the_prompt_to_the_original() {
    let mut talk = Talk::new(json!({"agent":"opencode","resume":"new","copy_of":"s"}));
    talk.message(1);
    talk.hello(json!({"sessionCapabilities":{"resume":{}}}));
    assert_eq!(talk.written().last().unwrap()["method"], "session/resume");
    talk.answer(json!({"sessionId":"s"}));
    let prompt = talk.lines.last().unwrap();
    assert_eq!(prompt["method"], "session/prompt");
    assert_eq!(prompt["params"]["sessionId"], "new");
    assert_eq!(talk.session.as_deref(), Some("new"));
}

#[test]
fn muse_and_an_existing_copy_resume_directly() {
    for (name, id) in [("muse", "s"), ("grok", "new"), ("kimi", "new")] {
        let mut talk = Talk::new(json!({"agent":name,"resume":id,"copy_of":"s"}));
        talk.hello(json!({"sessionCapabilities":{"resume":{},"fork":{}}}));
        let line = talk.lines.last().unwrap();
        assert_eq!(line["method"], "session/resume");
        assert_eq!(line["params"]["sessionId"], id);
    }
}

#[test]
fn grok_session_new_reads_per_model_efforts_from_meta() {
    let level = |value: &str, default: bool| json!({"id":value,"value":value,"default":default});
    let session = |current_effort: &str| {
        json!({
            "sessionId": "s",
            "models": {
                "currentModelId": "grok-4.7",
                "availableModels": [
                    {
                        "modelId": "grok-4.7",
                        "name": "Grok 4.7",
                        "_meta": {
                            "supportsReasoningEffort": true,
                            "reasoningEffort": current_effort,
                            "reasoningEfforts": [level("xhigh", false), level("high", true), level("low", false)]
                        }
                    },
                    {
                        "modelId": "grok-4.6",
                        "name": "Grok 4.6",
                        "_meta": {
                            "supportsReasoningEffort": true,
                            "reasoningEffort": "high",
                            "reasoningEfforts": [level("xhigh", false), level("high", true), level("low", false)]
                        }
                    },
                    {
                        "modelId": "grok-4.5",
                        "name": "Grok 4.5",
                        "_meta": {
                            "supportsReasoningEffort": true,
                            "reasoningEffort": "high",
                            "reasoningEfforts": [level("high", true), level("low", false)]
                        }
                    },
                    {
                        "modelId": "grok-plain",
                        "name": "Grok Plain",
                        "_meta": { "supportsReasoningEffort": false }
                    }
                ]
            },
            "configOptions": [
                {
                    "id": "model",
                    "category": "model",
                    "currentValue": "grok-4.7",
                    "options": [
                        {"value":"grok-4.7","name":"Grok 4.7"},
                        {"value":"grok-4.6","name":"Grok 4.6"},
                        {"value":"grok-4.5","name":"Grok 4.5"},
                        {"value":"grok-plain","name":"Grok Plain"}
                    ]
                },
                {
                    "id": "reasoning_effort",
                    "category": "thought_level",
                    "currentValue": current_effort,
                    "options": [{"value":"xhigh"},{"value":"high"},{"value":"low"}]
                }
            ]
        })
    };
    let model = |id: &str, name: &str, efforts: &[&str], effort: Option<&str>| Model {
        id: id.into(),
        name: name.into(),
        efforts: efforts.iter().map(|e| (*e).into()).collect(),
        efforts_later: false,
        effort: effort.map(str::to_owned),
        ultracode: false,
    };

    // With a global override ("xhigh" != grok-4.7's default "high"), models that support it inherit
    // account.effort (effort: None), while grok-4.5 keeps its own "high" fallback.
    let mut talk = Talk::new(json!({"agent":"grok"}));
    talk.hello(json!({}));
    assert_eq!(
        talk.answer(session("xhigh")),
        [Event::Models(vec![
            model(
                "grok-4.7",
                "Grok 4.7",
                &["xhigh", "high", "low"],
                Some("xhigh")
            ),
            model("grok-4.6", "Grok 4.6", &["xhigh", "high", "low"], None),
            model("grok-4.5", "Grok 4.5", &["high", "low"], Some("high")),
            model("grok-plain", "Grok Plain", &[], None),
        ])]
    );

    // Without a global override ("high" == grok-4.7's default "high"), each model keeps its own.
    let mut talk = Talk::new(json!({"agent":"grok"}));
    talk.hello(json!({}));
    assert_eq!(
        talk.answer(session("high")),
        [Event::Models(vec![
            model(
                "grok-4.7",
                "Grok 4.7",
                &["xhigh", "high", "low"],
                Some("high")
            ),
            model(
                "grok-4.6",
                "Grok 4.6",
                &["xhigh", "high", "low"],
                Some("high")
            ),
            model("grok-4.5", "Grok 4.5", &["high", "low"], Some("high")),
            model("grok-plain", "Grok Plain", &[], None),
        ])]
    );

    // A saved session from an older build without `model_efforts` or `catalog_efforts` still restores cleanly.
    let mut saved = common::wire(&json!({"agent":"grok"})).save().unwrap();
    saved["offer"]
        .as_object_mut()
        .unwrap()
        .remove("model_efforts");
    saved.as_object_mut().unwrap().remove("catalog_efforts");
    let engine = bc_engine_acp::engines()
        .into_iter()
        .find(|e| e.name() == "grok")
        .unwrap();
    assert!(engine.restore(saved).is_ok());
}
