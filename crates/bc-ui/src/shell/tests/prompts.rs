use super::grid::place;
use super::panel::{TILED, WIDE, long, resize, text};
use super::shortcuts::ONE;
use super::*;
use crate::panel::{Tab, prompts::Prompts};
use bc_proto::{
    Append, CallError, Change, Content, ErrorCode, ItemId, Live, Page, Pending, PendingState,
    PromptEntry, RequestId, Status, Transcript, Turn, TurnId, Unsent,
};
use gpui::MouseButton;

const KEY: &str = "ctrl-shift-y";

fn entry(id: i64, unsent: bool) -> PromptEntry {
    PromptEntry {
        id: ItemId(id),
        at: id * 1000,
        unsent,
        prompt: format!("Café number {id}").into(),
    }
}

fn open(cx: &mut TestAppContext, width: f32, t: Transcript) -> (Fixture, &mut VisualTestContext) {
    let (app, cx) = setup(cx, snapshot(1));
    resize(cx, width);
    app.opened(ONE, t, cx);
    assert!(place(cx, "show Prompts").is_some());
    assert!(app.sent.is_empty());
    key(cx, KEY);
    assert_eq!(app.tab(cx), Some(Tab::Prompts));
    focused(cx, context::PROMPTS);
    (app, cx)
}

impl Fixture {
    fn prompts(&self, cx: &VisualTestContext) -> Entity<Prompts> {
        let view = self
            .shell
            .read_with(cx, |s, _| s.panel.made().unwrap().view());
        view.downcast().unwrap()
    }

    fn page_of_prompts(
        &self,
        before: Option<i64>,
        entries: Vec<PromptEntry>,
        more: bool,
        cx: &mut VisualTestContext,
    ) {
        let (id, call) = self.call();
        assert_eq!(
            call,
            Call::Prompts {
                thread: ONE,
                before: before.map(ItemId)
            }
        );
        let more = more.then(|| entries.last().unwrap().id);
        self.reply(
            id,
            Reply::Prompts(bc_proto::Prompts {
                pending: vec![],
                entries,
                more,
            }),
            cx,
        );
    }

    fn unsent(&self, added: Option<PromptEntry>, removed: Vec<ItemId>, cx: &mut VisualTestContext) {
        self.push(
            ServerMsg::Unsent(Unsent {
                thread: ONE,
                added,
                removed,
            }),
            cx,
        );
    }

    fn refuse_prompt_call(&self, expected: Call, cx: &mut VisualTestContext) {
        let (id, call) = self.call();
        assert_eq!(call, expected);
        let error = CallError {
            code: ErrorCode::Denied,
            message: "Try later.".into(),
        };
        self.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn filtering_loads_ten_thousand_prompts_and_reaches_the_end_of_a_megabyte(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, Transcript::default());
    let view = app.prompts(cx);
    let state = |cx: &VisualTestContext| view.read_with(cx, |s, cx| s.state(cx));
    let page = |last: i64| {
        (last - 49..=last)
            .rev()
            .map(|n| entry(n, false))
            .collect::<Vec<_>>()
    };
    app.page_of_prompts(None, page(10_000), true, cx);
    assert!(app.sent.is_empty());
    key(cx, "c a f e space e n d");
    focused(cx, "Input");
    assert!(place(cx, "Loading prompts").is_some());
    for last in (100..=9950).rev().step_by(50) {
        app.page_of_prompts(Some(last + 1), page(last), true, cx);
    }
    let mut final_page = page(50);
    let huge = format!("{}END Café", "a".repeat(1024 * 1024 - 9));
    final_page[49].prompt = huge.clone().into();
    app.page_of_prompts(Some(51), final_page, false, cx);
    assert_eq!(state(cx).0, (1, 10_000));
    assert!(place(cx, "Loading prompts").is_none());
    assert!(place(cx, "prompt 0").unwrap().size.height <= px(170.));
    key(cx, "escape end ctrl-c");
    assert_eq!(state(cx).1, 9999);
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), huge);
    key(cx, "home pagedown");
    assert!(state(cx).1 > 1);
    key(cx, "pageup home down down up");
    assert_eq!(state(cx).1, 1);
    key(cx, "ctrl-f");
    focused(cx, "Input");
    key(cx, "escape");
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn unsent_prompts_can_be_deleted_or_written_in_front_of_the_draft(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, TILED, Transcript::default());
    app.page_of_prompts(None, vec![entry(5, true), entry(4, false)], false, cx);
    let view = app.prompts(cx);
    key(cx, "down delete");
    assert!(app.sent.is_empty());
    key(cx, "up delete");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::DeleteUnsent {
            thread: ONE,
            id: ItemId(5)
        }
    );
    app.unsent(None, vec![ItemId(5)], cx);
    app.reply(id, Reply::Done, cx);
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).0, (1, 1));
    app.unsent(Some(entry(6, true)), vec![], cx);
    app.push(
        ServerMsg::Draft {
            place: bc_proto::Place::Thread(ONE),
            prompt: "own".into(),
        },
        cx,
    );
    key(cx, "enter");
    assert_eq!(app.draft(cx), "Café number 6\n\nown");
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn pending_read_and_removed_messages_keep_their_order_and_buttons(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, long(ONE));
    app.page_of_prompts(None, vec![entry(5, false)], false, cx);
    let request = RequestId::new_v4();
    app.live(
        Live {
            pending: vec![Pending {
                request,
                prompt: "new".into(),
                state: PendingState::Waiting,
            }],
            ..Default::default()
        },
        cx,
    );
    let view = app.prompts(cx);
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).0, (2, 2));
    key(cx, "ctrl-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "new");
    let mut message = text(TurnId(1), 2000);
    message.content = Content::User("new".into());
    app.push(
        ServerMsg::Change(Change {
            thread: ONE,
            items: vec![message],
            turns: vec![],
            removed: vec![],
            live: Some(Live::default()),
        }),
        cx,
    );
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).0, (2, 2));
    let write = place(cx, "Write again 0").unwrap().center();
    cx.simulate_click(write, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(app.draft(cx), "new");
    focused(cx, context::COMPOSER);
    key(cx, KEY);
    let row = place(cx, "prompt 0").unwrap().center();
    cx.simulate_click(row, Modifiers::none());
    cx.run_until_parked();
    focused(cx, context::TRANSCRIPT);
    app.push(
        ServerMsg::Change(Change {
            thread: ONE,
            items: vec![],
            turns: vec![],
            removed: vec![ItemId(2000)],
            live: None,
        }),
        cx,
    );
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).0, (1, 1));
}

#[gpui::test]
fn enter_uncovers_and_loads_an_older_message(cx: &mut TestAppContext) {
    let mut t = long(ThreadId(100));
    t.page.more = Some(100);
    let (app, cx) = open(cx, TILED, t);
    app.page_of_prompts(None, vec![entry(5, false)], false, cx);
    key(cx, "enter");
    focused(cx, context::TRANSCRIPT);
    assert_eq!(app.tab(cx), None);
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::Older {
            thread: ONE,
            before: 100
        }
    );
    let mut message = text(TurnId(4), 5);
    message.content = Content::User(entry(5, false).prompt);
    let page = Page {
        turns: vec![Turn {
            id: TurnId(4),
            account: Some(AccountId(1)),
            by_agent: false,
            at: 0,
            end: None,
        }],
        items: vec![message],
        more: None,
    };
    app.reply(id, Reply::Older(page), cx);
    let bounds = place(cx, "transcript").unwrap();
    app.shell.read_with(cx, |s, cx| {
        let view = s.pane.read(cx).transcript().read(cx);
        assert_eq!(view.marked(), Some(view.at().0));
        assert!(bounds.contains(&view.place_in_message(ItemId(5), 0)));
    });
    key(cx, "ctrl-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "Café number 5"
    );
}

#[gpui::test]
fn pages_arrive_near_the_end_and_changes_above_keep_the_same_row_in_sight(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, Transcript::default());
    app.page_of_prompts(
        None,
        (51..=100).rev().map(|i| entry(i, false)).collect(),
        true,
        cx,
    );
    for _ in 0..42 {
        key(cx, "down");
    }
    app.page_of_prompts(
        Some(51),
        (1..=50).rev().map(|i| entry(i, false)).collect(),
        false,
        cx,
    );
    let top = place(cx, "prompt 42").unwrap().top();
    app.unsent(Some(entry(101, true)), vec![], cx);
    assert_eq!(place(cx, "prompt 43").unwrap().top(), top);
    key(cx, "ctrl-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "Café number 58"
    );
}

#[gpui::test]
fn idle_streaming_and_hidden_tabs_do_no_work(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Keep));
    let (app, cx) = open(cx, WIDE, Transcript::default());
    app.page_of_prompts(None, vec![entry(1, false)], false, cx);
    let view = app.prompts(cx);
    let state = |cx: &VisualTestContext| view.read_with(cx, |s, cx| s.state(cx));
    let before = (FRAMES.get(), state(cx));
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    assert_eq!((FRAMES.get(), state(cx)), before);
    let mut answer = text(TurnId(2), 3);
    answer.ended = None;
    answer.status = Status::Running;
    app.push(
        ServerMsg::Change(Change {
            thread: ONE,
            turns: vec![Turn {
                id: TurnId(2),
                account: Some(AccountId(1)),
                by_agent: false,
                at: 0,
                end: None,
            }],
            items: vec![answer],
            removed: vec![],
            live: None,
        }),
        cx,
    );
    let append = Append {
        thread: ONE,
        item: ItemId(3),
        at: "Line 3.".len() as u64,
        text: " More.".into(),
    };
    app.push(ServerMsg::Append(append), cx);
    let thread = app.store.update(cx, |s, cx| s.conversation(ONE, cx));
    thread.read_with(cx, |t, _| {
        let last = t.transcript().unwrap().page.items.last().unwrap();
        assert_eq!(last.content, Content::Text("Line 3. More.".into()));
    });
    assert_eq!(state(cx), before.1);
    app.say(cx);
    assert_eq!(state(cx), before.1);
    key(cx, KEY);
    let hidden = state(cx);
    app.unsent(Some(entry(2, true)), vec![], cx);
    assert_eq!(state(cx), hidden);
    assert!(app.sent.is_empty());
    key(cx, KEY);
    app.page_of_prompts(None, vec![entry(2, true), entry(1, false)], false, cx);
    assert_eq!(state(cx).0, (2, 2));
}

#[gpui::test]
fn delete_edits_the_filter_and_tab_keeps_it_for_the_list(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, Transcript::default());
    app.page_of_prompts(None, vec![entry(15, true), entry(14, true)], false, cx);
    let view = app.prompts(cx);
    let count = |cx: &VisualTestContext| view.read_with(cx, |s, cx| s.state(cx)).0;
    key(cx, "1 4 shift-left ctrl-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "4");
    key(cx, "delete delete");
    assert!(app.sent.is_empty());
    assert_eq!(count(cx), (2, 2));
    key(cx, "tab");
    focused(cx, context::PROMPTS);
    key(cx, "5");
    focused(cx, "Input");
    assert_eq!(count(cx), (1, 2));
    key(cx, "tab ctrl-f ctrl-a ctrl-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "15");
    key(cx, "tab delete");
    assert_eq!(
        app.call().1,
        Call::DeleteUnsent {
            thread: ONE,
            id: ItemId(15)
        }
    );
}

#[gpui::test]
fn the_filter_survives_reconnection_and_a_late_page_cannot_undo_a_deletion(
    cx: &mut TestAppContext,
) {
    let (mut app, cx) = open(cx, WIDE, Transcript::default());
    app.unsent(None, vec![ItemId(5)], cx);
    app.page_of_prompts(None, vec![entry(5, true), entry(4, true)], false, cx);
    let view = app.prompts(cx);
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).0, (1, 1));
    key(cx, "4 ctrl-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "Café number 4"
    );
    app.store.update(cx, |s, cx| {
        s.receive(vec![Event::Down(Down::Lost("closed".into()))], cx)
    });
    cx.run_until_parked();
    let (send, sent) = smol::channel::unbounded();
    app.sent = sent;
    app.store
        .update(cx, |s, cx| s.receive(vec![Event::Up { send }], cx));
    let (id, call) = app.call();
    assert_eq!(call, Call::Watch);
    app.reply(id, Reply::Shell(snapshot(1)), cx);
    app.opened(ONE, Transcript::default(), cx);
    app.page_of_prompts(None, vec![entry(14, true), entry(6, false)], false, cx);
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).0, (1, 2));
    key(cx, "tab delete");
    assert_eq!(
        app.call().1,
        Call::DeleteUnsent {
            thread: ONE,
            id: ItemId(14)
        }
    );
}

#[gpui::test]
fn end_fetches_every_remaining_page(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, Transcript::default());
    let view = app.prompts(cx);
    key(cx, "end");
    for top in [150, 100, 50] {
        let page = (top - 49..=top).rev().map(|i| entry(i, false)).collect();
        app.page_of_prompts((top != 150).then_some(top + 1), page, top != 50, cx);
    }
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).1, 149);
    assert!(place(cx, "prompt 149").is_some());
}

#[gpui::test]
fn a_scrollbar_beside_the_buttons_moves_the_list_and_then_rests(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, Transcript::default());
    app.page_of_prompts(
        None,
        (1..=100).rev().map(|i| entry(i, true)).collect(),
        false,
        cx,
    );
    let panel = place(cx, "panel").unwrap();
    let button = place(cx, "Delete unsent prompt 0").unwrap();
    assert!(button.right() <= panel.right() - px(crate::theme::GUTTER));
    let track = point(panel.right() - px(6.), panel.bottom() - px(60.));
    cx.simulate_mouse_move(track, None, Modifiers::none());
    cx.simulate_click(track, Modifiers::none());
    cx.run_until_parked();
    assert!(place(cx, "prompt 0").is_none());
    assert!(app.sent.is_empty());
    let frames = FRAMES.get();
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    assert_eq!(frames, FRAMES.get());
}

#[gpui::test]
fn a_click_does_not_follow_the_index_to_a_different_prompt(cx: &mut TestAppContext) {
    for name in ["Delete unsent prompt 0", "Write again 0", "prompt 0"] {
        for removed in [false, true] {
            let (app, cx) = open(cx, WIDE, Transcript::default());
            app.page_of_prompts(None, vec![entry(2, true), entry(1, true)], false, cx);
            let at = place(cx, name).unwrap().center();
            cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
            if removed {
                app.unsent(None, vec![ItemId(2)], cx);
            } else {
                app.unsent(Some(entry(3, true)), vec![], cx);
            }
            cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
            assert!(app.sent.is_empty(), "{name}");
            assert_eq!(app.draft(cx), "", "{name}");
            focused(cx, context::PROMPTS);
        }
    }
}

#[gpui::test]
fn a_refused_first_page_can_be_retried_without_leaving_the_tab(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, Transcript::default());
    app.refuse_prompt_call(
        Call::Prompts {
            thread: ONE,
            before: None,
        },
        cx,
    );
    assert!(place(cx, "Try later.").is_some());
    let retry = place(cx, "Try again").unwrap().center();
    assert!(app.sent.is_empty());
    cx.simulate_click(retry, Modifiers::none());
    cx.run_until_parked();
    app.page_of_prompts(None, vec![entry(1, false)], false, cx);
    assert!(place(cx, "Try later.").is_none());
    assert!(place(cx, "prompt 0").is_some());
}

#[gpui::test]
fn a_lost_page_shows_why_until_the_filter_starts_again_after_reconnect(cx: &mut TestAppContext) {
    let (mut app, cx) = open(cx, WIDE, Transcript::default());
    let page = (2..=51).rev().map(|id| entry(id, false)).collect();
    app.page_of_prompts(None, page, true, cx);
    assert!(app.sent.is_empty());
    key(cx, "4");
    assert_eq!(
        app.call().1,
        Call::Prompts {
            thread: ONE,
            before: Some(ItemId(2)),
        }
    );
    app.store.update(cx, |s, cx| {
        s.receive(vec![Event::Down(Down::Lost("closed".into()))], cx)
    });
    cx.run_until_parked();
    assert!(place(cx, "The connection was lost before the daemon answered.").is_some());
    let retry = place(cx, "Try again").unwrap().center();
    cx.simulate_click(retry, Modifiers::none());
    cx.run_until_parked();
    assert!(place(cx, "There was no connection to the daemon.").is_some());
    assert!(place(cx, "Try again").is_some());
    assert!(place(cx, "Loading prompts").is_none());
    assert!(app.sent.is_empty());
    let (send, sent) = smol::channel::unbounded();
    app.sent = sent;
    app.store
        .update(cx, |s, cx| s.receive(vec![Event::Up { send }], cx));
    let (id, call) = app.call();
    assert_eq!(call, Call::Watch);
    app.reply(id, Reply::Shell(snapshot(1)), cx);
    app.opened(ONE, Transcript::default(), cx);
    app.page_of_prompts(None, vec![entry(14, true), entry(6, false)], false, cx);
    let view = app.prompts(cx);
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).0, (1, 2));
    assert!(place(cx, "Try again").is_none());
}

#[gpui::test]
fn drawing_near_a_refused_page_does_not_retry_it_but_moving_or_filtering_does(
    cx: &mut TestAppContext,
) {
    let (app, cx) = open(cx, WIDE, Transcript::default());
    app.page_of_prompts(None, vec![entry(3, true), entry(2, false)], true, cx);
    let next = Call::Prompts {
        thread: ONE,
        before: Some(ItemId(2)),
    };
    app.refuse_prompt_call(next.clone(), cx);
    for _ in 0..3 {
        assert!(place(cx, "prompt 0").is_some());
        assert!(place(cx, "Try later.").is_some());
        assert!(place(cx, "Try again").is_some());
        assert!(app.sent.is_empty());
    }
    key(cx, "down");
    app.refuse_prompt_call(next, cx);
    key(cx, "2");
    app.page_of_prompts(Some(2), vec![entry(1, false)], false, cx);
    let view = app.prompts(cx);
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).0, (1, 3));
    assert!(place(cx, "Try later.").is_none());
}

#[gpui::test]
fn a_refused_deletion_leaves_the_filter_and_rows_until_the_next_action(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, Transcript::default());
    app.page_of_prompts(None, vec![entry(14, true), entry(6, true)], false, cx);
    key(cx, "4 tab delete");
    app.refuse_prompt_call(
        Call::DeleteUnsent {
            thread: ONE,
            id: ItemId(14),
        },
        cx,
    );
    assert!(place(cx, "Try later.").is_some());
    assert!(place(cx, "Try again").is_none());
    assert!(place(cx, "prompt 0").is_some());
    let view = app.prompts(cx);
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).0, (1, 2));
    key(cx, "ctrl-c");
    assert!(place(cx, "Try later.").is_none());
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "Café number 14"
    );
}

#[gpui::test]
fn removing_an_answer_does_not_redraw_the_prompts(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Keep));
    let (app, cx) = open(cx, WIDE, long(ONE));
    app.page_of_prompts(None, vec![entry(5, false)], false, cx);
    let view = app.prompts(cx);
    let before = view.read_with(cx, |s, cx| s.state(cx));
    app.push(
        ServerMsg::Change(Change {
            thread: ONE,
            items: vec![],
            turns: vec![],
            removed: vec![ItemId(1200)],
            live: None,
        }),
        cx,
    );
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)), before);
}

#[gpui::test]
fn a_change_below_the_loaded_page_leaves_no_gap(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, Transcript::default());
    app.page_of_prompts(None, vec![entry(5, false), entry(4, false)], true, cx);
    let mut old = text(TurnId(1), 1);
    old.content = Content::User(entry(1, false).prompt);
    app.push(
        ServerMsg::Change(Change {
            thread: ONE,
            items: vec![old],
            turns: vec![],
            removed: vec![],
            live: None,
        }),
        cx,
    );
    let view = app.prompts(cx);
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).0, (2, 2));
    app.page_of_prompts(
        Some(4),
        (1..=3).rev().map(|i| entry(i, false)).collect(),
        false,
        cx,
    );
    assert_eq!(view.read_with(cx, |s, cx| s.state(cx)).0, (5, 5));
    key(cx, "down down ctrl-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "Café number 3"
    );
}

#[gpui::test]
fn only_the_preview_replaces_a_tab_mark_with_its_title(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, Transcript::default());
    let mut row = entry(1, true);
    let raw = "Read [Tab #12 Weekly report]";
    row.prompt = raw.into();
    app.page_of_prompts(None, vec![row], false, cx);
    assert!(place(cx, "Read Weekly report").is_some());
    key(cx, "1 2 ctrl-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), raw);
    key(cx, "enter");
    assert_eq!(app.draft(cx), raw);
}
