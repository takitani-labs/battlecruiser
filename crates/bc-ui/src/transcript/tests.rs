mod finding;
mod opening;
mod pictures;
mod printing;
mod rail;
mod selection;
mod subagents;
mod updates;

use super::Transcript;
use super::*;
use crate::store::next_call;
use bc_proto::{self as proto, *};
use gpui::{
    AppContext as _, Modifiers, MouseDownEvent, Point, ScrollDelta, ScrollWheelEvent,
    TestAppContext, VisualTestContext, point, size,
};
use gpui_component::{Root, theme::ThemeMode};
use smol::channel::Receiver;

const THREAD: ThreadId = ThreadId(1);
const TURN: TurnId = TurnId(10);
const ITEM: ItemId = ItemId(11);

impl Transcript {
    /// The row at the top, and how much of it is above.
    pub(crate) fn at(&self) -> (usize, Pixels) {
        let top = self.list.logical_scroll_top();
        (top.item_ix, top.offset_in_item)
    }

    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    /// Which row has the mark of the keyboard.
    pub(crate) fn marked(&self) -> Option<usize> {
        self.index(self.cursor?)
    }

    pub(crate) fn counts(&self) -> bool {
        self.clock.runs()
    }

    /// What came bit by bit looks as if all of it had been there when it was opened.
    pub(crate) fn assert_like_new(&self, when: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (store, previews) = (self.store.clone(), self.previews.clone());
        let new = cx.new(|cx| Transcript::new(store, previews, window, cx));
        new.update(cx, |new, cx| {
            new.show(self.conversation().cloned(), cx);
            new.model.open.clone_from(&self.model.open);
            new.rebuild(cx);
            assert_eq!(self.rows, new.rows, "{when}");
        });
    }

    /// Another one after each draw.
    pub(crate) fn last_frame(&self) -> Rc<dyn std::any::Any> {
        self.frame.clone()
    }
}

struct Fixture {
    store: Entity<Store>,
    view: Entity<Transcript>,
    sent: Receiver<Vec<u8>>,
    events: Receiver<String>,
}

fn item(content: Content) -> Item {
    Item {
        id: ITEM,
        turn: Some(TURN),
        at: 1,
        ended: None,
        status: Status::Running,
        content,
        parts: vec![],
    }
}

fn data(text: &str) -> proto::Transcript {
    let turn = Turn {
        id: TURN,
        account: Some(AccountId(1)),
        at: 0,
        by_agent: false,
        end: None,
    };
    proto::Transcript {
        page: Page {
            turns: vec![turn],
            items: vec![item(Content::Text(text.into()))],
            more: None,
        },
        ..Default::default()
    }
}

fn ended(text: &str) -> proto::Transcript {
    let mut t = data(text);
    t.page.turns[0].end = Some(End {
        at: 12,
        outcome: Outcome::Completed,
    });
    t.page.items[0].status = Status::Done;
    t
}

fn call() -> Item {
    let mut call = item(Content::Tool(Tool {
        name: "Bash".into(),
        kind: ToolKind::Command,
        label: "List".into(),
        detail: "ls".into(),
        note: String::new(),
        changed: None,
        outside: None,
    }));
    call.parts = vec![part(Format::Command, "ls")];
    call
}

fn part(format: Format, text: &str) -> Part {
    Part {
        format,
        before: 0,
        bytes: text.len() as u64,
        total: text.len() as u64,
        file: None,
        picture: None,
    }
}

fn setup(cx: &mut TestAppContext, t: proto::Transcript) -> (Fixture, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::theme::apply(ThemeMode::Dark, cx);
        keys::bind(cx);
    });
    let thread = Thread {
        id: THREAD,
        project: ProjectId(1),
        title: "Test".into(),
        state: State::Idle,
        since: 0,
        returned: 0,
        unseen: true,
        config: Config {
            mode: None,
            account: AccountId(1),
            model: None,
            effort: None,
            teleport: None,
            ultracode: false,
        },
        worktree: None,
        elsewhere: None,
        closed: None,
        snoozed: None,
        highlights: vec![],
        highlights_more: 0,
        suggestion: None,
        opened_by: None,
        approach: Default::default(),
    };
    let mut sent = None;
    let store = cx.new(|cx| {
        let (store, rx) = Store::fake(
            Shell {
                threads: vec![thread],
                ..Shell::default()
            },
            cx,
        );
        sent = Some(rx);
        store
    });
    let sent = sent.unwrap();
    let mut view = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let previews = cx.new(|cx| Previews::new(store.clone(), crate::previews::FEW, window, cx));
        let new = cx.new(|cx| Transcript::new(store.clone(), previews, window, cx));
        view = Some(new.clone());
        Root::new(new, window, cx).bordered(false)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(900.), px(400.)));
    let open = store.update(cx, |s, cx| s.conversation(THREAD, cx));
    view.update_in(cx, |v, window, cx| {
        v.show(Some(open), cx);
        v.focus(window, cx);
    });
    let (tx, events) = smol::channel::unbounded();
    store.update(cx, |_, cx| {
        cx.subscribe(&view, move |_, _, event: &TranscriptEvent, _| {
            tx.try_send(match event {
                TranscriptEvent::Picture(id, index) => format!("photo {index} of {}", id.0),
                TranscriptEvent::Pending(pictures, index) => {
                    format!("photo {index}/{}", pictures.len())
                }
                TranscriptEvent::TakeBack(request) => request.to_string(),
                TranscriptEvent::PickAccount => "pick".into(),
                TranscriptEvent::SignIn(id) => format!("sign in to {}", id.0),
                TranscriptEvent::Subagent(id) => format!("subagent {}", id.0),
                TranscriptEvent::File(named) => named.path.to_string(),
                TranscriptEvent::Leave => "leave".into(),
            })
            .unwrap();
        })
        .detach();
    });
    let (id, open) = next_call(&sent);
    assert_eq!(open, Call::Open { thread: THREAD });
    store.update(cx, |s, cx| s.reply(id, Ok(Reply::Opened(t)), cx));
    cx.run_until_parked();
    (
        Fixture {
            store,
            view,
            sent,
            events,
        },
        cx,
    )
}

impl Fixture {
    fn push(&self, msg: ServerMsg, cx: &mut VisualTestContext) {
        self.store.update(cx, |s, cx| s.push(msg, cx));
        cx.run_until_parked();
    }

    fn reset(&self, t: proto::Transcript, cx: &mut VisualTestContext) {
        self.push(
            ServerMsg::Append(Append {
                thread: THREAD,
                item: ITEM,
                at: u64::MAX,
                text: "lost".into(),
            }),
            cx,
        );
        let (id, open) = next_call(&self.sent);
        assert_eq!(open, Call::Open { thread: THREAD });
        self.store
            .update(cx, |s, cx| s.reply(id, Ok(Reply::Opened(t)), cx));
        cx.run_until_parked();
    }

    fn top(&self, cx: &VisualTestContext) -> (Key, Pixels) {
        self.view.read_with(cx, |v, _| {
            let top = v.list.logical_scroll_top();
            (v.rows[top.item_ix].key, top.offset_in_item)
        })
    }

    fn wheel(&self, by: f32, cx: &mut VisualTestContext) {
        cx.simulate_event(ScrollWheelEvent {
            position: point(px(120.), px(150.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(by))),
            ..Default::default()
        });
    }

    fn body(&self, n: u32, text: &str, cx: &mut VisualTestContext) {
        let (id, call) = next_call(&self.sent);
        assert_eq!(
            call,
            Call::Body {
                item: ITEM,
                part: n
            }
        );
        self.store
            .update(cx, |s, cx| s.reply(id, Ok(Reply::Body(text.into())), cx));
        cx.run_until_parked();
    }
}

fn advance(ms: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

#[gpui::test]
fn tail_follow_page_keys_and_reset(cx: &mut TestAppContext) {
    let source = "paragraph\n\n".repeat(120);
    let (f, cx) = setup(cx, data(&source));
    let list = f.view.read_with(cx, |v, _| v.list.clone());
    assert!(list.is_following_tail());
    let start = f.top(cx);
    f.push(
        ServerMsg::Append(Append {
            thread: THREAD,
            item: ITEM,
            at: source.len() as u64,
            text: "end".into(),
        }),
        cx,
    );
    assert_ne!(f.top(cx), start);
    f.wheel(128., cx);
    assert!(!list.is_following_tail());
    let top = f.top(cx);
    f.push(
        ServerMsg::Append(Append {
            thread: THREAD,
            item: ITEM,
            at: source.len() as u64 + 3,
            text: " grows".into(),
        }),
        cx,
    );
    assert_eq!(top, f.top(cx));
    f.reset(data(&source), cx);
    assert_eq!(top, f.top(cx));
    f.wheel(-300., cx);
    assert!(list.is_following_tail());
    cx.simulate_keystrokes("pageup");
    assert!(!list.is_following_tail());
    cx.simulate_keystrokes("pagedown");
    assert!(list.is_following_tail());
    cx.simulate_keystrokes("home");
    assert_eq!(f.top(cx), (Key::Answer(ITEM, 0), px(0.)));
    cx.simulate_keystrokes("down");
    assert_eq!(
        f.view.read_with(cx, |v, _| v.cursor),
        Some(Key::Answer(ITEM, 1))
    );
    cx.simulate_keystrokes("up end");
    assert!(list.is_following_tail());
    f.wheel(197., cx);
    f.reset(data("new"), cx);
    assert!(list.is_following_tail());
}

#[gpui::test]
fn older_rows_keep_the_same_pixel(cx: &mut TestAppContext) {
    let mut t = data(&"another\n\n".repeat(100));
    t.page.more = Some(TURN.0);
    let (f, cx) = setup(cx, t);
    cx.simulate_keystrokes("home");
    f.wheel(-46., cx);
    let top = f.top(cx);
    let (id, older) = next_call(&f.sent);
    assert_eq!(
        older,
        Call::Older {
            thread: THREAD,
            before: 10
        }
    );
    let mut page = data(&"older\n\n".repeat(50)).page;
    page.turns[0].id = TurnId(2);
    page.items[0].turn = Some(TurnId(2));
    page.items[0].id = ItemId(3);
    f.store
        .update(cx, |s, cx| s.reply(id, Ok(Reply::Older(page)), cx));
    cx.run_until_parked();
    assert_eq!(top, f.top(cx));
    assert!(
        f.view
            .read_with(cx, |v, _| v.list.logical_scroll_top().item_ix >= 50)
    );
}

#[gpui::test]
fn parts_load_once_even_when_the_call_finishes_open(cx: &mut TestAppContext) {
    let mut t = data("");
    t.page.items[0] = call();
    let (f, cx) = setup(cx, t.clone());
    assert!(f.sent.is_empty());
    cx.simulate_keystrokes("home enter");
    f.body(0, "ls", cx);
    cx.simulate_keystrokes("enter enter");
    assert!(f.sent.is_empty());
    let output = "src/socket.rs:1\n".repeat(4312);
    t.page.items[0].parts.push(part(Format::Output, &output));
    t.page.items[0].status = Status::Done;
    f.push(
        ServerMsg::Change(Change {
            thread: THREAD,
            items: t.page.items.clone(),
            turns: vec![],
            removed: vec![],
            live: None,
        }),
        cx,
    );
    f.body(1, &output, cx);
    f.reset(t, cx);
    assert!(f.sent.is_empty());
    assert_eq!(f.view.read_with(cx, |v, _| v.rows.len()), 43);
    let top = f.top(cx);
    f.view
        .update(cx, |v, cx| v.activate(Key::More((ITEM, 1), false), cx));
    assert_eq!(f.top(cx), top);
    assert_eq!(f.view.read_with(cx, |v, _| v.rows.len()), 4316);
    f.view
        .update(cx, |v, cx| v.activate(Key::More((ITEM, 1), true), cx));
    assert_eq!(f.view.read_with(cx, |v, _| v.rows.len()), 43);
}

#[gpui::test]
fn a_message_of_the_person_can_take_the_whole_row(cx: &mut TestAppContext) {
    use crate::theme::Messages;
    let mut t = data("Answer");
    t.page.items[0].content = Content::User("Hello".into());
    let (_f, cx) = setup(cx, t);
    let bubble = cx.debug_bounds("mine").unwrap();
    cx.update(|window, cx| {
        cx.set_global(Messages::Full);
        window.refresh();
    });
    cx.run_until_parked();
    let full = cx.debug_bounds("mine").unwrap();
    assert!(full.left() < bubble.left() && full.size.width > bubble.size.width * 3.);
    assert_eq!(full.right(), bubble.right());
}

#[gpui::test]
fn enter_asks_to_take_a_message_back(cx: &mut TestAppContext) {
    let mut t = data("wait");
    let request = RequestId::new_v4();
    t.live.pending.push(Pending {
        request,
        prompt: "follow up".into(),
        state: PendingState::Waiting,
    });
    let (f, cx) = setup(cx, t);
    cx.simulate_keystrokes("end enter");
    assert_eq!(f.events.try_recv().unwrap(), request.to_string());
}

#[gpui::test]
fn seen_requires_an_uninterrupted_active_second_at_the_end(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, ended(&"More text\n\n".repeat(100)));
    advance(2000, cx);
    assert!(f.sent.is_empty());
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    advance(600, cx);
    cx.deactivate_window();
    advance(900, cx);
    assert!(f.sent.is_empty());
    cx.simulate_keystrokes("home");
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    advance(1100, cx);
    assert!(f.sent.is_empty());
    cx.simulate_keystrokes("end");
    advance(999, cx);
    assert!(f.sent.is_empty());
    advance(2, cx);
    assert_eq!(
        next_call(&f.sent).1,
        Call::Seen {
            thread: THREAD,
            turn: TURN
        }
    );
    advance(3000, cx);
    assert!(f.sent.is_empty());
}

#[gpui::test]
fn a_hidden_machine_cannot_finish_the_seen_timer(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, ended("Unread"));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    advance(600, cx);
    f.view.read_with(cx, |v, _| assert!(v.seeing.is_some()));
    f.store.update(cx, |s, _| s.foreground = false);
    advance(600, cx);
    assert!(f.sent.is_empty());
    f.view.update(cx, |v, cx| v.rest(cx));
    f.store.update(cx, |s, _| s.foreground = true);
    f.view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    advance(999, cx);
    assert!(f.sent.is_empty());
    advance(2, cx);
    assert_eq!(
        next_call(&f.sent).1,
        Call::Seen {
            thread: THREAD,
            turn: TURN
        }
    );
}

#[gpui::test]
fn limit_updates_only_while_visible_and_active(cx: &mut TestAppContext) {
    let mut t = ended(&"line\n\n".repeat(60));
    t.page.turns[0].end.as_mut().unwrap().outcome = Outcome::Failed(Failure::Limit {
        name: "5-hour limit".into(),
        until: Some(now() + 10_000),
    });
    let (f, cx) = setup(cx, t);
    let ticking = |cx: &VisualTestContext| f.view.read_with(cx, |v, _| v.refresh.is_some());
    assert!(!ticking(cx));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(ticking(cx));
    cx.simulate_keystrokes("end enter");
    assert_eq!(f.events.try_recv().unwrap(), "pick");
    cx.simulate_keystrokes("home");
    assert!(!ticking(cx));
    advance(1200, cx);
    assert!(f.sent.is_empty());
    cx.simulate_keystrokes("end");
    advance(1001, cx);
    assert_eq!(
        next_call(&f.sent).1,
        Call::Seen {
            thread: THREAD,
            turn: TURN
        }
    );
    cx.deactivate_window();
    assert!(!ticking(cx));
}

#[gpui::test]
fn page_up_moves_a_full_page_on_a_tall_screen(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, data(&"paragraph\n\n".repeat(300)));
    cx.simulate_resize(size(px(900.), px(1400.)));
    let position = |cx: &VisualTestContext| {
        let (Key::Answer(_, row), offset) = f.top(cx) else {
            panic!()
        };
        px(36. * row as f32) + offset
    };
    let before = position(cx);
    cx.simulate_keystrokes("pageup");
    assert_eq!(before - position(cx), px(1400. - 42.));
}

#[gpui::test]
fn show_all_keeps_output_text_at_the_same_pixel(cx: &mut TestAppContext) {
    let mut t = data("");
    let output = (1..=4312)
        .map(|n| format!("line {n}\n"))
        .collect::<String>();
    t.page.items[0] = Item {
        parts: vec![part(Format::Output, &output)],
        ..call()
    };
    let (f, cx) = setup(cx, t);
    cx.simulate_keystrokes("home enter");
    f.body(0, &output, cx);
    cx.simulate_keystrokes("home down");
    let more = Key::More((ITEM, 0), false);
    let line_y = |cx: &VisualTestContext| {
        f.view.read_with(cx, |v, _| {
            let row = v.rows.iter().find(|r| r.text() == "line 4277").unwrap();
            v.frame.position(row.key, 0).y
        })
    };
    let y = line_y(cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(line_y(cx), y);
    cx.simulate_keystrokes("home down");
    let button_y = |cx: &VisualTestContext| {
        f.view.read_with(cx, |v, _| {
            v.list
                .bounds_for_item(v.index(more).unwrap())
                .unwrap()
                .top()
        })
    };
    let y = button_y(cx);
    assert!(y > px(0.) && y < px(400.));
    cx.simulate_keystrokes("enter");
    assert_eq!(button_y(cx), y);
}

#[gpui::test]
fn a_change_without_a_place_has_no_room_for_numbers(cx: &mut TestAppContext) {
    let mut left = |hunk: &str| {
        let diff = format!("{hunk}\n-one\n+two");
        let mut t = data("");
        t.page.items[0] = Item {
            parts: vec![part(Format::Diff, &diff)],
            ..call()
        };
        let (f, cx) = setup(cx, t);
        cx.simulate_keystrokes("home enter");
        f.body(0, &diff, cx);
        let first = Key::Body((ITEM, 0), 0);
        f.view.read_with(cx, |v, _| v.frame.position(first, 0).x)
    };
    // Two columns of 36.
    assert_eq!(left("@@ -7 +7 @@") - left("@@"), px(72.));
}

#[gpui::test]
fn show_40_preserves_a_visible_tail_line(cx: &mut TestAppContext) {
    let mut t = data("");
    let output = (1..=41).map(|n| format!("line {n}\n")).collect::<String>();
    t.page.items[0] = Item {
        parts: vec![part(Format::Output, &output)],
        ..call()
    };
    let (f, cx) = setup(cx, t);
    cx.simulate_keystrokes("home enter");
    f.body(0, &output, cx);
    cx.simulate_keystrokes("home down");
    let y = |cx: &VisualTestContext| {
        f.view.read_with(cx, |v, _| {
            let row = v.rows.iter().find(|r| r.text() == "line 7").unwrap();
            v.frame.position(row.key, 0).y
        })
    };
    let before = y(cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(y(cx), before);
    cx.simulate_keystrokes("enter");
    assert_eq!(y(cx), before);
}

fn ends(f: &Fixture, row: usize, cx: &VisualTestContext) -> Vec<(Point<Pixels>, Point<Pixels>)> {
    f.view.read_with(cx, |v, _| {
        let key = Key::Answer(ITEM, row);
        let text = v.rows.iter().find(|r| r.key == key).unwrap().text();
        let mut at = 0;
        text.split('\t')
            .map(|cell| {
                let start = at;
                at += cell.len() + 1;
                let position = |offset| v.frame.position(key, offset);
                (position(start), position(start + cell.len()))
            })
            .collect()
    })
}

#[gpui::test]
fn a_table_wraps_its_wide_columns_into_the_width_there_is(cx: &mut TestAppContext) {
    let long = "a sentence that says something. ".repeat(8);
    let text = format!("| Part | Role |\n|--|--|\n| rustc | {long} |\n| cargo | short |");
    let (f, cx) = setup(cx, data(&text));
    for width in [900., 500.] {
        cx.simulate_resize(size(px(width), px(400.)));
        cx.run_until_parked();
        let rows: Vec<_> = (0..3).map(|row| ends(&f, row, cx)).collect();
        assert!(rows.iter().all(|r| r[1].0.x == rows[0][1].0.x), "{width}");
        assert_eq!(
            rows[1][0].0.y, rows[1][0].1.y,
            "a narrow column keeps its line"
        );
        let (start, end) = rows[1][1];
        assert!(
            end.y > start.y && end.x < px(width - 12.),
            "{start:?} {end:?}"
        );
        assert!(rows[2][0].0.y > end.y);
    }
}

#[gpui::test]
fn a_table_of_many_wide_columns_scrolls_to_its_last_one(cx: &mut TestAppContext) {
    let row = |cell: &str| format!("|{}\n", format!(" {cell} |").repeat(40));
    let text = row("Column") + &row("--") + &row("a sentence that says something");
    let (f, cx) = setup(cx, data(&text));
    let key = Key::Answer(ITEM, 0);
    let at = f.view.read_with(cx, |v, _| v.frame.position(key, 0));
    cx.simulate_event(ScrollWheelEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(-90_000.), px(0.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let offset = f.view.read_with(cx, |v, _| v.horizontal[&key]);
    let heads = f.view.read_with(cx, |v, _| {
        let last = v.rows[0].text().rfind("Column").unwrap();
        v.frame.position(key, last)
    });
    let (width, right) = (744., 822.);
    assert_eq!(offset, px(40. * 160. - width));
    assert_eq!(heads.x, px(right - 160. + 10. + 1.));
}

#[gpui::test]
fn the_way_to_the_end_floats_there_only_while_it_is_out_of_sight(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, data(&"paragraph\n\n".repeat(120)));
    assert!(cx.debug_bounds("go-to-end").is_none());
    f.wheel(300., cx);
    let button = cx.debug_bounds("go-to-end").unwrap();
    assert_eq!(button.size, size(px(28.), px(28.)));
    // The column is 760 px wide, in the middle of 900.
    assert_eq!(button.right(), px(830.));
    let offset = |cx: &mut VisualTestContext| {
        let top = f.view.read_with(cx, |v, _| v.list.logical_scroll_top());
        (top.item_ix, top.offset_in_item)
    };
    let before = offset(cx);
    cx.simulate_mouse_move(button.center(), None, Modifiers::default());
    cx.simulate_event(ScrollWheelEvent {
        position: button.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(100.))),
        ..Default::default()
    });
    assert_ne!(offset(cx), before);
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(f.view.read_with(cx, |v, _| v.list.is_following_tail()));
    assert!(cx.debug_bounds("go-to-end").is_none());
}

#[gpui::test]
fn what_failed_stands_right_behind_the_calls(cx: &mut TestAppContext) {
    let mut t = ended("done");
    let answer = t.page.items.remove(0);
    for id in 11..15 {
        t.page.items.push(Item {
            id: ItemId(id),
            status: if id == 12 {
                Status::Failed
            } else {
                Status::Done
            },
            ..call()
        });
    }
    t.page.items.push(Item {
        id: ItemId(15),
        ..answer
    });
    let (_, cx) = setup(cx, t);
    let calls = cx.debug_bounds("counted").unwrap();
    let failed = cx.debug_bounds("failed").unwrap();
    assert_eq!(calls.right() + px(8.), failed.left());
}

#[gpui::test]
fn a_warning_has_a_sign_beside_its_first_line(cx: &mut TestAppContext) {
    let mut t = data("");
    t.page.items[0].content = Content::Notice(Notice::Said {
        warning: false,
        text: "Read the rules".into(),
    });
    let (f, cx) = setup(cx, t.clone());
    assert!(cx.debug_bounds("warning").is_none());
    t.page.items[0].content = Content::Notice(Notice::Said {
        warning: true,
        text: "Another model answers\n".repeat(20),
    });
    f.reset(t, cx);
    let sign = cx.debug_bounds("warning").unwrap();
    let places = f.places(cx);
    let [first, second] = [0, 1].map(|n| places[&Key::Notice(ITEM, n)]);
    assert!(first <= sign.top() && sign.bottom() < second);
}

#[gpui::test]
fn a_call_works_only_as_long_as_its_turn(cx: &mut TestAppContext) {
    let mut t = data("");
    t.page.items[0] = call();
    let (f, cx) = setup(cx, t.clone());
    assert!(cx.debug_bounds("sign Some(Working)").is_some());
    t.page.turns[0].end = Some(End {
        at: 12,
        outcome: Outcome::Completed,
    });
    f.reset(t, cx);
    assert!(cx.debug_bounds("sign Some(Background)").is_some());
    // From then on it counts minutes.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let frame = |cx: &VisualTestContext| f.view.read_with(cx, |v, _| v.last_frame());
    let before = frame(cx);
    advance(30_000, cx);
    assert!(Rc::ptr_eq(&before, &frame(cx)));
    advance(31_000, cx);
    assert!(!Rc::ptr_eq(&before, &frame(cx)));
}

/// A question and an answer each, from this turn on.
fn short_turns(first: i64, account: i64) -> Page {
    let mut page = Page::default();
    for n in first..first + 30 {
        let turn = TurnId(n * 10);
        page.turns.push(Turn {
            id: turn,
            account: Some(AccountId(account)),
            ..ended("").page.turns.remove(0)
        });
        for (id, content) in [
            (1, Content::User("What now?".into())),
            (2, Content::Text("That.".into())),
        ] {
            page.items.push(Item {
                id: ItemId(turn.0 + id),
                turn: Some(turn),
                status: Status::Done,
                ..item(content)
            });
        }
    }
    page
}

impl Fixture {
    /// Where each row in sight begins.
    fn places(&self, cx: &VisualTestContext) -> HashMap<Key, Pixels> {
        self.view.read_with(cx, |v, _| {
            let rows = v.visible();
            rows.map(|(row, bounds)| (row.key, bounds.top())).collect()
        })
    }
}

#[gpui::test]
fn a_second_account_does_not_make_the_way_up_jump(cx: &mut TestAppContext) {
    let page = short_turns(1, 1);
    let live = Live::default();
    let (f, cx) = setup(
        cx,
        proto::Transcript {
            page,
            live,
            ..Default::default()
        },
    );
    let mut other = short_turns(31, 2);
    f.push(
        ServerMsg::Change(Change {
            thread: THREAD,
            turns: vec![other.turns.remove(0)],
            items: other.items.drain(..2).collect(),
            removed: vec![],
            live: None,
        }),
        cx,
    );
    let mut steps = 0;
    loop {
        let before = f.places(cx);
        f.wheel(40., cx);
        cx.run_until_parked();
        if f.top(cx) == (Key::Message(ItemId(11), 0), px(0.)) {
            break;
        }
        let after = f.places(cx);
        let both = before
            .iter()
            .filter_map(|(k, y)| Some((k, *after.get(k)? - *y)));
        let moved: Vec<_> = both.collect();
        assert!(!moved.is_empty());
        assert!(moved.iter().all(|(_, by)| *by == px(40.)), "{moved:?}");
        steps += 1;
    }
    assert!(steps > 30);
}

#[gpui::test]
fn older_turns_of_another_account_move_nothing_in_sight(cx: &mut TestAppContext) {
    let mut page = short_turns(31, 1);
    page.more = Some(310);
    let live = Live::default();
    let (f, cx) = setup(
        cx,
        proto::Transcript {
            page,
            live,
            ..Default::default()
        },
    );
    cx.simulate_keystrokes("home");
    f.wheel(-46., cx);
    cx.run_until_parked();
    let before = f.places(cx);
    assert!(before.len() > 5);
    let (id, older) = next_call(&f.sent);
    assert!(matches!(older, Call::Older { before: 310, .. }));
    let older = Reply::Older(short_turns(1, 2));
    f.store.update(cx, |s, cx| s.reply(id, Ok(older), cx));
    cx.run_until_parked();
    assert_eq!(f.places(cx), before);
}

#[gpui::test]
fn older_turns_can_begin_what_the_agent_does_by_itself(cx: &mut TestAppContext) {
    let own = |first| {
        let mut page = short_turns(first, 1);
        for turn in &mut page.turns {
            turn.by_agent = true;
            turn.at = 1;
        }
        page.items
            .retain(|item| matches!(item.content, Content::Text(_)));
        page
    };
    let named = |f: &Fixture, cx: &VisualTestContext| -> Vec<_> {
        let rows = |v: &Transcript, _: &_| v.rows.iter().map(|row| row.key).collect::<Vec<_>>();
        let mut keys = f.view.read_with(cx, rows);
        keys.retain(|key| matches!(key, Key::Agent(_)));
        keys
    };
    let mut page = own(31);
    page.more = Some(310);
    let transcript = proto::Transcript {
        page,
        ..Default::default()
    };
    let (f, cx) = setup(cx, transcript);
    assert_eq!(named(&f, cx), [Key::Agent(TurnId(310))]);
    let mut next = own(61);
    f.push(
        ServerMsg::Change(Change {
            thread: THREAD,
            turns: vec![next.turns.remove(0)],
            items: vec![next.items.remove(0)],
            removed: vec![],
            live: None,
        }),
        cx,
    );
    assert_eq!(named(&f, cx), [Key::Agent(TurnId(310))]);
    cx.simulate_keystrokes("home");
    f.wheel(-46., cx);
    cx.run_until_parked();
    let before = f.places(cx);
    let (id, _) = next_call(&f.sent);
    f.store
        .update(cx, |s, cx| s.reply(id, Ok(Reply::Older(own(1))), cx));
    cx.run_until_parked();
    assert_eq!(named(&f, cx), [Key::Agent(TurnId(10))]);
    assert_eq!(f.places(cx), before);
}
