use super::*;
use crate::link::Event;

pub(super) fn change(turns: Vec<Turn>, items: Vec<Item>, removed: Vec<ItemId>) -> ServerMsg {
    ServerMsg::Change(Change {
        thread: THREAD,
        turns,
        items,
        removed,
        live: None,
    })
}

#[gpui::test]
fn arbitrary_changes_and_appends_match_a_fresh_snapshot(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, data(""));
    for seed in 0..300u64 {
        let mut state = seed;
        let mut pick = |n: usize| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as usize % n
        };
        let mut initial = data("starting");
        initial.page.more = Some(TURN.0);
        if pick(2) == 0 {
            initial.page.more = Some(9);
            initial.page.items.insert(
                0,
                Item {
                    id: ItemId(9),
                    turn: None,
                    ..item(Content::Notice(Notice::Said {
                        warning: false,
                        text: "between".into(),
                    }))
                },
            );
        }
        let template = initial.page.turns[0].clone();
        f.reset(initial, cx);
        let (older, request) = next_call(&f.sent);
        assert!(matches!(request, Call::Older { .. }));
        let batch = |cx: &mut VisualTestContext, messages: Vec<ServerMsg>| {
            let events = messages
                .into_iter()
                .map(|m| Event::Message(Box::new(m)))
                .collect();
            f.store.update(cx, |store, cx| store.receive(events, cx));
            cx.run_until_parked();
            f.view.update_in(cx, |v, window, cx| {
                let fresh =
                    cx.new(|cx| Transcript::new(f.store.clone(), v.previews.clone(), window, cx));
                fresh.update(cx, |fresh, cx| {
                    fresh.show(v.conversation().cloned(), cx);
                    fresh.model.open.clone_from(&v.model.open);
                    fresh.rebuild(cx);
                    assert_eq!(v.rows, fresh.rows, "seed {seed}");
                });
            });
        };
        let mut page = ended("older").page;
        page.turns[0].id = TurnId(2);
        page.items[0].id = ItemId(3);
        page.items[0].turn = Some(TurnId(2));
        batch(
            cx,
            vec![
                change(vec![], vec![], vec![ITEM]),
                ServerMsg::Reply {
                    id: older,
                    result: Ok(Reply::Older(page)),
                },
            ],
        );
        for n in 0..2 + pick(3) {
            let id = TurnId(10 + n as i64 * 10);
            let mut turn = Turn {
                id,
                ..template.clone()
            };
            let at = |offset, item: Item| Item {
                id: ItemId(id.0 + offset),
                turn: Some(id),
                ..item
            };
            let mut background = at(3, call());
            background.parts.clear();
            let mut items = vec![
                at(2, item(Content::User(format!("user {n}").into()))),
                background.clone(),
            ];
            for i in 0..pick(4) {
                items.push(at(
                    4 + i as i64,
                    Item {
                        status: Status::Done,
                        ..background.clone()
                    },
                ));
            }
            let thought = at(7, item(Content::Thinking("thought".into())));
            items.push(thought.clone());
            batch(cx, vec![change(vec![turn.clone()], items, vec![])]);
            let mut text = String::from("one\r\rtwo\r\rthree\r\r");
            let answer = at(8, item(Content::Text(text.clone())));
            if pick(2) == 0 {
                f.view
                    .update(cx, |v, cx| v.activate(Key::Thinking(thought.id), cx));
            }
            let start = ServerMsg::Change(Change {
                thread: THREAD,
                turns: vec![],
                items: vec![answer.clone()],
                removed: vec![thought.id],
                live: Some(Live {
                    pending: vec![Pending {
                        request: RequestId::from_u128(1),
                        prompt: n.to_string().into(),
                        state: PendingState::Waiting,
                    }],
                    ..Live::default()
                }),
            });
            batch(cx, vec![start]);
            let pieces = [
                "word ",
                "\r",
                "\r\n",
                "\n\n",
                "\n- more",
                "**",
                "\n# x",
                "olá",
                "\n\n~~~",
                "\n\n|a|\n|--|",
                "\n\n[a]: b",
                "\t",
                "",
                "[a]",
            ];
            for _ in 0..3 + pick(5) {
                let mut messages = vec![];
                for _ in 0..1 + pick(3) {
                    let piece = pieces[pick(pieces.len())];
                    messages.push(ServerMsg::Append(Append {
                        thread: THREAD,
                        item: answer.id,
                        at: text.len() as u64,
                        text: piece.into(),
                    }));
                    text.push_str(piece);
                }
                batch(cx, messages);
            }
            turn.end = Some(End {
                at: 10,
                outcome: if pick(2) == 0 {
                    Outcome::Completed
                } else {
                    Outcome::Stopped
                },
            });
            batch(
                cx,
                vec![change(
                    vec![turn],
                    vec![Item {
                        content: Content::Text(text),
                        status: Status::Done,
                        ..answer
                    }],
                    vec![],
                )],
            );
            if pick(2) == 0 {
                f.view
                    .update(cx, |v, cx| v.activate(Key::Call(background.id), cx));
            }
            background.status = if pick(2) == 0 {
                Status::Failed
            } else {
                Status::Done
            };
            batch(cx, vec![change(vec![], vec![background], vec![])]);
        }
    }
}

#[gpui::test]
fn large_replacement_catches_up_to_immediate_appends(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, data("old"));
    let mut text = "**big** paragraph\n\n".repeat(1200);
    f.store.update(cx, |store, cx| {
        store.push(
            ServerMsg::Change(Change {
                thread: THREAD,
                items: vec![item(Content::Text(text.clone()))],
                removed: vec![],
                turns: vec![],
                live: None,
            }),
            cx,
        );
        for piece in ["\nnew", " **words", "**\n\n", "end"] {
            store.push(
                ServerMsg::Append(Append {
                    thread: THREAD,
                    item: ITEM,
                    at: text.len() as u64,
                    text: piece.into(),
                }),
                cx,
            );
            text.push_str(piece);
        }
    });
    cx.run_until_parked();
    f.view.read_with(cx, |v, _| {
        let doc = &v.model.documents[&ITEM];
        assert_eq!(doc.bytes, text.len());
        assert_eq!(
            doc.rows,
            document::Document::parse(&text, Default::default()).rows
        );
        assert_eq!(v.rows.last().unwrap().text(), "end");
    });
}

#[gpui::test]
fn reset_preserves_an_open_call_when_its_turn_has_ended(cx: &mut TestAppContext) {
    let mut t = data("");
    t.page.items[0] = call();
    let (f, cx) = setup(cx, t.clone());
    cx.simulate_keystrokes("home enter");
    f.body(0, "ls", cx);
    t.page.items[0].status = Status::Done;
    t.page.turns[0].end = Some(End {
        at: 1000,
        outcome: Outcome::Completed,
    });
    f.reset(t, cx);
    f.view.read_with(cx, |v, _| {
        assert!(v.model.open.contains(&Key::Work(TURN)));
        assert!(v.index(Key::Body((ITEM, 0), 0)).is_some());
    });
    assert!(f.sent.is_empty());
}

#[gpui::test]
fn a_removed_cursor_falls_back_to_a_visible_row(cx: &mut TestAppContext) {
    let mut t = data("gone");
    t.page.items.push(Item {
        id: ItemId(12),
        ..call()
    });
    let (f, cx) = setup(cx, t);
    cx.simulate_keystrokes("home");
    assert_eq!(
        f.view.read_with(cx, |v, _| v.cursor),
        Some(Key::Answer(ITEM, 0))
    );
    f.push(change(vec![], vec![], vec![ITEM]), cx);
    assert_eq!(
        f.view.read_with(cx, |v, _| v.cursor),
        Some(Key::Call(ItemId(12)))
    );
    cx.simulate_keystrokes("ctrl-c enter");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "ls");
    assert!(matches!(
        next_call(&f.sent).1,
        Call::Body {
            item: ItemId(12),
            ..
        }
    ));
}

#[gpui::test]
fn seen_retries_only_after_another_draw_and_a_full_second(cx: &mut TestAppContext) {
    let t = ended("answer");
    let (f, cx) = setup(cx, t.clone());
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    advance(1001, cx);
    let (id, call) = next_call(&f.sent);
    assert_eq!(
        call,
        Call::Seen {
            thread: THREAD,
            turn: TURN
        }
    );
    f.store.update(cx, |store, cx| {
        store.reply(
            id,
            Err(CallError {
                code: ErrorCode::Busy,
                message: "busy".into(),
            }),
            cx,
        )
    });
    cx.run_until_parked();
    advance(3000, cx);
    assert!(f.sent.is_empty());
    f.reset(t, cx);
    advance(999, cx);
    assert!(f.sent.is_empty());
    advance(2, cx);
    let (id, again) = next_call(&f.sent);
    assert_eq!(again, call);
    f.store
        .update(cx, |store, cx| store.reply(id, Ok(Reply::Done), cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("end");
    advance(2000, cx);
    assert!(f.sent.is_empty());
}

#[gpui::test]
fn reopening_retries_a_failed_body_and_preserves_its_hint(cx: &mut TestAppContext) {
    let mut t = data("");
    let mut tool = call();
    tool.parts = vec![Part {
        total: 10,
        file: Some("log".into()),
        ..part(Format::Output, "ok")
    }];
    t.page.items[0] = tool.clone();
    let (f, cx) = setup(cx, t);
    cx.simulate_keystrokes("home enter");
    let (id, _) = next_call(&f.sent);
    f.store.update(cx, |s, cx| {
        s.reply(
            id,
            Err(CallError {
                code: ErrorCode::Denied,
                message: "Denied.".into(),
            }),
            cx,
        );
    });
    cx.run_until_parked();
    f.push(change(vec![], vec![tool], vec![]), cx);
    assert!(f.sent.is_empty());
    f.view.read_with(cx, |v, _| {
        assert_eq!(
            v.rows[1].text(),
            "Denied. Cut here: 2 bytes of 10 bytes are kept. The whole text is in log."
        );
    });
    cx.simulate_keystrokes("enter enter");
    f.body(0, "ok", cx);
    f.view
        .read_with(cx, |v, _| assert_eq!(v.rows[1].text(), "ok"));
}

/// The mark of the answer leaves the text as long as it was.
#[gpui::test]
fn an_answered_question_is_read_again(cx: &mut TestAppContext) {
    let mut t = data("");
    let mut ask = call();
    ask.parts = vec![part(Format::Markdown, "- [ ] Tabs\n")];
    let Content::Tool(tool) = &mut ask.content else {
        unreachable!()
    };
    tool.kind = ToolKind::Question;
    t.page.items[0] = ask.clone();
    let (f, cx) = setup(cx, t.clone());
    cx.simulate_keystrokes("home enter");
    f.body(0, "- [ ] Tabs\n", cx);
    ask.status = Status::Done;
    t.page.items[0] = ask.clone();
    f.push(change(vec![], vec![ask], vec![]), cx);
    f.body(0, "- [x] Tabs\n", cx);
    // An answer can come while there is no connection.
    f.reset(t, cx);
    f.body(0, "- [x] Tabs\n", cx);
}

#[gpui::test]
fn a_refused_older_page_is_said_and_not_asked_for_again(cx: &mut TestAppContext) {
    let mut t = data("newest");
    t.page.more = Some(TURN.0);
    let (f, cx) = setup(cx, t.clone());
    let (id, call) = next_call(&f.sent);
    assert!(matches!(call, Call::Older { .. }));
    let error = CallError {
        code: ErrorCode::Internal,
        message: "The database can't be read.".into(),
    };
    f.store
        .update(cx, |s, cx| s.reply(id, Err(error.clone()), cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("home");
    assert!(f.sent.is_empty());
    let first = |cx: &mut VisualTestContext| f.view.read_with(cx, |v, _| v.rows[0].key);
    assert_eq!(first(cx), Key::Notice(ItemId(0), 0));
    f.push(
        change(vec![], vec![item(Content::Text("new".into()))], vec![]),
        cx,
    );
    assert_eq!(first(cx), Key::Notice(ItemId(0), 0));
    // As after the connection was lost.
    f.reset(t, cx);
    assert!(matches!(next_call(&f.sent).1, Call::Older { .. }));
    assert_eq!(first(cx), Key::Answer(ITEM, 0));
}
