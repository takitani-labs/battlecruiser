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
