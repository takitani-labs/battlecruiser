#![cfg(test)]

mod common;

use bc_engine::{Command, Cx, Engine, Event, Image, Key, NewPart, Protocol};
use bc_engine_codex::Codex;
use bc_proto::{
    Answer, Ask, Choice, Content, Failure, Mode, Notice, Outcome, Question, Quota, RequestId, Sort,
    Status, Used,
};
use serde_json::{Value, json};
use std::path::Path;

fn spec() -> bc_engine::Spec {
    common::spec(Path::new("/home/me"))
}

fn resumed() -> bc_engine::Spec {
    bc_engine::Spec {
        resume: Some("main".into()),
        copy_of: None,
        ..spec()
    }
}

fn split(cx: Cx) -> (Vec<Event>, Vec<Value>) {
    let lines = cx.lines.iter().map(|l| serde_json::from_str(l).unwrap());
    (cx.events, lines.collect())
}

fn tell(wire: &mut dyn Protocol, command: Command) -> (Vec<Event>, Vec<Value>) {
    let mut cx = Cx::default();
    wire.command(command, &mut cx);
    split(cx)
}

fn line(wire: &mut dyn Protocol, frame: Value) -> (Vec<Event>, Vec<Value>) {
    let mut cx = Cx::default();
    wire.line(&serde_json::to_vec(&frame).unwrap(), &mut cx);
    split(cx)
}

/// A line that Codex gets no answer to.
fn hear(wire: &mut dyn Protocol, frame: Value) -> Vec<Event> {
    let (events, lines) = line(wire, frame);
    assert!(lines.is_empty(), "{lines:?}");
    events
}

fn note(method: &str, mut params: Value) -> Value {
    if params["threadId"].is_null() {
        params["threadId"] = "main".into();
    }
    json!({"method":method,"params":params})
}

fn message(id: u128) -> Command {
    Command::Message {
        request: RequestId::from_u128(id),
        history: None,
        text: format!("Message {id}"),
        pictures: vec![],
    }
}

/// Sends it and gives back the number of the call.
fn send(wire: &mut dyn Protocol, id: u128) -> Value {
    let (events, lines) = tell(wire, message(id));
    assert!(events.iter().all(|e| *e == ours()));
    assert_eq!(lines.len(), 1);
    let params = json!({
        "threadId":"main",
        "input":[{"type":"text","text":format!("Message {id}")}],
        "clientUserMessageId":RequestId::from_u128(id)
    });
    assert_eq!(lines[0]["method"], "turn/start");
    assert_eq!(lines[0]["params"], params);
    lines[0]["id"].clone()
}

fn accepted(call: &Value, turn: &str) -> Value {
    json!({"id":call,"result":{"turn":{"id":turn,"status":"inProgress"}}})
}

fn started(turn: &str) -> Value {
    note(
        "turn/started",
        json!({"turn":{"id":turn,"status":"inProgress"}}),
    )
}

fn ended(turn: &str, status: &str) -> Value {
    note(
        "turn/completed",
        json!({"turn":{"id":turn,"status":status}}),
    )
}

fn read(id: u128) -> Value {
    let item =
        json!({"type":"userMessage","id":format!("m{id}"),"clientId":RequestId::from_u128(id)});
    note("item/started", json!({"item":item}))
}

fn item(done: bool, item: Value) -> Value {
    let method = if done {
        "item/completed"
    } else {
        "item/started"
    };
    note(method, json!({"item":item}))
}

const BEGUN: Event = Event::TurnStarted { by_agent: false };

fn is_read(id: u128) -> Event {
    Event::Read(RequestId::from_u128(id))
}

fn ours() -> Event {
    Event::Session("main".into())
}

fn unread(id: u128) -> Event {
    Event::Unread(RequestId::from_u128(id))
}

/// A turn called "one" that has read message 1.
fn in_turn() -> Box<dyn Protocol> {
    let mut wire = common::opened(spec());
    let w = wire.as_mut();
    let call = send(w, 1);
    assert_eq!(hear(w, accepted(&call, "one")), []);
    assert_eq!(hear(w, started("one")), [BEGUN]);
    assert_eq!(hear(w, read(1)), [is_read(1)]);
    wire
}

#[test]
fn messages_wait_for_the_conversation_and_can_be_taken_back_until_then() {
    let mut wire = common::wire(spec());
    let w = wire.as_mut();
    let mut cx = Cx::default();
    w.open(&mut cx);
    for id in 1..=3 {
        assert_eq!(tell(w, message(id)), (vec![], vec![]));
    }
    assert_eq!(
        tell(w, Command::TakeBack(RequestId::from_u128(2))),
        (vec![unread(2)], vec![])
    );
    line(w, json!({"id":1,"result":{}}));
    let opened =
        json!({"thread":{"id":"main"},"sandbox":{"type":"workspaceWrite","writableRoots":[]}});
    let (mut events, lines) = line(w, json!({"id":3,"result":opened}));
    let name = "workspace write".into();
    assert_eq!(events.remove(0), Event::Mode(Mode { name, full: false }));
    assert_eq!(events, [ours()]);
    let sent = lines.iter().map(|l| &l["params"]["input"][0]["text"]);
    assert_eq!(sent.collect::<Vec<_>>(), ["Message 1", "Message 3"]);

    let mut wire = common::wire(spec());
    let w = wire.as_mut();
    w.open(&mut Cx::default());
    tell(w, message(1));
    tell(w, message(2));
    assert_eq!(
        tell(w, Command::Interrupt),
        (vec![unread(1), unread(2)], vec![])
    );
    // Another process could not open what has no message.
    line(w, json!({"id":1,"result":{}}));
    assert_eq!(
        hear(w, json!({"id":3,"result":{"thread":{"id":"main"}}})),
        []
    );
    assert_eq!(tell(w, message(3)).0, [ours()]);
    assert_eq!(tell(w, message(4)).0, []);
}

#[test]
fn a_message_that_codex_has_cannot_be_taken_back() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let take = |id| Command::TakeBack(RequestId::from_u128(id));
    assert_eq!(tell(w, take(1)), (vec![], vec![]));
    let call = send(w, 2);
    assert_eq!(tell(w, take(2)), (vec![], vec![]));
    hear(w, accepted(&call, "one"));
    assert_eq!(tell(w, take(2)), (vec![], vec![]));
    // It is settled all the same: Codex reads it, or the turn ends first.
    send(w, 3);
    assert_eq!(hear(w, read(2)), [is_read(2)]);
    assert_eq!(hear(w, read(2)), []);
    let call = json!(6);
    hear(w, accepted(&call, "one"));
    assert_eq!(
        hear(w, ended("one", "completed")),
        [unread(3), Event::TurnEnded(Outcome::Completed)]
    );
}

#[test]
fn a_stop_gives_back_what_was_not_read() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let two = send(w, 2);
    hear(w, accepted(&two, "one"));
    let three = send(w, 3);
    let (events, lines) = tell(w, Command::Interrupt);
    assert_eq!(events, []);
    assert_eq!(lines[0]["method"], "turn/interrupt");
    // The third may be in a turn that Codex has not told about.
    assert_eq!(lines[0]["params"], json!({"threadId":"main","turnId":""}));
    assert_eq!(
        hear(w, ended("one", "interrupted")),
        [unread(2), Event::TurnEnded(Outcome::Stopped)]
    );
    assert_eq!(hear(w, accepted(&three, "one")), [unread(3)]);
    assert_eq!(tell(w, Command::Interrupt), (vec![], vec![]));
}

#[test]
fn a_stop_before_the_turn_has_an_id() {
    let mut wire = common::opened(spec());
    let w = wire.as_mut();
    let call = send(w, 1);
    let (_, lines) = tell(w, Command::Interrupt);
    assert_eq!(lines[0]["params"], json!({"threadId":"main","turnId":""}));
    hear(w, accepted(&call, "one"));
    // Codex can end it without having said that it began.
    assert_eq!(hear(w, ended("one", "interrupted")), [unread(1)]);

    let call = send(w, 2);
    assert_eq!(hear(w, accepted(&call, "two")), []);
    assert_eq!(hear(w, started("two")), [BEGUN]);
    let (_, lines) = tell(w, Command::Interrupt);
    assert_eq!(
        lines[0]["params"],
        json!({"threadId":"main","turnId":"two"})
    );
}

#[test]
fn a_session_that_does_not_open_says_why() {
    let agent = |text: &str| Failure::Agent {
        message: text.into(),
    };
    for (at, text, failure) in [
        (1, "Not initialized", agent("Not initialized")),
        (3, "no rollout found for thread id x", Failure::NoSession),
        (
            3,
            "failed to resolve rollout path `/home/me/x.jsonl`: file does not exist",
            Failure::NoSession,
        ),
        (
            3,
            "failed to resolve rollout path `/home/me/x.jsonl`: permission denied",
            agent("failed to resolve rollout path `/home/me/x.jsonl`: permission denied"),
        ),
        (3, "Not now", agent("Not now")),
        (
            3,
            "failed to load configuration: /home/me/c.toml:1:7: invalid type: string \"TOKEN=x\", expected a map",
            agent("Codex cannot read the settings of this account."),
        ),
    ] {
        let mut wire = common::wire(resumed());
        let w = wire.as_mut();
        w.open(&mut Cx::default());
        tell(w, message(1));
        if at == 3 {
            line(w, json!({"id":1,"result":{}}));
        }
        let error = json!({"id":at,"error":{"code":-32600,"message":text}});
        let failed = Event::TurnEnded(Outcome::Failed(failure));
        assert_eq!(hear(w, error), [failed.clone(), unread(1)]);
        // The person can have stopped by then and write again, and nothing else would say why nobody answers.
        assert_eq!(tell(w, message(2)), (vec![failed, unread(2)], vec![]));
    }
    let mut wire = common::opened(spec());
    let w = wire.as_mut();
    let call = send(w, 1);
    assert_eq!(
        hear(w, json!({"id":call,"error":{"message":"No input"}})),
        [
            Event::TurnEnded(Outcome::Failed(agent("No input"))),
            unread(1)
        ]
    );
}

#[test]
fn a_message_refused_before_the_turn_of_another_leaves_that_one_alone() {
    let refused = |call| json!({"id":call,"error":{"message":"No"}});
    let mut wire = common::opened(spec());
    let w = wire.as_mut();
    let (first, second) = (send(w, 1), send(w, 2));
    assert_eq!(hear(w, accepted(&first, "one")), []);
    assert_eq!(hear(w, refused(second)), [unread(2)]);
    assert_eq!(hear(w, started("one")), [BEGUN]);

    let mut wire = common::opened(spec());
    let w = wire.as_mut();
    let (first, second) = (send(w, 1), send(w, 2));
    assert_eq!(hear(w, refused(first)), [unread(1)]);
    let message = "No".into();
    let failed = Event::TurnEnded(Outcome::Failed(Failure::Agent { message }));
    assert_eq!(hear(w, refused(second)), [failed, unread(2)]);
}

#[test]
fn a_message_refused_during_a_turn_leaves_the_turn_alone() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let call = send(w, 2);
    assert_eq!(
        hear(w, json!({"id":call,"error":{"message":"No"}})),
        [unread(2)]
    );
    assert_eq!(
        hear(w, ended("one", "completed")),
        [Event::TurnEnded(Outcome::Completed)]
    );
}

fn says(id: u128, text: &str) -> Command {
    Command::Message {
        request: RequestId::from_u128(id),
        history: None,
        text: text.into(),
        pictures: vec![],
    }
}

fn inputs(lines: &[Value]) -> Vec<Value> {
    assert!(lines.iter().all(|l| l["method"] == "turn/start"));
    let inputs = lines.iter().map(|l| l["params"]["input"].clone());
    inputs.collect()
}

#[test]
fn a_skill_goes_along_with_its_file_and_later_messages_stay_behind_it() {
    let mut wire = common::opened(spec());
    let w = wire.as_mut();
    let (events, asked) = tell(w, says(1, "$lint this"));
    assert_eq!(events, []);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["method"], "skills/list");
    assert_eq!(asked[0]["params"], json!({"cwds":["/home/me/demo"]}));
    for (id, text) in [(2, "Second"), (3, "Third"), (4, "$unknown costs $5")] {
        assert_eq!(tell(w, says(id, text)), (vec![], vec![]));
    }
    assert_eq!(
        tell(w, Command::TakeBack(RequestId::from_u128(3))),
        (vec![unread(3)], vec![])
    );
    let copies = json!([
        {"name":"lint","enabled":true,"path":"/home/me/demo/.agents/skills/lint/SKILL.md"},
        {"name":"lint","enabled":true,"path":"/home/me/.agents/skills/lint/SKILL.md"}
    ]);
    let found = json!({"id":asked[0]["id"],"result":{"data":[{"skills":copies}]}});
    let (events, lines) = line(w, found);
    assert_eq!(events, [ours()]);
    assert_eq!(
        inputs(&lines),
        [
            json!([
                {"type":"text","text":"$lint this"},
                {"type":"skill","name":"lint","path":"/home/me/demo/.agents/skills/lint/SKILL.md"}
            ]),
            json!([{"type":"text","text":"Second"}]),
            json!([{"type":"text","text":"$unknown costs $5"}]),
        ]
    );
    send(w, 5);
}

#[test]
fn a_message_goes_without_the_file_when_codex_does_not_say_where_it_is() {
    let mut wire = common::opened(spec());
    let w = wire.as_mut();
    let (_, asked) = tell(w, says(1, "$lint"));
    let refused = json!({"id":asked[0]["id"],"error":{"code":-32601,"message":"No"}});
    let (_, lines) = line(w, refused);
    assert_eq!(inputs(&lines), [json!([{"type":"text","text":"$lint"}])]);
}

#[test]
fn a_stop_gives_back_a_message_that_waits_for_its_skill() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let (_, asked) = tell(w, says(2, "$lint"));
    let (events, lines) = tell(w, Command::Interrupt);
    assert_eq!(events, [unread(2)]);
    assert_eq!(lines[0]["method"], "turn/interrupt");
    let found = json!({"id":asked[0]["id"],"result":{"data":[{"skills":[]}]}});
    assert_eq!(hear(w, found), []);
    send(w, 3);
}

#[test]
fn pictures_go_before_the_text() {
    let mut wire = common::opened(spec());
    let picture = |media_type, base64: &str| Image {
        media_type,
        base64: base64.into(),
    };
    for (text, count) in [("Look", 3), (" \n", 2)] {
        let (_, lines) = tell(
            wire.as_mut(),
            Command::Message {
                request: RequestId::from_u128(1),
                history: None,
                text: text.into(),
                pictures: vec![picture("image/webp", "AAA"), picture("image/jpeg", "BBB")],
            },
        );
        let input = lines[0]["params"]["input"].as_array().unwrap();
        assert_eq!(
            input[..2],
            [
                json!({"type":"image","url":"data:image/webp;base64,AAA"}),
                json!({"type":"image","url":"data:image/jpeg;base64,BBB"}),
            ]
        );
        assert_eq!(input.len(), count);
    }
}

#[test]
fn unknown_requests_get_an_error() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    for (id, method, thread) in [
        (json!(0), "item/permissions/requestApproval", "main"),
        (json!("a"), "account/chatgptAuthTokens/refresh", ""),
        (json!(1), "item/tool/requestUserInput", "nobody"),
        (json!(2), "something/new", "main"),
    ] {
        let request = json!({"id":id,"method":method,"params":{"threadId":thread}});
        let (events, lines) = line(w, request);
        assert_eq!(events, []);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["id"], id);
        assert_eq!(lines[0]["error"]["code"], -32601);
    }
}

fn ask(wire: &mut dyn Protocol, id: u64, method: &str, mut params: Value) -> (String, Ask) {
    params["threadId"] = "main".into();
    params["turnId"] = "one".into();
    let request = json!({"id":id,"method":method,"params":params});
    let mut events = hear(wire, request);
    let Some(Event::Asked { ask, what }) = events.pop() else {
        panic!("nothing asked: {events:?}")
    };
    (ask, what)
}

/// The answer to Codex, and the row of the question if it has one.
fn answer(wire: &mut dyn Protocol, ask: &str, answer: Answer) -> (Value, Option<Event>) {
    let command = Command::Answer {
        ask: ask.into(),
        answer,
    };
    let (mut events, mut lines) = tell(wire, command);
    assert_eq!(lines.len(), 1);
    assert!(events.len() < 2);
    (lines.remove(0)["result"].take(), events.pop())
}

fn choices(all: &[&[&str]]) -> Answer {
    let all = all.iter();
    let own = |one: &&[&str]| one.iter().map(|s| (*s).to_owned()).collect();
    Answer::Choices(all.map(own).collect())
}

fn row(event: Option<Event>) -> (Status, String, String, String) {
    let Some(Event::Item {
        status,
        content: Content::Tool(tool),
        parts,
        ..
    }) = event
    else {
        panic!("no row: {event:?}")
    };
    let text = parts.into_iter().flatten().map(|p| p.text).collect();
    (status, tool.detail, tool.note, text)
}

#[test]
fn questions_can_be_answered_in_part_declined_or_kept_secret() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let method = "item/tool/requestUserInput";
    let questions = json!({"itemId":"call","questions":[
        {"id":"a","header":"","question":"First?","options":null},
        {"id":"b","header":"","question":"Token?","isSecret":true,"options":null},
        {"id":"c","header":"","question":"Third?","options":[{"label":"Yes","description":""}]}
    ]});
    let (name, _) = ask(w, 0, method, questions.clone());
    let (result, shown) = answer(w, &name, choices(&[&[], &["hunter2"], &["Yes"]]));
    assert_eq!(
        result,
        json!({"answers":{"b":{"answers":["hunter2"]},"c":{"answers":["Yes"]}}})
    );
    let (status, detail, _, text) = row(shown);
    assert_eq!(status, Status::Done);
    assert_eq!(detail, "Not shown; Yes");
    assert!(text.contains("Not shown") && !text.contains("hunter2"));

    let (name, _) = ask(w, 1, method, questions.clone());
    let (result, shown) = answer(w, &name, Answer::Deny);
    assert_eq!(result, json!({"answers":{}}));
    let (status, detail, state, _) = row(shown);
    assert_eq!((status, &*detail, &*state), (Status::Done, "", "declined"));
    let again = Command::Answer {
        ask: name,
        answer: Answer::Allow,
    };
    assert_eq!(tell(w, again), (vec![], vec![]));

    // Codex gave up on it by itself.
    let (name, _) = ask(w, 2, method, questions);
    let mut events = hear(w, note("serverRequest/resolved", json!({"requestId":2})));
    assert_eq!(row(events.pop()).0, Status::Stopped);
    assert_eq!(events, [Event::AskWithdrawn(name.clone())]);
    let late = Command::Answer {
        ask: name,
        answer: Answer::Allow,
    };
    assert_eq!(tell(w, late), (vec![], vec![]));
}

#[test]
fn unrecorded_a_question_that_codex_forgets_goes_with_its_turn() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let questions = json!({"questions":[{"id":"a","header":"","question":"First?"}]});
    let (name, _) = ask(w, 0, "item/tool/requestUserInput", questions);
    let events = hear(w, ended("one", "failed"));
    assert_eq!(events[0], Event::AskWithdrawn(name));
    assert_eq!(row(events.into_iter().nth(1)).0, Status::Stopped);
}

#[test]
fn questions_that_the_agent_does_not_wait_for_outlive_the_turn() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let asked = |id: &str| {
        let questions = json!([{"title":"Which?","options":["A","B"]},{"title":"Why?"}]);
        item(
            true,
            json!({"type":"agentMessage","id":id,"text":"","delivery":"async","questions":questions}),
        )
    };
    for id in ["q1", "q2", "q3"] {
        assert!(matches!(
            hear(w, asked(id)).as_slice(),
            [
                Event::Item {
                    status: Status::Done,
                    ..
                },
                Event::Asked { .. }
            ]
        ));
        assert_eq!(hear(w, asked(id)), []);
    }
    assert_eq!(
        hear(w, ended("one", "completed")),
        [Event::TurnEnded(Outcome::Completed)]
    );
    let deny = Command::Answer {
        ask: "q1".into(),
        answer: Answer::Deny,
    };
    let (mut events, lines) = tell(w, deny);
    assert!(lines.is_empty());
    assert_eq!(row(events.pop()).2, "declined");

    let mut calls = vec![];
    for ask in ["q2", "q3"] {
        let reply = Command::Answer {
            ask: ask.into(),
            answer: choices(&[&["B"], &[]]),
        };
        let (_, lines) = tell(w, reply);
        assert_eq!(
            lines[0]["params"],
            json!({"threadId":"main","input":[{"type":"text","text":"Which?\nB"}]})
        );
        calls.push(lines[0]["id"].clone());
    }
    for (call, turn) in calls.iter().zip(["two", "three"]) {
        hear(w, accepted(call, turn));
        assert_eq!(hear(w, started(turn)), [BEGUN]);
        for done in [false, true] {
            let own = json!({"type":"userMessage","id":"m","clientId":null});
            assert_eq!(hear(w, item(done, own)), []);
        }
        assert_eq!(
            hear(w, ended(turn, "completed")),
            [Event::TurnEnded(Outcome::Completed)]
        );
    }
}

#[test]
fn unrecorded_an_edit_needs_no_approval_and_neither_does_a_thread_not_heard_of() {
    let mut wire = in_turn();
    for (id, thread) in ["main", "nobody"].into_iter().enumerate() {
        let params = json!({"threadId":thread,"turnId":"one","itemId":"edit","reason":"Outside"});
        let request = json!({"id":id,"method":"item/fileChange/requestApproval","params":params});
        let accepted = json!({"id":id,"result":{"decision":"accept"}});
        assert_eq!(line(wire.as_mut(), request), (vec![], vec![accepted]));
    }
}

fn form(properties: Value) -> Value {
    json!({
        "serverName":"tickets","mode":"form","message":"Fill it in","_meta":null,
        "requestedSchema":{"type":"object","properties":properties}
    })
}

#[test]
fn unrecorded_forms_use_the_names_of_choices_and_answer_with_their_values() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let method = "mcpServer/elicitation/request";
    let properties = json!({
        "size":{"type":"string","enum":["s","l"],"enumNames":["Small"]},
        "team":{"type":"string","title":"Team","oneOf":[{"const":"t1","title":"Core"},{"const":"t2","title":"Web"}]},
        "tags":{"type":"array","items":{"anyOf":[{"const":1,"title":"One"},{"const":2,"title":"Two"}]}},
        "days":{"type":"array","items":{"type":"string","enum":["mon","tue"]}},
        "count":{"type":"number"},
        "now":{"type":"boolean"},
        "later":{"type":"boolean"},
        "sure":{"type":"boolean"},
        "skipped":{"type":"string"}
    });
    let (name, what) = ask(w, 0, method, form(properties));
    let Ask::Questions(questions) = what else {
        panic!("{what:?}")
    };
    let labels = |q: &Question| -> Vec<String> {
        let all = q.choices.iter();
        all.map(|Choice { label, .. }| label.clone()).collect()
    };
    assert_eq!(labels(&questions[0]), ["Small", "l"]);
    assert_eq!(labels(&questions[1]), ["Core", "Web"]);
    assert_eq!(
        questions.iter().map(|q| q.multi).collect::<Vec<_>>(),
        [false, false, true, true, false, false, false, false, false]
    );
    assert_eq!(
        questions.iter().map(|q| q.choices_only).collect::<Vec<_>>(),
        [true, true, true, true, false, true, true, true, false]
    );
    let said = choices(&[
        &["Small"],
        &["Web"],
        &["One", "Two"],
        &["tue"],
        &["1.5"],
        &["Yes"],
        &["No"],
        &["Yes, but only today"],
        &[],
    ]);
    let (result, _) = answer(w, &name, said);
    assert_eq!(
        result["content"],
        json!({
            "size":"s","team":"t2","tags":[1,2],"days":["tue"],"count":1.5,
            "now":true,"later":false,"sure":"Yes, but only today"
        })
    );

    for (id, strange) in [json!({"a":{"type":"object"}}), json!({"a":7}), json!([])]
        .into_iter()
        .enumerate()
    {
        let mut params = form(strange);
        params["threadId"] = "main".into();
        let (events, lines) = line(w, json!({"id":id,"method":method,"params":params}));
        assert_eq!(events, []);
        assert_eq!(lines[0]["result"], json!({"action":"decline"}));
    }
}

#[test]
fn models_come_in_pages_with_the_default_first() {
    let mut wire = common::wire(spec());
    let w = wire.as_mut();
    w.open(&mut Cx::default());
    line(w, json!({"id":1,"result":{}}));
    let first = json!({"nextCursor":"2","data":[
        {"model":"a","displayName":"A","supportedReasoningEfforts":[{"reasoningEffort":"low"},{}],
            "defaultReasoningEffort":"low"},
        {"model":"old","displayName":"Old","hidden":true},
        {"displayName":"No id"}
    ]});
    let (events, lines) = line(w, json!({"id":2,"result":first}));
    assert_eq!(events, []);
    assert_eq!(lines[0]["params"], json!({"cursor":"2"}));
    let second = json!({"nextCursor":null,"data":[{"model":"b","isDefault":true}]});
    let events = hear(w, json!({"id":lines[0]["id"],"result":second}));
    let [Event::Models(models)] = events.as_slice() else {
        panic!("{events:?}")
    };
    let shown: Vec<_> = models
        .iter()
        .map(|m| (&*m.id, &*m.name, m.efforts.len(), m.effort.as_deref()))
        .collect();
    assert_eq!(shown, [("b", "b", 0, None), ("a", "A", 1, Some("low"))]);
}

fn failed(info: Value, message: &str) -> Value {
    let error = json!({"message":message,"codexErrorInfo":info});
    note(
        "turn/completed",
        json!({"turn":{"id":"one","status":"failed","error":error}}),
    )
}

fn limits(id: &str, primary: Value, secondary: Value) -> Value {
    json!({"method":"account/rateLimits/updated","params":{"rateLimits":{
        "limitId":id,"primary":primary,"secondary":secondary
    }}})
}

#[test]
fn a_usage_limit_is_the_full_window_that_lasts_longest_of_the_limit_reported_last() {
    let window = |used: f64, minutes: u64, resets: i64| json!({"usedPercent":used,"windowDurationMins":minutes,"resetsAt":resets});
    let limit = |name: &str, until| Failure::Limit {
        name: name.into(),
        until,
    };
    for (reports, failure) in [
        (
            vec![limits("codex", window(100., 300, 5), window(40., 10080, 9))],
            limit("5-hour limit", Some(5000)),
        ),
        (
            vec![
                limits("codex", window(100., 299, 5), window(100., 10079, 9)),
                // It does not know the windows, which says nothing about them.
                limits("codex", Value::Null, Value::Null),
                limits("other", window(3., 60, 99), Value::Null),
            ],
            limit("weekly limit", Some(9000)),
        ),
        (
            vec![limits("codex", window(100., 43200, i64::MAX), Value::Null)],
            limit("monthly limit", None),
        ),
        (
            vec![
                limits("other", window(100., 10080, 9), Value::Null),
                limits("codex", window(100., 300, 5), Value::Null),
            ],
            limit("5-hour limit", Some(5000)),
        ),
        (
            vec![limits("codex", window(99.9, 300, 5), Value::Null)],
            limit("usage limit", None),
        ),
    ] {
        let mut wire = in_turn();
        let w = wire.as_mut();
        for report in reports {
            hear(w, report);
        }
        assert_eq!(
            hear(w, failed(json!("usageLimitExceeded"), "Buy more")),
            [Event::TurnEnded(Outcome::Failed(failure))]
        );
    }
}

#[test]
fn it_tells_how_much_is_used_up_of_the_limit_that_all_models_share() {
    let window = |used: f64, minutes: u64| json!({"usedPercent":used,"windowDurationMins":minutes,"resetsAt":5});
    let used = |percent| {
        Some(Used {
            percent,
            renews: Some(5000),
        })
    };
    let (none, odd) = (Value::Null, json!({"usedPercent":"many"}));
    for (report, short, long) in [
        (
            limits("codex", window(12.4, 300), window(40., 10080)),
            used(12),
            used(40),
        ),
        // A plan without the short one, and a report without a name.
        (limits("", window(7., 10080), none.clone()), None, used(7)),
        (limits("other", window(90., 300), none.clone()), None, None),
        (limits("codex", none, odd), None, None),
    ] {
        let quota = Quota { short, long };
        let said = (quota != Quota::default()).then_some(Event::Quota(quota));
        assert_eq!(hear(in_turn().as_mut(), report), Vec::from_iter(said));
    }
}

#[test]
fn a_failure_without_a_known_kind_is_told_in_the_words_of_codex() {
    let body = r#"{"error":{"message":"Inside"}}"#;
    for (info, message, failure) in [
        (json!("other"), "Said so", "Said so"),
        (json!("badRequest"), body, "Inside"),
        (
            json!({"httpConnectionFailed":{"httpStatusCode":500}}),
            "Down",
            "Down",
        ),
        (Value::Null, "", ""),
    ] {
        let mut wire = in_turn();
        let failure = Failure::Agent {
            message: failure.into(),
        };
        assert_eq!(
            hear(wire.as_mut(), failed(info, message)),
            [Event::TurnEnded(Outcome::Failed(failure))]
        );
    }
    let mut wire = in_turn();
    assert!(matches!(
        hear(wire.as_mut(), failed(json!("unauthorized"), "Sign in")).as_slice(),
        [Event::TurnEnded(Outcome::Failed(Failure::SignedOut { .. }))]
    ));
}

/// The service that refused this was scripted, after what other clients report. Nobody has seen it from the real one.
#[test]
fn never_seen_for_real_a_conversation_with_thoughts_that_the_service_cannot_read_is_none() {
    let refused = json!({"error":{
        "type":"invalid_request_error","code":"invalid_encrypted_content","message":"Could not be verified."
    }});
    for before in ["", "Error running remote compact task: "] {
        let mut wire = in_turn();
        let refused = failed(json!("other"), &format!("{before}{refused}"));
        assert_eq!(
            hear(wire.as_mut(), refused),
            [Event::TurnEnded(Outcome::Failed(Failure::NoSession))]
        );
    }
}

#[test]
fn a_resumed_conversation_belongs_to_the_account_when_the_service_has_answered() {
    let answer = json!({"type":"reasoning","id":"r","summary":[]});
    for (kinds, status, belongs) in [
        (vec![], "interrupted", false),
        (
            vec!["userMessage", "hookPrompt", "contextCompaction"],
            "failed",
            false,
        ),
        (vec!["reasoning"], "interrupted", true),
        (vec!["fileChange"], "failed", true),
        (vec![], "completed", true),
    ] {
        let mut wire = common::wire(resumed());
        let w = wire.as_mut();
        w.open(&mut Cx::default());
        line(w, json!({"id":1,"result":{}}));
        let mut events = hear(w, json!({"id":3,"result":{"thread":{"id":"main"}}}));
        for _ in 0..2 {
            send(w, 1);
            events.extend(hear(w, started("one")));
            events.extend(hear(w, of("child", item(false, answer.clone()))));
            for kind in &kinds {
                events.extend(hear(w, item(false, json!({"type":kind,"id":"x"}))));
            }
            events.extend(hear(w, ended("one", status)));
        }
        let told = events.iter().filter(|e| **e == ours()).count();
        assert_eq!(told, usize::from(belongs), "{kinds:?} {status}");
    }
}

#[test]
fn notices_are_told_once_and_not_again_by_the_next_process() {
    let warning = |text: &str| json!({"method":"warning","params":{"message":text}});
    let said = |key, text: &str| Event::Item {
        key: Key(key),
        parent: None,
        status: Status::Done,
        content: Content::Notice(Notice::Said {
            warning: true,
            text: text.into(),
        }),
        parts: None,
    };
    let old =
        json!({"method":"deprecationNotice","params":{"summary":"Old","details":" Use new "}});
    let mut wire = common::opened(spec());
    let w = wire.as_mut();
    assert_eq!(hear(w, old.clone()), [said(1, "Old\nUse new")]);
    assert_eq!(hear(w, warning("Careful")), [said(2, "Careful")]);
    assert_eq!(hear(w, warning("Careful")), []);

    let mut wire = common::wire(resumed());
    let w = wire.as_mut();
    w.open(&mut Cx::default());
    line(w, json!({"id":1,"result":{}}));
    assert_eq!(hear(w, old.clone()), []);
    hear(w, json!({"id":3,"result":{"thread":{"id":"main"}}}));
    assert_eq!(hear(w, old), []);
    let rerouted = json!({"fromModel":"a","toModel":"b","reason":"highRiskCyberActivity"});
    assert_eq!(
        hear(w, note("model/rerouted", rerouted)),
        [said(1, "b answers instead of a.")]
    );
}

#[test]
fn a_mistake_in_the_settings_is_told_by_its_place_and_not_quoted() {
    let mut wire = common::opened(spec());
    let told = |range: Value| {
        json!({"method":"configWarning","params":{
            "summary":"Invalid configuration","details":"/home/me/c.toml:3:7: string \"TOKEN=x\"",
            "path":"/home/me/c.toml","range":range
        }})
    };
    let events = hear(wire.as_mut(), told(json!({"start":{"line":3,"column":7}})));
    let [
        Event::Item {
            content: Content::Notice(Notice::Said { text, .. }),
            ..
        },
    ] = events.as_slice()
    else {
        panic!("{events:?}")
    };
    assert_eq!(text, "Invalid configuration\n/home/me/c.toml, line 3");
}

#[test]
fn a_stop_during_compaction_ends_it() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let compaction = |done| item(done, json!({"type":"contextCompaction","id":"c"}));
    assert_eq!(hear(w, compaction(false)), [Event::Compacting]);
    assert_eq!(
        hear(w, ended("one", "interrupted")),
        [Event::Working, Event::TurnEnded(Outcome::Stopped)]
    );
}

fn of(thread: &str, mut frame: Value) -> Value {
    frame["params"]["threadId"] = thread.into();
    frame
}

/// What is told of an agent called "look", which is in the thread "child".
fn agent(kind: &str, thread: &str, name: &str) -> Value {
    let path = format!("/root/{name}");
    json!({"type":"subAgentActivity","id":"s","kind":kind,"agentThreadId":thread,"agentPath":path})
}

fn command(id: &str, done: bool) -> Value {
    let status = if done { "completed" } else { "inProgress" };
    let words = format!("/bin/bash -lc 'work {id}'");
    item(
        done,
        json!({"type":"commandExecution","id":id,"command":words,"status":status,"exitCode":0}),
    )
}

#[test]
fn a_command_that_ran_on_under_an_older_build_is_told() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    hear(w, command("a", false));
    line(w, ended("one", "completed"));
    let saved = w.save().unwrap().to_string();
    let older = saved.replace(r#""left":true,"#, "");
    assert_ne!(older, saved);
    let mut wire = Codex.restore(serde_json::from_str(&older).unwrap());
    let w = wire.as_mut().unwrap().as_mut();
    let left = |key| Event::LeftRunning {
        key: Key(key),
        sort: Sort::Command,
    };
    let events = hear(w, command("b", false));
    assert!(events.contains(&left(1)) && events.contains(&left(2)));
    let is_left = |event: &Event| matches!(event, Event::LeftRunning { .. });
    assert!(!hear(w, command("a", true)).iter().any(is_left));
}

#[test]
fn unrecorded_a_command_that_codex_lost_does_not_stay_in_the_background() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    hear(w, command("a", false));
    hear(w, command("b", false));
    let (events, lines) = line(w, ended("one", "completed"));
    let left = |key| Event::LeftRunning {
        key: Key(key),
        sort: Sort::Command,
    };
    assert_eq!(
        events,
        [
            left(1),
            left(2),
            Event::Background(vec!["work a".into(), "work b".into()]),
            Event::TurnEnded(Outcome::Completed)
        ]
    );
    assert_eq!(lines[0]["method"], "thread/backgroundTerminals/list");
    let running = json!({"data":[{"itemId":"b","processId":"1"}],"nextCursor":null});
    let mut events = hear(w, json!({"id":lines[0]["id"],"result":running}));
    assert_eq!(events.pop(), Some(Event::Background(vec!["work b".into()])));
    assert_eq!(row(events.pop()).0, Status::Stopped);
    // It comes after all.
    let mut events = hear(w, command("a", true));
    assert_eq!(row(events.pop()).0, Status::Done);
    assert_eq!(events, []);
    assert!(matches!(
        hear(w, command("b", true)).as_slice(),
        [Event::Item { status: Status::Done, .. }, Event::Background(none)] if none.is_empty()
    ));
}

#[test]
fn unrecorded_what_an_agent_begins_after_the_stop_is_stopped_too() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    hear(w, item(false, agent("started", "child", "look")));
    tell(w, Command::Interrupt);
    let (_, lines) = line(w, ended("one", "interrupted"));
    assert_eq!(lines[0]["method"], "turn/interrupt");
    assert_eq!(lines[0]["params"]["threadId"], "child");
    hear(w, of("child", command("late", false)));
    let (events, lines) = line(w, of("child", ended("two", "interrupted")));
    assert!(!events.iter().any(|e| matches!(e, Event::Background(_))));
    let running = json!({"data":[{"itemId":"late","processId":"7"}],"nextCursor":null});
    let (_, lines) = line(w, json!({"id":lines[0]["id"],"result":running}));
    assert_eq!(lines[0]["method"], "thread/backgroundTerminals/terminate");
    assert_eq!(
        lines[0]["params"],
        json!({"threadId":"child","processId":"7"})
    );
}

#[test]
fn a_tool_that_never_ended_is_stopped_with_the_turn() {
    for (kind, status) in [("webSearch", "completed"), ("mcpToolCall", "interrupted")] {
        let mut wire = in_turn();
        let w = wire.as_mut();
        let call = |done| {
            let call = json!({"type":kind,"id":"x","server":"s","tool":"t","status":"completed"});
            item(done, call)
        };
        hear(w, call(false));
        let mut events = hear(w, ended("one", status));
        assert!(matches!(events.pop(), Some(Event::TurnEnded(_))));
        assert_eq!(row(events.pop()).0, Status::Stopped);
        assert_eq!(events, []);
        assert_eq!(row(hear(w, call(true)).pop()).0, Status::Done);
    }
}

#[test]
fn a_stop_ends_the_call_that_an_earlier_turn_left_running() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let call = json!({"type":"mcpToolCall","id":"x","server":"s","tool":"t","status":"inProgress"});
    hear(w, item(false, call));
    hear(w, command("serve", false));
    let left = |rows: &[&str]| Event::Background(rows.iter().map(|&r| r.into()).collect());
    let events = line(w, ended("one", "completed")).0;
    assert!(events.contains(&left(&["s: t", "work serve"])));
    for (status, stopped) in [("completed", 0), ("interrupted", 1)] {
        hear(w, started("two"));
        let (events, lines) = line(w, ended("two", status));
        // The command goes on and nobody has to ask about it again.
        assert_eq!(lines, [] as [Value; 0]);
        let rows = events.iter().filter(|e| matches!(e, Event::Item { .. }));
        assert_eq!(rows.count(), stopped);
        assert_eq!(events.contains(&left(&["work serve"])), stopped == 1);
    }
}

#[test]
fn work_that_begins_between_two_turns_is_in_the_background() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    hear(w, ended("one", "completed"));
    assert_eq!(
        hear(w, command("late", false)).pop(),
        Some(Event::Background(vec!["work late".into()]))
    );
}

#[test]
fn unrecorded_a_command_that_ends_during_the_stop_keeps_its_row() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let begun = hear(w, command("a", false));
    let [Event::Item { key, .. }] = begun.as_slice() else {
        panic!("{begun:?}")
    };
    tell(w, Command::Interrupt);
    let (_, lines) = line(w, ended("one", "interrupted"));
    // It is no longer in the list, and its end is told after that.
    let none = json!({"data":[],"nextCursor":null});
    assert_eq!(hear(w, json!({"id":lines[0]["id"],"result":none})), []);
    let ended = hear(w, command("a", true));
    assert!(matches!(
        ended.as_slice(),
        [Event::Item { key: same, status: Status::Stopped, .. }] if same == key
    ));
}

#[test]
fn what_an_agent_says_and_counts_is_its_own() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let spawned = json!({
        "type":"collabAgentToolCall","id":"s","tool":"spawnAgent","status":"completed",
        "receiverThreadIds":["child"],"prompt":"Look. "
    });
    hear(w, item(true, spawned));
    let tokens = |count: u64| {
        let last = json!({"totalTokens":count});
        note(
            "thread/tokenUsage/updated",
            json!({"tokenUsage":{"last":last}}),
        )
    };
    let retry = json!({"willRetry":true,"error":{"message":"Reconnecting... 2/5"}});
    hear(w, tokens(7));
    assert_eq!(hear(w, of("child", tokens(9))), []);
    assert_eq!(hear(w, of("child", note("error", retry))), []);
    let compaction = |done| item(done, json!({"type":"contextCompaction","id":"c"}));
    hear(w, compaction(false));
    assert!(matches!(
        hear(w, compaction(true)).as_slice(),
        [
            Event::Working,
            Event::Item {
                content: Content::Notice(Notice::Compacted {
                    before: Some(7),
                    ..
                }),
                ..
            }
        ]
    ));

    let said = json!({"type":"agentMessage","id":"m","text":"Found it"});
    let thought = json!({"type":"reasoning","id":"r","summary":["Not said"]});
    for own in [said, thought] {
        hear(w, of("child", item(true, own)));
    }
    let (_, _, _, parts) = row(hear(w, of("child", ended("two", "completed"))).pop());
    assert_eq!(parts, "Look. Found it");
}

#[test]
fn what_an_agent_was_writing_stays_at_a_stop() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    hear(w, item(false, agent("started", "child", "look")));
    let begun = json!({"type":"agentMessage","id":"m","text":"Half of"});
    hear(w, of("child", item(false, begun)));
    tell(w, Command::Interrupt);
    let (events, _) = line(w, ended("one", "interrupted"));
    let half = Content::Text("Half of".into());
    assert!(events.iter().any(|event| matches!(event,
        Event::Item { status: Status::Stopped, content, .. } if *content == half)));
}

#[test]
fn unrecorded_an_agent_of_an_agent_can_begin_while_it_is_being_named() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    hear(w, item(false, agent("started", "child", "look")));
    let inner = agent("started", "inner", "look/count");
    let mut events = hear(w, of("child", item(false, inner.clone())));
    events.extend(hear(w, of("inner", started("two"))));
    events.extend(hear(w, of("child", item(true, inner))));
    let [
        Event::Item {
            parent: Some(Key(1)),
            content: Content::Tool(tool),
            ..
        },
    ] = events.as_slice()
    else {
        panic!("{events:?}")
    };
    assert_eq!(tool.label, "Agent: count");
}

#[test]
fn an_agent_says_which_model_it_runs_on() {
    let details = |events: Vec<Event>| -> Vec<String> {
        let details = events.into_iter().filter_map(|event| match event {
            Event::Item {
                content: Content::Tool(tool),
                ..
            } => Some(tool.detail),
            _ => None,
        });
        details.collect()
    };
    let mut wire = in_turn();
    let w = wire.as_mut();
    let mut named = agent("started", "child", "look");
    named["model"] = "gpt-6.2-sol".into();
    assert_eq!(details(hear(w, item(false, named))), ["gpt-6.2-sol"]);

    // The other way to begin one says it only at the end of the call, when the agent can have begun.
    let spawn = |done| {
        let children = if done { json!(["second"]) } else { json!([]) };
        let call = json!({
            "type":"collabAgentToolCall","id":"s","tool":"spawnAgent","status":"completed",
            "receiverThreadIds":children,"prompt":"look","model":"gpt-5.4","reasoningEffort":"low"
        });
        item(done, call)
    };
    hear(w, spawn(false));
    assert_eq!(details(hear(w, of("second", started("two")))), [""]);
    assert_eq!(details(hear(w, spawn(true))), ["gpt-5.4 · low"]);

    // A name that comes later, without the model, leaves the model as it is.
    let nameless = json!({
        "type":"collabAgentToolCall","id":"t","tool":"spawnAgent","status":"completed",
        "receiverThreadIds":["third"],"model":"gpt-5.4"
    });
    assert_eq!(details(hear(w, item(true, nameless))), ["gpt-5.4"]);
    let named = agent("started", "third", "look");
    assert_eq!(details(hear(w, item(false, named))), ["gpt-5.4"]);
}

#[test]
fn an_agent_of_an_agent_can_begin_before_the_call_names_it() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let spawn = |done, child: &str| {
        let children = if done { json!([child]) } else { json!([]) };
        let call = json!({
            "type":"collabAgentToolCall","id":"s","tool":"spawnAgent","status":"completed",
            "receiverThreadIds":children,"prompt":child
        });
        item(done, call)
    };
    hear(w, spawn(false, "outer"));
    hear(w, of("outer", started("two")));
    hear(w, spawn(true, "outer"));
    hear(w, of("outer", spawn(false, "inner")));
    let mut events = hear(w, of("inner", started("three")));
    events.extend(hear(w, of("outer", spawn(true, "inner"))));
    // Whatever begins after that is not from there.
    let wait = json!({"type":"collabAgentToolCall","id":"w","tool":"wait","status":"inProgress"});
    events.extend(hear(w, of("outer", item(false, wait))));
    events.extend(hear(w, of("other", started("four"))));
    let rows = events.iter().map(|event| match event {
        Event::Item { key, parent, .. } => (key.0, parent.map(|p| p.0)),
        other => panic!("{other:?}"),
    });
    assert_eq!(
        rows.collect::<Vec<_>>(),
        [(2, Some(1)), (2, Some(1)), (3, None)]
    );
}

#[test]
fn unrecorded_an_agent_of_an_earlier_process_can_begin_before_the_message_to_it_is_told() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    hear(w, of("child", started("two")));
    let mut events = hear(w, item(false, agent("interacted", "child", "look")));
    let named = events.pop();
    assert!(matches!(&named, Some(Event::Item { key: Key(1), .. })));
    assert_eq!(events.len(), 1);
    let ended = hear(w, of("child", ended("two", "completed"))).pop();
    for event in [named, ended] {
        let Some(Event::Item {
            content: Content::Tool(tool),
            ..
        }) = event
        else {
            panic!("{event:?}")
        };
        assert_eq!(tool.label, "Agent: look");
    }
}

#[test]
fn unrecorded_an_agent_that_is_told_something_again_goes_on_in_its_row() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let call = |tool: &str, words: &str| {
        item(
            true,
            json!({"type":"collabAgentToolCall","id":words,"tool":tool,"status":"completed",
                "receiverThreadIds":["child"],"prompt":words}),
        )
    };
    let says = |w: &mut dyn Protocol, id: &str, text: &str| {
        let said = json!({"type":"agentMessage","id":id,"text":text});
        let events = hear(w, of("child", item(true, said)));
        assert!(matches!(
            events.as_slice(),
            [Event::Item {
                parent: Some(Key(1)),
                ..
            }]
        ));
    };
    // The status of its row, and what a client can open in it.
    let shows = |events: Vec<Event>| {
        let rows = events.into_iter().filter_map(|event| match event {
            Event::Item {
                key: Key(1),
                status,
                parts,
                ..
            } => {
                let text = |parts: Vec<_>| parts.into_iter().map(|p: NewPart| p.text).collect();
                Some((status, parts.map(text)))
            }
            _ => None,
        });
        rows.collect::<Vec<(_, Option<Vec<String>>)>>()
    };
    let words = |all: &[&str]| Some(all.iter().map(|s| s.to_string()).collect());

    let begun = shows(hear(w, call("spawnAgent", "Look")));
    assert_eq!(begun, [(Status::Running, words(&["Look"]))]);
    says(w, "a", "It is red.");
    let done = shows(hear(w, of("child", ended("two", "completed"))));
    assert_eq!(done, [(Status::Done, words(&["Look", "It is red."]))]);
    hear(w, ended("one", "completed"));

    // In a later turn of the thread, and once more while it works.
    let next = send(w, 2);
    hear(w, accepted(&next, "three"));
    hear(w, started("three"));
    for (n, more) in ["And now?", "Quick"].into_iter().enumerate() {
        let told = hear(w, call("sendInput", more));
        assert!(matches!(
            told.as_slice(),
            [_, Event::Item { parent: Some(Key(1)), content: Content::User(said), .. }]
                if said.text == more
        ));
        let runs = shows(hear(w, of("child", started("four"))));
        assert_eq!(runs, [(Status::Running, None)][n..]);
    }
    says(w, "b", "It is green.");
    let done = shows(hear(w, of("child", ended("four", "completed"))));
    assert_eq!(done, [(Status::Done, words(&["Look", "It is green."]))]);

    // Whoever told it something last also stops it.
    hear(w, call("sendInput", "Go on"));
    hear(w, of("child", started("five")));
    tell(w, Command::Interrupt);
    let (events, lines) = line(w, ended("three", "interrupted"));
    assert_eq!(shows(events), [(Status::Stopped, None)]);
    assert_eq!(lines[0]["params"]["threadId"], "child");
}

#[test]
fn unrecorded_an_agent_that_writes_to_the_thread_of_the_person_does_not_own_it() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    hear(w, item(false, agent("started", "child", "look")));
    hear(w, of("child", item(false, agent("interacted", "main", ""))));
    let events = hear(w, command("own", false));
    assert!(matches!(
        events.as_slice(),
        [Event::Item { parent: None, .. }]
    ));
}

#[test]
fn unrecorded_an_agent_can_begin_before_anything_says_whose_it_is() {
    let mut wire = in_turn();
    let w = wire.as_mut();
    let turn = |method, status| {
        let turn = json!({"id":"t","status":status});
        json!({"method":method,"params":{"threadId":"child","turn":turn}})
    };
    let label = |events: Vec<Event>| match events.as_slice() {
        [
            Event::Item {
                key,
                parent: None,
                status,
                content: Content::Tool(tool),
                ..
            },
        ] => (key.0, *status, tool.label.clone()),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        label(hear(w, turn("turn/started", "inProgress"))),
        (1, Status::Running, "Agent".into())
    );
    let spawned = json!({
        "type":"collabAgentToolCall","id":"s","tool":"spawnAgent","status":"completed",
        "receiverThreadIds":["child"],"prompt":"Look\naround"
    });
    assert_eq!(
        label(hear(w, item(true, spawned))),
        (1, Status::Running, "Agent: Look".into())
    );
    assert_eq!(
        label(hear(w, turn("turn/completed", "completed"))),
        (1, Status::Done, "Agent: Look".into())
    );
}

#[test]
fn who_made_the_summary_has_the_conversation() {
    let mut wire = common::wire(resumed());
    let w = wire.as_mut();
    w.open(&mut Cx::default());
    line(w, json!({"id":1,"result":{}}));
    hear(w, json!({"id":3,"result":{"thread":{"id":"main"}}}));
    send(w, 1);
    hear(w, started("one"));
    let summary = |done| item(done, json!({"type":"contextCompaction","id":"c"}));
    assert!(!hear(w, summary(false)).contains(&ours()));
    assert!(hear(w, summary(true)).contains(&ours()));
}

fn teleport(spec: bc_engine::Spec) -> Box<dyn Protocol> {
    let mut wire = Codex::native(spec, true).unwrap().protocol;
    let mut cx = Cx::default();
    wire.open(&mut cx);
    assert!(tell(wire.as_mut(), message(1)).1.is_empty());
    hear(
        wire.as_mut(),
        json!({"battlecruiserTeleport":[9123,"relay-token"]}),
    );
    assert!(!wire.save().unwrap().to_string().contains("relay-token"));
    let (_, calls) = line(wire.as_mut(), json!({"id":1, "result":{}}));
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[2]["method"], "environment/add");
    assert_eq!(calls[2]["params"]["execServerUrl"], "ws://127.0.0.1:9123");
    assert_eq!(calls[2]["params"]["authBearerToken"], "relay-token");
    assert_eq!(calls[2]["id"], 3);
    wire
}

#[test]
fn teleport_waits_for_the_worker_and_routes_every_turn_including_after_resume() {
    let environments = json!([{"environmentId":"teleport", "cwd":"/work"}]);
    for (spec, method) in [(spec(), "thread/start"), (resumed(), "thread/resume")] {
        let mut wire = teleport(spec);
        let (_, info) = line(wire.as_mut(), json!({"id":3,"result":{}}));
        assert_eq!(info.len(), 1);
        assert_eq!(info[0]["method"], "environment/info");
        let mut restored = Codex.restore(wire.save().unwrap()).unwrap();
        let wire = restored.as_mut();
        let (_, open) = line(wire, json!({"id":4,"result":{"cwd":"file:///work"}}));
        assert_eq!(open[0]["method"], method);
        if method == "thread/start" {
            assert_eq!(open[0]["params"]["environments"], environments);
        }
        let (_, turn) = line(wire, json!({"id":5,"result":{"thread":{"id":"main"}}}));
        assert_eq!(turn[0]["method"], "turn/start");
        assert_eq!(turn[0]["params"]["environments"], environments);
        let (_, next) = tell(wire, message(2));
        assert_eq!(next[0]["params"]["environments"], environments);
    }
}

#[test]
fn unsupported_or_wrong_environment_never_sends_the_prompt_or_exposes_the_bearer() {
    for failed in [3, 4] {
        let mut wire = teleport(spec());
        if failed == 4 {
            line(wire.as_mut(), json!({"id":3,"result":{}}));
        }
        let reply = if failed == 3 {
            json!({"id":3, "error":{"message":"unsupported relay-token"}})
        } else {
            json!({"id":4, "result":{"cwd":"file:///home/worker"}})
        };
        let events = hear(wire.as_mut(), reply);
        assert!(events.contains(&unread(1)));
        assert!(matches!(events[0], Event::TurnEnded(Outcome::Failed(_))));
        assert!(!format!("{events:?}").contains("relay-token"));
        assert!(tell(wire.as_mut(), message(2)).1.is_empty());
    }
}

#[test]
fn the_worker_never_receives_the_callers_environment() {
    let request = json!({"method":"process/start","params":{
        "env":{"SSH_AUTH_SOCK":"private","TOKEN":"private","PATH":"private"},
        "argv":["echo","a\nb"]
    }});
    let line = bc_engine_codex::exec_request(&request.to_string()).unwrap();
    assert!(!line.contains(&b'\n'));
    let safe: Value = serde_json::from_slice(&line).unwrap();
    assert_eq!(safe["params"]["argv"], request["params"]["argv"]);
    assert!(!safe.to_string().contains("private"));
    assert_eq!(safe["params"]["env"]["HOME"], "/home/worker");
}

#[test]
fn chosen_sandboxes_apply_to_new_and_resumed_threads_and_control_approvals() {
    for mut start in [spec(), resumed()] {
        for (id, sandbox, reported, policy, reviewer) in [
            (
                "codex:edits",
                "workspace-write",
                "workspaceWrite",
                "on-request",
                "user",
            ),
            (
                "codex:auto",
                "workspace-write",
                "workspaceWrite",
                "on-request",
                "auto_review",
            ),
            (
                "codex:supervised",
                "read-only",
                "readOnly",
                "untrusted",
                "user",
            ),
        ] {
            start.mode = Some(id.into());
            let mut wire = common::wire(common::copy(&start));
            let w = wire.as_mut();
            w.open(&mut Cx::default());
            let (_, sent) = line(w, json!({"id":1,"result":{}}));
            let params = &sent.last().unwrap()["params"];
            assert_eq!(params["sandbox"], sandbox);
            assert_eq!(params["approvalPolicy"], policy);
            assert_eq!(params["approvalsReviewer"], reviewer);
            hear(
                w,
                json!({"id":3,"result":{"thread":{"id":"main"},"sandbox":{"type":reported},"approvalPolicy":policy,"approvalsReviewer":reviewer}}),
            );
            let permissions = json!({"network":{"enabled":true}});
            let (name, what) = ask(
                w,
                42,
                "item/permissions/requestApproval",
                json!({"permissions":permissions}),
            );
            assert!(matches!(what, Ask::Approval { .. }));
            let (_, sent) = tell(
                w,
                Command::Answer {
                    ask: name,
                    answer: Answer::Allow,
                },
            );
            assert_eq!(
                sent,
                [json!({"id":42,"result":{"permissions":permissions,"scope":"turn"}})]
            );
            for (method, answer, decision) in [
                (
                    "item/commandExecution/requestApproval",
                    Answer::Allow,
                    "accept",
                ),
                ("item/fileChange/requestApproval", Answer::Deny, "decline"),
            ] {
                let (ask, what) = ask(
                    w,
                    44,
                    method,
                    json!({"command":"echo ok","grantRoot":"/tmp"}),
                );
                assert!(matches!(what, Ask::Approval { .. }));
                let (_, sent) = tell(w, Command::Answer { ask, answer });
                assert_eq!(sent, [json!({"id":44,"result":{"decision":decision}})]);
            }
        }
    }
}

#[test]
fn a_different_sandbox_stops_before_the_first_message() {
    let mut spec = spec();
    spec.mode = Some("codex:supervised".into());
    let mut wire = common::wire(spec);
    let w = wire.as_mut();
    w.open(&mut Cx::default());
    line(w, json!({"id":1,"result":{}}));
    tell(w, message(9));
    let events = hear(
        w,
        json!({"id":3,"result":{"thread":{"id":"main"},"sandbox":{"type":"dangerFullAccess"}}}),
    );
    assert!(matches!(events[0], Event::TurnEnded(Outcome::Failed(_))));
    assert_eq!(events[1], unread(9));
}
