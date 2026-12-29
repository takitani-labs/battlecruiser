#![cfg(test)]

mod common;

use bc_engine::{Command, Cx, Event, Image, Key, Protocol};
use bc_proto::{Answer, Ask, Content, Failure, Mode, Model, Notice, Outcome, RequestId, Status};
use serde_json::{Value, json};

fn send(wire: &mut dyn Protocol, command: Command) -> Value {
    let mut cx = Cx::default();
    wire.command(command, &mut cx);
    assert!(cx.events.is_empty());
    assert_eq!(cx.lines.len(), 1);
    assert!(!cx.lines[0].contains('\n'));
    serde_json::from_str(&cx.lines[0]).unwrap()
}

fn line(wire: &mut dyn Protocol, frame: Value) -> Vec<Event> {
    let mut cx = Cx::default();
    wire.line(&serde_json::to_vec(&frame).unwrap(), &mut cx);
    assert!(cx.lines.is_empty());
    cx.events
}

fn reply(id: &Value, body: Value) -> Value {
    json!({"type":"control_response","response":{"subtype":"success","request_id":id,"response":body}})
}

fn message(wire: &mut dyn Protocol, id: u128) -> RequestId {
    let request = RequestId::from_u128(id);
    let text = "/src/foo\nnext";
    let sent = send(
        wire,
        Command::Message {
            request,
            history: None,
            text: text.into(),
            pictures: vec![],
        },
    );
    assert_eq!(
        sent,
        json!({"type":"user","uuid":request,"message":{"role":"user","content":[{"type":"text","text":text}]},"parent_tool_use_id":null})
    );
    request
}

fn lifecycle(request: RequestId, state: &str) -> Value {
    json!({"type":"command_lifecycle","command_uuid":request,"state":state})
}

#[test]
fn messages_can_precede_the_model_list_and_overflow_models_stay() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    let mut cx = Cx::default();
    w.open(&mut cx);
    assert_eq!(cx.lines.len(), 1);
    let init: Value = serde_json::from_str(&cx.lines[0]).unwrap();
    assert_eq!(init["request"], json!({"subtype":"initialize"}));
    let id = message(w, 1);
    let models = json!({"account":{"tokenSource":"apiKeyHelper"},"models":[
        {"value":"default","displayName":"Default"},
        {"value":"latest","displayName":"New","description":"New 1.2 · Running","supportedEffortLevels":["low","high"]},
        {"value":"old","displayName":"Old","description":"Use Old · x","overflow":true}
    ]});
    assert_eq!(
        line(w, reply(&init["request_id"], models)),
        [Event::Models(vec![
            Model {
                id: "latest".into(),
                name: "New 1.2".into(),
                efforts: vec!["low".into(), "high".into()],
                efforts_later: false,
                effort: None,
                ultracode: false,
            },
            Model {
                id: "old".into(),
                name: "Old".into(),
                efforts: vec![],
                efforts_later: false,
                effort: None,
                ultracode: false,
            },
        ])]
    );
    assert_eq!(
        line(w, lifecycle(id, "started")),
        [Event::TurnStarted { by_agent: false }, Event::Read(id)]
    );
    assert_eq!(
        line(
            w,
            json!({"type":"result","subtype":"success","is_error":true,"api_error_status":401,"errors":["bad helper"]})
        ),
        [Event::TurnEnded(Outcome::Failed(Failure::Agent {
            message: "bad helper".into()
        }))]
    );
}

#[test]
fn take_back_and_interrupt_replies_settle_each_message_once() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    let read = message(w, 1);
    let waiting = message(w, 2);
    assert_eq!(
        line(w, lifecycle(read, "started")),
        [Event::TurnStarted { by_agent: false }, Event::Read(read)]
    );
    let too_late = send(w, Command::TakeBack(read));
    let early = send(w, Command::TakeBack(waiting));
    assert_eq!(
        early["request"],
        json!({"subtype":"cancel_async_message","message_uuid":waiting})
    );
    assert_eq!(
        line(
            w,
            reply(
                &early["request_id"],
                json!({"cancelled":true,"message_uuid":waiting})
            )
        ),
        [Event::Unread(waiting)]
    );
    assert!(
        line(
            w,
            reply(&too_late["request_id"], json!({"cancelled":false}))
        )
        .is_empty()
    );
    assert!(line(w, lifecycle(waiting, "started")).is_empty());
    let a = message(w, 3);
    let b = message(w, 4);
    let interrupt = send(w, Command::Interrupt);
    assert_eq!(
        interrupt["request"],
        json!({"subtype":"interrupt","cancel_queued":true})
    );
    assert_eq!(
        line(
            w,
            reply(&interrupt["request_id"], json!({"cancelled":[a,b,read]}))
        ),
        [Event::Unread(a), Event::Unread(b)]
    );
    for id in [a, b, read, waiting] {
        assert!(line(w, lifecycle(id, "cancelled")).is_empty());
    }
    for (n, state) in (5..).zip(["completed", "refused", "discarded", "cancelled"]) {
        let id = message(w, n);
        assert_eq!(line(w, lifecycle(id, state)), [Event::Unread(id)]);
        assert!(line(w, lifecycle(id, "started")).is_empty());
    }
}

#[test]
fn question_choices_and_own_words_keep_the_original_input() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    let input = json!({"extra":{"field":true},"questions":[
        {"header":"Pick","question":"Which?","multiSelect":true,"options":[
            {"label":"A","description":"one","preview":"a sample"},{"label":"B","description":"two"}]},
        {"header":"Other","question":"Anything else?","options":[{"label":"No"}]}
    ]});
    for (ask, answer) in [
        (
            "one",
            Answer::Choices(vec![
                vec!["A".into(), "B".into()],
                vec!["my words\nin full".into()],
            ]),
        ),
        ("two", Answer::Deny),
        ("three", Answer::Allow),
    ] {
        let events = line(
            w,
            json!({"type":"control_request","request_id":ask,"request":{
            "subtype":"can_use_tool","tool_name":"AskUserQuestion","input":input}}),
        );
        assert!(
            matches!(events.as_slice(),[Event::Asked{what:Ask::Questions(q),..}] if q[0].multi && q[0].choices[0].preview.as_deref()==Some("a sample"))
        );
        let response = send(
            w,
            Command::Answer {
                ask: ask.into(),
                answer,
            },
        );
        let body = &response["response"]["response"];
        if ask == "one" {
            let mut expected = input.clone();
            expected["answers"] = json!({"Which?":"A, B","Anything else?":"my words\nin full"});
            assert_eq!(*body, json!({"behavior":"allow","updatedInput":expected}));
        } else {
            assert_eq!(
                *body,
                json!({"behavior":"deny","message":"The user chose not to answer."})
            );
        }
    }
}

#[test]
fn approvals_keep_the_first_input_and_require_allow() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    let request = |command: &str| {
        json!({"type":"control_request","request_id":"run","request":{
            "subtype":"can_use_tool","tool_name":"Bash","input":{"command":command}}})
    };
    for (answer, expected) in [
        (
            Answer::Allow,
            json!({"behavior":"allow","updatedInput":{"command":"first"}}),
        ),
        (
            Answer::Choices(vec![]),
            json!({"behavior":"deny","message":"The user denied this."}),
        ),
    ] {
        line(w, request("first"));
        assert!(line(w, request("second")).is_empty());
        let response = send(
            w,
            Command::Answer {
                ask: "run".into(),
                answer,
            },
        );
        assert_eq!(response["response"]["response"], expected);
    }
}

#[test]
fn edit_approval_can_be_withdrawn_and_unknown_requests_get_an_error() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    let events = line(
        w,
        json!({"type":"control_request","request_id":"edit","request":{
        "subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"/path/file"},"description":"create"}}),
    );
    assert_eq!(
        events,
        [Event::Asked {
            ask: "edit".into(),
            what: Ask::Approval {
                title: "Edit file".into(),
                subject: "/path/file".into(),
                reason: "create".into()
            }
        }]
    );
    let cancel = json!({"type":"control_cancel_request","request_id":"edit"});
    assert_eq!(
        line(w, cancel.clone()),
        [Event::AskWithdrawn("edit".into())]
    );
    assert!(line(w, cancel).is_empty());
    let mut cx = Cx::default();
    w.command(
        Command::Answer {
            ask: "edit".into(),
            answer: Answer::Allow,
        },
        &mut cx,
    );
    assert!(cx.lines.is_empty());
    w.line(
        br#"{"type":"control_request","request_id":"future","request":{"subtype":"new"}}"#,
        &mut cx,
    );
    let sent: Value = serde_json::from_str(&cx.lines[0]).unwrap();
    assert_eq!(sent["response"]["request_id"], "future");
    assert_eq!(sent["response"]["subtype"], "error");
}

#[test]
fn interleaved_lanes_match_by_message_index_and_kind() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    line(
        w,
        json!({"type":"assistant","message":{"id":"first","content":[{"type":"tool_use","id":"a","name":"Task","input":{}}]}}),
    );
    for parent in [Value::Null, json!("a")] {
        for event in [
            json!({"type":"message_start","message":{"id":"m"}}),
            json!({"type":"content_block_start","index":7,"content_block":{"type":"text","text":"  "}}),
            json!({"type":"content_block_delta","index":3,"delta":{"type":"text_delta","text":"wrong"}}),
            json!({"type":"content_block_stop","index":4}),
        ] {
            assert!(
                line(
                    w,
                    json!({"type":"stream_event","parent_tool_use_id":parent,"event":event})
                )
                .is_empty()
            );
        }
        let events = line(
            w,
            json!({"type":"stream_event","parent_tool_use_id":parent,"event":{
            "type":"content_block_delta","index":7,"delta":{"type":"text_delta","text":"draft"}}}),
        );
        assert!(
            matches!(events.as_slice(),[Event::Item{content:Content::Text(t),..}] if t=="  draft")
        );
    }
    let events = line(
        w,
        json!({"type":"assistant","parent_tool_use_id":"a","message":{"id":"m","content":[{"type":"text","text":"edited"}]}}),
    );
    assert!(
        matches!(events.as_slice(),[Event::Item{key:Key(3),parent:Some(Key(1)),status:Status::Done,content:Content::Text(t),..}] if t=="edited")
    );
    let events = line(
        w,
        json!({"type":"assistant","message":{"id":"other","content":[{"type":"text","text":"replacement"}]}}),
    );
    assert!(matches!(
        events.as_slice(),
        [
            Event::Removed(Key(2)),
            Event::Item {
                key: Key(4),
                parent: None,
                ..
            }
        ]
    ));
}

#[test]
fn an_agent_whose_task_started_first_is_there_once() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    let events = line(
        w,
        json!({"type":"system","subtype":"task_started","task_id":"t","tool_use_id":"a","task_type":"local_agent"}),
    );
    assert!(matches!(
        events.as_slice(),
        [Event::Item { key: Key(1), .. }]
    ));
    let block = json!({"type":"tool_use","id":"a","name":"Agent","input":{}});
    for event in [
        json!({"type":"message_start","message":{"id":"m"}}),
        json!({"type":"content_block_start","index":0,"content_block":block}),
    ] {
        line(w, json!({"type":"stream_event","event":event}));
    }
    let events = line(
        w,
        json!({"type":"assistant","message":{"id":"m","content":[block]}}),
    );
    assert_eq!(events, [Event::Removed(Key(2))]);
}

#[test]
fn error_details_are_per_turn_and_reset_timestamps_cannot_overflow() {
    let mut wire = common::wire();
    for (ty, name) in [
        ("seven_day", "weekly limit"),
        ("seven_day_opus", "weekly Opus limit"),
        ("other", "usage limit"),
    ] {
        let w = wire.as_mut();
        assert!(line(w,json!({"type":"assistant","is_api_error_message":true,"api_error":"usage_limit_reached",
            "api_error_params":{"rate_limit_info":{"rateLimitType":ty,"resetsAt":i64::MAX}},
            "message":{"model":"<synthetic>","content":[]}})).is_empty());
        assert_eq!(
            line(w, json!({"type":"result","subtype":"error"})),
            [Event::TurnEnded(Outcome::Failed(Failure::Limit {
                name: name.into(),
                until: None
            }))]
        );
        assert_eq!(
            line(w, json!({"type":"result","subtype":"other"})),
            [Event::TurnEnded(Outcome::Failed(Failure::Agent {
                message: "other".into()
            }))]
        );
    }
}

#[test]
fn notices_keep_the_agents_words_and_ignore_empty_messages() {
    use bc_proto::Notice;
    let mut wire = common::wire();
    let w = wire.as_mut();
    for (subtype, level, warning) in [
        ("informational", "warning", true),
        ("local_command_output", "info", false),
        ("model_refusal_fallback", "error", true),
    ] {
        let events = line(
            w,
            json!({"type":"system","subtype":subtype,"level":level,"content":"first\nsecond"}),
        );
        assert!(matches!(events.as_slice(),[Event::Item{status:Status::Done,
            content:Content::Notice(Notice::Said{warning:flag,text}),..}] if *flag==warning && text=="first\nsecond"));
    }
    for value in [
        json!({"type":"system","subtype":"informational","content":""}),
        json!({"type":"system","subtype":"hook_response","content":"ignore"}),
        json!({"type":"system","subtype":"permission_denied","content":"ignore"}),
        json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected"}}),
        json!({"type":"user","message":{"content":[{"type":"text","text":"ignore"}]}}),
    ] {
        assert!(line(w, value).is_empty());
    }
    let events = line(
        w,
        json!({"type":"assistant","message":{"model":"<synthetic>",
        "content":[{"type":"text","text":"a\nb"},{"type":"text","text":"c"}]}}),
    );
    assert!(
        matches!(events.as_slice(),[Event::Item{key:Key(4),content:Content::Notice(
        Notice::Said{warning:false,text}),..}] if text=="a\nb\nc")
    );
}

#[test]
fn half_an_emoji_does_not_lose_its_line() {
    let mut wire = common::wire();
    let mut raw = |line: &str| {
        let mut cx = Cx::default();
        wire.line(line.as_bytes(), &mut cx);
        cx.events
    };
    raw(r#"{"type":"system","subtype":"status","status":"requesting"}"#);
    let events = raw(
        r#"{"type":"assistant","message":{"id":"m","content":[{"type":"text","text":"\ud83d\ude00 \\ud83d \ude00 \ud83d\ud83d\ude00 \ud83d"}]}}"#,
    );
    let whole = "\u{1f600} \\ud83d \u{fffd} \u{fffd}\u{1f600} \u{fffd}";
    assert!(
        events.iter().any(|e| matches!(
            e,
            Event::Item { content: Content::Text(t), .. } if t == whole
        )),
        "{events:?}"
    );
    assert_eq!(
        raw(r#"{"type":"result","subtype":"success","is_error":false,"result":"cut \ud83d"}"#),
        [Event::TurnEnded(Outcome::Completed)]
    );
    assert_eq!(raw(r#"{"type":"result","result":"\ud83"#), []);
}

#[test]
fn user_lines_put_pictures_first_and_keep_the_command_last() {
    let png = Image {
        media_type: "image/png",
        base64: "iVBORw0KGgo=".into(),
    };
    let jpeg = Image {
        media_type: "image/jpeg",
        base64: "/9j/".into(),
    };
    let a = r#"{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgo="}}"#;
    let b =
        r#"{"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"/9j/"}}"#;
    let words = r#"{"type":"text","text":"look\nhere"}"#;
    let blank = r#"{"type":"text","text":" \t\n"}"#;
    let compact = r#"{"type":"text","text":"/compact"}"#;
    for (pictures, text, expected) in [
        (vec![jpeg, png.clone()], "look\nhere", vec![b, a, words]),
        (vec![png.clone()], "", vec![a]),
        (vec![png.clone()], " \t\n", vec![a]),
        (vec![png], "/compact", vec![a, compact]),
        (vec![], "look\nhere", vec![words]),
        (vec![], " \t\n", vec![blank]),
        (vec![], "", vec![r#"{"type":"text","text":""}"#]),
    ] {
        let mut cx = Cx::default();
        common::wire().command(
            Command::Message {
                request: RequestId::from_u128(1),
                history: None,
                text: text.into(),
                pictures,
            },
            &mut cx,
        );
        let head = r#"{"type":"user","uuid":"00000000-0000-0000-0000-000000000001","parent_tool_use_id":null,"message":{"role":"user","content":["#;
        assert_eq!(cx.lines, [format!("{head}{}]}}}}", expected.join(","))]);
        assert!(cx.events.is_empty());
    }
}

#[test]
fn a_removed_picture_warns_once_and_never_supplies_an_error_hint() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    let removed = json!({"type":"assistant","is_api_error_message":true,"api_error":"media_removed",
        "message":{"model":"<synthetic>","content":[]}});
    let id = message(w, 1);
    line(w, lifecycle(id, "started"));
    assert!(matches!(line(w, removed.clone()).as_slice(), [Event::Item {
        parent: None, status: Status::Done, content: Content::Notice(bc_proto::Notice::Said {
            warning: true, text
        }), ..
    }] if text.contains("picture")));
    let ends_without_a_hint = |w: &mut dyn Protocol| {
        let end = json!({"type":"result","subtype":"error","terminal_reason":"disconnected"});
        let message = "disconnected".into();
        let failed = Outcome::Failed(Failure::Agent { message });
        assert_eq!(line(w, end), [Event::TurnEnded(failed)]);
    };
    ends_without_a_hint(w);
    let id = message(w, 2);
    line(w, lifecycle(id, "started"));
    assert!(line(w, removed).is_empty());
    ends_without_a_hint(w);
    assert!(
        line(
            w,
            json!({"type":"assistant","is_api_error_message":true,
        "api_error":"usage_limit_reached","message":{"content":[]}})
        )
        .is_empty()
    );
    assert_eq!(
        line(w, json!({"type":"result","subtype":"error"})),
        [Event::TurnEnded(Outcome::Failed(Failure::Limit {
            name: "usage limit".into(),
            until: None
        }))]
    );
}

#[test]
fn a_login_that_ran_out_is_no_other_error() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    let id = message(w, 1);
    line(w, lifecycle(id, "started"));
    let words = "Failed to authenticate: this login reached its time limit and cannot be renewed.";
    let said = json!({"type":"assistant","is_api_error_message":true,"error":"authentication_failed",
        "message":{"model":"<synthetic>","content":[{"type":"text","text":words}]}});
    assert!(line(w, said).is_empty());
    let end = json!({"type":"result","subtype":"success","is_error":true,"api_error_status":null,"result":words});
    let events = line(w, end);
    let [Event::TurnEnded(Outcome::Failed(Failure::SignedOut { command }))] = &events[..] else {
        panic!("{events:?}")
    };
    assert!(command.ends_with("claude auth login"));
}

#[test]
fn the_mode_is_the_one_that_claude_says_it_runs_in() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    let mut init = |mode: Value| {
        let mut events = line(
            w,
            json!({"type":"system","subtype":"init","session_id":"s","permissionMode":mode}),
        );
        events.retain(|event| !matches!(event, Event::Session(_)));
        events
    };
    let mode = |name: &str, full| {
        let name = name.into();
        [Event::Mode(Mode { name, full })]
    };
    assert_eq!(init(json!("acceptEdits")), mode("accept edits", false));
    assert_eq!(init(json!("acceptEdits")), []);
    for unsaid in [json!(null), json!(""), json!(4)] {
        assert_eq!(init(unsaid), []);
    }
    let full = mode("bypass permissions", true);
    assert_eq!(init(json!("bypassPermissions")), full);
}

#[test]
fn claude_reports_the_actual_mode_and_warns_if_it_differs_from_the_choice() {
    for (runs_in, told) in [
        ("auto", None),
        (
            "default",
            Some("Claude runs in the mode \"default\", not in \"auto\"."),
        ),
    ] {
        let mut wire = common::wire_in(Some("auto"));
        let init =
            json!({"type":"system","subtype":"init","session_id":"s","permissionMode":runs_in});
        let mut events = line(wire.as_mut(), init);
        events.retain(|event| !matches!(event, Event::Session(_)));
        assert!(
            matches!(events.remove(0), Event::Mode(mode) if mode.name == runs_in && !mode.full)
        );
        let said: Vec<_> = events
            .iter()
            .map(|event| match event {
                Event::Item {
                    content:
                        Content::Notice(Notice::Said {
                            warning: true,
                            text,
                        }),
                    ..
                } => &**text,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(said, told.into_iter().collect::<Vec<_>>());
    }
}
