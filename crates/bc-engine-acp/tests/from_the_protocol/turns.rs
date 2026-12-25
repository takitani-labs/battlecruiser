use crate::*;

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
    let call = json!({"sessionUpdate":"tool_call","toolCallId":"c","title":"ls","kind":"execute"});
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
    let signed_out = |command: &str| Failure::SignedOut {
        command: command.into(),
    };
    for (name, error, failure) in [
        (
            "grok",
            json!({"code":-32000,"message":"Authentication required: go and sign in"}),
            signed_out("grok login"),
        ),
        // The code is the first that is free, and programs use it for anything.
        (
            "grok",
            json!({"code":-32000,"message":"disk full"}),
            agent("disk full"),
        ),
        (
            "grok",
            json!({"code":-32603,"message":"407 Proxy Authentication Required"}),
            agent("407 Proxy Authentication Required"),
        ),
        (
            // What its program says when nobody signed in at the page that it opened.
            "gemini",
            json!({"code":-32000,"message":"Authentication timed out after 5 minutes."}),
            signed_out("gemini"),
        ),
        (
            "gemini",
            json!({"code":-32000,"message":"Failed to open browser: spawn xdg-open ENOENT"}),
            signed_out("gemini"),
        ),
        (
            "gemini",
            json!({"code":500,"message":"disk quota exceeded"}),
            agent("disk quota exceeded"),
        ),
        (
            "gemini",
            json!({"code":429,"message":"It resets at 2026-01-02T03:04:05Z."}),
            limit(Some(1_767_323_045_000)),
        ),
        (
            "gemini",
            json!({"code":429,"message":"x","data":{"reset":"99999-01-01T00:00:00Z"}}),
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
