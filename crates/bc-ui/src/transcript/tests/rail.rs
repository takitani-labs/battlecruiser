use super::*;
use crate::theme::Width;
use gpui::Modifiers;

fn long_turns(count: usize, start_turn: i64) -> Page {
    let mut page = Page::default();
    let long_answer = "Detailed answer paragraph.\n\n".repeat(30);
    for n in 0..count {
        let base = (start_turn + n as i64) * 10;
        let turn = TurnId(base);
        page.turns.push(Turn {
            id: turn,
            account: Some(AccountId(1)),
            by_agent: false,
            at: 1000 * (n as i64 + 1),
            end: Some(End {
                at: 1000 * (n as i64 + 1) + 500,
                outcome: Outcome::Completed,
            }),
        });
        page.items.push(Item {
            id: ItemId(base + 1),
            turn: Some(turn),
            at: 1000 * (n as i64 + 1),
            ended: None,
            status: Status::Done,
            content: Content::User(format!("Prompt number {}", start_turn + n as i64).into()),
            parts: vec![],
        });
        page.items.push(Item {
            id: ItemId(base + 2),
            turn: Some(turn),
            at: 1000 * (n as i64 + 1) + 100,
            ended: Some(1000 * (n as i64 + 1) + 500),
            status: Status::Done,
            content: Content::Text(long_answer.clone()),
            parts: vec![],
        });
    }
    page
}

#[gpui::test]
fn alt_up_and_alt_down_step_through_prompts_and_back_to_end(cx: &mut TestAppContext) {
    let t = proto::Transcript {
        page: long_turns(4, 1),
        ..Default::default()
    };
    let (f, cx) = setup(cx, t);
    cx.simulate_resize(size(px(1240.), px(600.)));
    cx.run_until_parked();

    assert_eq!(f.view.read_with(cx, |v, _| v.rail_anchors()), 4);
    assert_eq!(
        f.view
            .read_with(cx, |v, _| v.rail_label(0).map(str::to_owned)),
        Some("Prompt number 1".into())
    );
    assert_eq!(f.view.read_with(cx, |v, _| v.rail_active()), Some(3));
    assert!(f.view.read_with(cx, |v, _| v.list.is_following_tail()));

    // At the bottom of a long reply to prompt #4: first Alt+Up jumps straight to prompt #4.
    cx.simulate_keystrokes("alt-up");
    assert_eq!(f.top(cx).0, Key::Message(ItemId(41), 0));
    assert_eq!(f.view.read_with(cx, |v, _| v.rail_active()), Some(3));
    assert!(!f.view.read_with(cx, |v, _| v.list.is_following_tail()));

    // Stepping up visits #3, #2, #1 in order.
    cx.simulate_keystrokes("alt-up");
    assert_eq!(f.top(cx).0, Key::Message(ItemId(31), 0));
    assert_eq!(f.view.read_with(cx, |v, _| v.rail_active()), Some(2));

    cx.simulate_keystrokes("alt-up");
    assert_eq!(f.top(cx).0, Key::Message(ItemId(21), 0));
    assert_eq!(f.view.read_with(cx, |v, _| v.rail_active()), Some(1));

    cx.simulate_keystrokes("alt-up");
    assert_eq!(f.top(cx).0, Key::Message(ItemId(11), 0));
    assert_eq!(f.view.read_with(cx, |v, _| v.rail_active()), Some(0));

    // Stepping down visits #2, #3, #4 and then returns to the end of the conversation.
    cx.simulate_keystrokes("alt-down");
    assert_eq!(f.top(cx).0, Key::Message(ItemId(21), 0));
    cx.simulate_keystrokes("alt-down alt-down");
    assert_eq!(f.top(cx).0, Key::Message(ItemId(41), 0));
    cx.simulate_keystrokes("alt-down");
    assert!(f.view.read_with(cx, |v, _| v.list.is_following_tail()));

    // Clicking an anchor in the labeled rail jumps directly to that prompt.
    let anchor = cx.debug_bounds("rail anchor 1").unwrap().center();
    cx.simulate_click(anchor, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(f.top(cx).0, Key::Message(ItemId(21), 0));
    assert_eq!(f.view.read_with(cx, |v, _| v.rail_active()), Some(1));
    assert!(f.view.update(cx, |v, _| v.selected_text()).is_none());

    // Clicking the rail's prev/next buttons steps prompts as well.
    let prev = cx.debug_bounds("rail prev prompt").unwrap().center();
    cx.simulate_click(prev, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(f.top(cx).0, Key::Message(ItemId(11), 0));

    let next = cx.debug_bounds("rail next prompt").unwrap().center();
    cx.simulate_click(next, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(f.top(cx).0, Key::Message(ItemId(21), 0));
}

#[gpui::test]
fn prompt_rail_adapts_to_available_margin_and_width_setting(cx: &mut TestAppContext) {
    let t = proto::Transcript {
        page: long_turns(3, 1),
        ..Default::default()
    };
    let (_f, cx) = setup(cx, t);

    // Wide viewport (1240px, Standard 760px -> 240px margin): labeled rail without overlap.
    cx.simulate_resize(size(px(1240.), px(600.)));
    cx.run_until_parked();
    let labeled = cx.debug_bounds("prompt rail labeled").unwrap();
    assert!(cx.debug_bounds("prompt rail compact").is_none());
    assert!(labeled.right() < px(240.));

    // Medium viewport (920px, Standard 760px -> 80px margin): compact tick ribbon without overlap.
    cx.simulate_resize(size(px(920.), px(600.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("prompt rail labeled").is_none());
    let compact = cx.debug_bounds("prompt rail compact").unwrap();
    assert!(compact.right() < px(80.));

    // Narrow viewport (820px, Standard 760px -> 30px margin): hidden completely.
    cx.simulate_resize(size(px(820.), px(600.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("prompt rail labeled").is_none());
    assert!(cx.debug_bounds("prompt rail compact").is_none());

    // Wide viewport again, then Width::Full leaves no margin so the rail hides.
    cx.simulate_resize(size(px(1400.), px(600.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("prompt rail labeled").is_some());

    cx.update(|window, cx| {
        cx.set_global(Width::Full);
        window.refresh();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("prompt rail labeled").is_none());
    assert!(cx.debug_bounds("prompt rail compact").is_none());
}

#[gpui::test]
fn alt_up_and_rail_load_older_pages_when_more_exist(cx: &mut TestAppContext) {
    let mut page = long_turns(2, 3);
    page.more = Some(30);
    let t = proto::Transcript {
        page,
        ..Default::default()
    };
    let (f, cx) = setup(cx, t);
    cx.simulate_resize(size(px(1240.), px(600.)));
    cx.run_until_parked();

    assert!(cx.debug_bounds("rail load older").is_some());

    // Jump to #4, then #3 (oldest loaded prompt).
    cx.simulate_keystrokes("alt-up alt-up");
    assert_eq!(f.top(cx).0, Key::Message(ItemId(31), 0));
    // Scrolling near row 0 triggers Call::Older; drain or reply with older turns.
    let (id, call) = next_call(&f.sent);
    assert_eq!(
        call,
        Call::Older {
            thread: THREAD,
            before: 30
        }
    );

    // Pressing Alt+Up while the older page is in flight queues the jump to prompt #2.
    cx.simulate_keystrokes("alt-up");
    let older = long_turns(2, 1);
    f.store
        .update(cx, |s, cx| s.reply(id, Ok(Reply::Older(older)), cx));
    cx.run_until_parked();

    assert_eq!(f.top(cx).0, Key::Message(ItemId(21), 0));
    assert_eq!(f.view.read_with(cx, |v, _| v.rail_anchors()), 4);
    assert!(cx.debug_bounds("rail load older").is_none());
}

#[gpui::test]
fn rail_virtualizes_many_prompts_and_stays_idle(cx: &mut TestAppContext) {
    let mut page = Page::default();
    for n in 1..=1500i64 {
        let turn = TurnId(n * 10);
        page.turns.push(Turn {
            id: turn,
            account: Some(AccountId(1)),
            by_agent: false,
            at: n * 1000,
            end: Some(End {
                at: n * 1000 + 500,
                outcome: Outcome::Completed,
            }),
        });
        page.items.push(Item {
            id: ItemId(turn.0 + 1),
            turn: Some(turn),
            at: n * 1000,
            ended: None,
            status: Status::Done,
            content: Content::User(format!("Prompt #{n}").into()),
            parts: vec![],
        });
        page.items.push(Item {
            id: ItemId(turn.0 + 2),
            turn: Some(turn),
            at: n * 1000 + 100,
            ended: Some(n * 1000 + 500),
            status: Status::Done,
            content: Content::Text("Short reply.\n\nSecond paragraph.".into()),
            parts: vec![],
        });
    }
    let (f, cx) = setup(
        cx,
        proto::Transcript {
            page,
            ..Default::default()
        },
    );
    cx.simulate_resize(size(px(1240.), px(600.)));
    cx.run_until_parked();

    assert_eq!(f.view.read_with(cx, |v, _| v.rail_anchors()), 1500);
    assert_eq!(f.view.read_with(cx, |v, _| v.rail_active()), Some(1499));
    assert!(cx.debug_bounds("prompt rail labeled").is_some());

    // Idle check: no extra draws after settling.
    let frame = |cx: &VisualTestContext| f.view.read_with(cx, |v, _| v.last_frame());
    let before = frame(cx);
    advance(30_000, cx);
    assert!(Rc::ptr_eq(&before, &frame(cx)));
}

#[gpui::test]
fn pending_prompt_appears_in_rail_and_jumps_on_click(cx: &mut TestAppContext) {
    let mut t = proto::Transcript {
        page: long_turns(2, 1),
        ..Default::default()
    };
    let request = RequestId::from_u128(42);
    t.live.pending.push(Pending {
        request,
        prompt: "Queued follow up".into(),
        state: PendingState::Waiting,
    });
    let (f, cx) = setup(cx, t);
    cx.simulate_resize(size(px(1240.), px(600.)));
    cx.run_until_parked();

    assert_eq!(f.view.read_with(cx, |v, _| v.rail_anchors()), 3);
    cx.simulate_keystrokes("home");
    assert_eq!(f.view.read_with(cx, |v, _| v.rail_active()), Some(0));

    let pending_anchor = cx.debug_bounds("rail anchor 2").unwrap().center();
    cx.simulate_click(pending_anchor, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(f.view.read_with(cx, |v, _| v.rail_active()), Some(2));
    assert!(f.view.read_with(cx, |v, _| {
        v.visible().any(|(r, _)| r.key == Key::Pending(request, 0))
    }));
}
