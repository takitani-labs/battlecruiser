mod work;

use super::panel::{TILED, WIDE, long, resize, text};
use super::shortcuts::{ONE, TWO};
use super::*;
use crate::panel::subagents::Subagents;
use crate::panel::{Says, Tab, subagents};
use crate::transcript::TranscriptEvent;
use bc_proto::{
    Activity, Append, CallError, Change, Content, End, ErrorCode, Item, ItemId, Live, Outcome,
    Page, Status, Subagent, Subagents as News, Tool, ToolKind, Transcript, Turn, TurnId,
};
use gpui::{Bounds, Pixels, ScrollDelta, ScrollWheelEvent};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const KEY: &str = "ctrl-shift-s";

pub fn agent(id: i64, parent: i64, status: Status) -> Subagent {
    Subagent {
        id: ItemId(id),
        work: None,
        parent: (parent > 0).then_some(ItemId(parent)),
        account: None,
        engine: None,
        opened: None,
        title: format!("Letter {id}"),
        sort: if id % 2 == 0 { "Explore" } else { "writer" }.into(),
        status,
        at: 0,
        ended: (status != Status::Running).then_some(5000),
        calls: 3,
        line: "Read main.rs".into(),
    }
}

fn call(turn: TurnId, s: &Subagent) -> Item {
    let tool = Tool {
        name: "Agent".into(),
        kind: ToolKind::Agent,
        label: format!("Agent: {}", s.title),
        detail: s.sort.clone(),
        note: String::new(),
        changed: None,
        outside: None,
    };
    Item {
        id: s.id,
        turn: Some(turn),
        at: s.at,
        ended: s.ended,
        status: s.status,
        content: Content::Tool(tool),
        parts: vec![],
    }
}

/// The first thread with these, of which it started those without a parent.
fn having(all: &[Subagent]) -> Transcript {
    let mut t = long(ONE);
    let direct = all.iter().filter(|s| s.parent.is_none());
    t.page.items.extend(direct.map(|s| call(TurnId(1), s)));
    t.subagents = all.to_vec();
    t
}

/// What one did: it was asked, wrote thirty texts, started `nested`, and wrote thirty more.
pub fn inside(id: i64, nested: Option<&Subagent>) -> Transcript {
    let turn = TurnId(id);
    let mut t = Transcript::default();
    t.page.turns.push(Turn {
        id: turn,
        account: Some(AccountId(1)),
        by_agent: false,
        at: 0,
        end: None,
    });
    t.page.items.push(Item {
        id: ItemId(id),
        content: Content::User("Look at this.".into()),
        ..text(turn, id)
    });
    let texts = |from: i64| (from..from + 30).map(move |id| text(turn, id));
    t.page.items.extend(texts(id + 1));
    t.page.items.extend(nested.map(|s| call(turn, s)));
    let after = nested.map_or(id + 31, |s| s.id.0 + 1000);
    t.page.items.extend(texts(after));
    t
}

/// A frame that uses a view of the last one again has none of its names, so all of it is drawn anew.
fn place(cx: &mut VisualTestContext, name: &'static str) -> Option<Bounds<Pixels>> {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.debug_bounds(name)
}

fn press(cx: &mut VisualTestContext, name: &'static str) {
    let at = place(cx, name).unwrap().center();
    cx.simulate_click(at, Modifiers::none());
}

impl Fixture {
    /// The first thread is open and has these.
    fn with(&self, all: &[Subagent], cx: &mut VisualTestContext) {
        self.opened(ONE, having(all), cx);
    }

    pub fn agents(&self, cx: &VisualTestContext) -> Entity<Subagents> {
        let view = self
            .shell
            .read_with(cx, |s, _| s.panel.made().unwrap().view());
        view.downcast().unwrap()
    }

    fn rows(&self, cx: &VisualTestContext) -> Vec<(i64, usize)> {
        self.agents(cx).read_with(cx, |v, cx| v.rows(cx))
    }

    /// The place in the subagent that is open.
    fn place(&self, cx: &VisualTestContext) -> (usize, Pixels) {
        let open = self.agents(cx).read_with(cx, |v, _| v.inside().unwrap());
        open.read_with(cx, |t, _| t.at())
    }

    pub fn news(&self, changed: Vec<Subagent>, removed: Vec<ItemId>, cx: &mut VisualTestContext) {
        let news = News {
            thread: ONE,
            changed,
            removed,
        };
        self.push(ServerMsg::Subagents(news), cx);
    }

    /// Answers when the window opens this one. What else it asked for is not looked at.
    pub fn give(&self, id: i64, t: Transcript, cx: &mut VisualTestContext) {
        self.answer(
            Call::Open {
                thread: ThreadId(id),
            },
            Reply::Opened(t),
            cx,
        );
    }

    fn answer(&self, expected: Call, reply: Reply, cx: &mut VisualTestContext) {
        loop {
            let (id, call) = next_call(&self.sent);
            if call == expected {
                return self.reply(id, reply, cx);
            }
        }
    }

    fn asked(&self) -> Vec<Call> {
        std::iter::from_fn(|| (!self.sent.is_empty()).then(|| next_call(&self.sent).1)).collect()
    }
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    width: f32,
    all: &[Subagent],
) -> (Fixture, &'a mut VisualTestContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, width);
    app.with(all, cx);
    (app, cx)
}

const RUNS: Status = Status::Running;
const DONE: Status = Status::Done;

#[gpui::test]
fn the_button_counts_those_that_run(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[]);
    let says = |app: &Fixture, cx: &mut VisualTestContext| {
        let button = place(cx, "show Subagents").is_some();
        let store = app.store.clone();
        let thread = app
            .shell
            .read_with(cx, |s, cx| s.pane.read(cx).thread().unwrap());
        let says = thread.read_with(cx, |t, cx| (subagents::ABOUT.says)(t, store.read(cx)));
        assert_eq!(button, says != Says::Nothing);
        says
    };
    let running = |n| Says::Text(format!("{n} running").into());
    assert_eq!(says(&app, cx), Says::Nothing);
    // Its key says that there are none, and Escape leaves.
    key(cx, KEY);
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    focused(cx, context::PANEL);
    key(cx, "enter down escape");
    focused(cx, context::COMPOSER);
    app.news(vec![agent(2000, 0, RUNS), agent(2001, 0, RUNS)], vec![], cx);
    assert_eq!(says(&app, cx), running(2));
    app.news(vec![agent(2000, 0, DONE)], vec![], cx);
    assert_eq!(says(&app, cx), running(1));
    app.news(vec![agent(2001, 0, Status::Failed)], vec![], cx);
    assert_eq!(says(&app, cx), Says::Quiet);
    app.news(vec![], vec![ItemId(2000), ItemId(2001)], cx);
    assert_eq!(says(&app, cx), Says::Nothing);
}

#[gpui::test]
fn the_count_reaches_the_bar_that_is_kept(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Keep));
    let (app, cx) = open(cx, WIDE, &[]);
    let header = |cx: &mut VisualTestContext| cx.debug_bounds("title").is_some();
    let button = |cx: &mut VisualTestContext| cx.debug_bounds("show Subagents");
    let busy = |id, line: &str| Subagent {
        line: line.into(),
        ..agent(id, 0, RUNS)
    };
    let both = vec![ItemId(2000), ItemId(3000)];
    for (what, changed, removed, counts) in [
        ("the first", vec![busy(2000, "a")], vec![], true),
        ("what it does", vec![busy(2000, "b")], vec![], false),
        ("one more", vec![busy(3000, "a")], vec![], true),
        ("one ended", vec![agent(3000, 0, DONE)], vec![], true),
        ("the last", vec![agent(2000, 0, DONE)], vec![], true),
        ("none", vec![], both, true),
    ] {
        key(cx, "a");
        assert!(!header(cx), "before {what}");
        app.news(changed, removed, cx);
        assert_eq!(header(cx), counts, "{what}");
        let now = button(cx);
        if counts {
            assert_eq!(now.is_some(), what != "none");
            assert_eq!(now, place(cx, "show Subagents"), "{what}");
        }
    }
}

#[gpui::test]
fn the_list_has_every_one_and_follows_them(cx: &mut TestAppContext) {
    let all = [
        agent(2000, 0, DONE),
        agent(2001, 0, RUNS),
        agent(2002, 2001, DONE),
        agent(2003, 0, RUNS),
    ];
    let (app, cx) = open(cx, WIDE, &all);
    key(cx, KEY);
    focused(cx, "Input");
    assert_eq!(app.rows(cx), [(2001, 0), (2002, 1), (2003, 0), (2000, 0)]);
    let [outer, nested] = ["subagent 2001", "subagent 2002"].map(|name| place(cx, name).unwrap());
    assert!(nested.left() > outer.left());
    assert_eq!(nested.top() - outer.top(), px(56.));
    // The cursor stays on its row when that moves.
    key(cx, "down down");
    let cursor = |cx: &VisualTestContext| app.agents(cx).read_with(cx, |v, cx| v.cursor(cx));
    assert_eq!(cursor(cx), Some(ItemId(2003)));
    app.news(vec![agent(2001, 0, DONE), agent(2004, 0, RUNS)], vec![], cx);
    let rows = [(2003, 0), (2004, 0), (2001, 0), (2002, 1), (2000, 0)];
    assert_eq!(app.rows(cx), rows);
    assert_eq!(cursor(cx), Some(ItemId(2003)));
    app.news(vec![], vec![ItemId(2003)], cx);
    assert_eq!(cursor(cx), Some(ItemId(2004)));
    key(cx, "end");
    assert_eq!(cursor(cx), Some(ItemId(2000)));
    // The daemon was away meanwhile, and has others now.
    app.push(append(9), cx);
    let now = having(&[agent(2000, 0, DONE), agent(2009, 0, RUNS)]);
    app.answer(Call::Open { thread: ONE }, Reply::Opened(now), cx);
    assert_eq!(app.rows(cx), [(2009, 0), (2000, 0)]);
    assert_eq!(cursor(cx), Some(ItemId(2000)));
}

#[gpui::test]
fn the_mark_stays_in_sight(cx: &mut TestAppContext) {
    let all: Vec<_> = (2000..2050).map(|id| agent(id, 0, RUNS)).collect();
    let (app, cx) = open(cx, TILED, &all);
    let mark = |cx: &mut VisualTestContext| {
        let id = app.agents(cx).read_with(cx, |v, cx| v.cursor(cx)).unwrap();
        let row = app.rows(cx).iter().position(|row| row.0 == id.0);
        let name = Box::leak(format!("subagent {}", id.0).into_boxed_str());
        (id.0, row.unwrap(), place(cx, name).is_some())
    };
    key(cx, KEY);
    assert_eq!(mark(cx), (2000, 0, true));
    // Nobody has moved it, so it does not go down with the one that ends.
    app.news(vec![agent(2000, 0, DONE)], vec![], cx);
    assert_eq!(mark(cx), (2001, 0, true));
    // The one that somebody went to keeps it, and the list goes there.
    key(cx, "down down");
    app.news(vec![agent(2003, 0, DONE)], vec![], cx);
    assert_eq!(mark(cx), (2003, 48, true));
    // Also when it ends out of sight.
    key(cx, &format!("home down {KEY}"));
    app.news(vec![agent(2002, 0, DONE)], vec![], cx);
    key(cx, KEY);
    assert_eq!(mark(cx), (2002, 48, true));
    key(cx, "x backspace");
    assert_eq!(mark(cx), (2001, 0, true));
    // Who scrolls away from it is left there until the tab comes back.
    let position = place(cx, "subagent 2005").unwrap().center();
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(-1000.))),
        ..Default::default()
    });
    app.news(vec![agent(2004, 0, DONE)], vec![], cx);
    assert_eq!(mark(cx), (2001, 0, false));
    key(cx, &format!("{KEY} {KEY}"));
    assert_eq!(mark(cx), (2001, 0, true));
}

#[gpui::test]
fn the_mark_is_on_the_one_that_was_open(cx: &mut TestAppContext) {
    let all: Vec<_> = (2000..2050).map(|id| agent(id, 0, RUNS)).collect();
    let (app, cx) = open(cx, TILED, &all);
    let cursor = |cx: &VisualTestContext| app.agents(cx).read_with(cx, |v, cx| v.cursor(cx));
    // The list has not been in sight yet.
    press(cx, "call 2049");
    app.give(2049, inside(2049, None), cx);
    key(cx, "escape");
    assert_eq!(cursor(cx), Some(ItemId(2049)));
    assert!(place(cx, "subagent 2049").is_some());
    press(cx, "subagent 2045");
    app.give(2045, inside(2045, None), cx);
    key(cx, "escape");
    assert_eq!(cursor(cx), Some(ItemId(2045)));
}

#[gpui::test]
fn a_row_says_what_it_does(cx: &mut TestAppContext) {
    let bare = Subagent {
        sort: String::new(),
        calls: 0,
        ..agent(2001, 0, DONE)
    };
    let all = [
        agent(2000, 0, RUNS),
        bare,
        agent(2002, 0, Status::Failed),
        agent(2003, 0, Status::Stopped),
    ];
    let (_app, cx) = open(cx, TILED, &all);
    key(cx, KEY);
    for says in [
        "2000 says Explore",
        "2000 says Working",
        "2000 says 3 calls",
        "2001 says Done",
        "2002 says Failed",
        "2003 says Stopped",
    ] {
        assert!(place(cx, says).is_some(), "{says}");
    }
    assert!(place(cx, "2001 says 0 calls").is_none());
    let line = |cx: &mut VisualTestContext, row, says| {
        place(cx, says).unwrap().left() - place(cx, row).unwrap().left()
    };
    assert!(line(cx, "subagent 2000", "2000 says Read main.rs") > px(12.));
    // Without a sort it begins where the title does.
    let bare = line(cx, "subagent 2001", "2001 says Read main.rs");
    assert_eq!(bare, px(36.));
}

#[gpui::test]
fn a_row_without_words_below_its_title_has_no_line_for_them(cx: &mut TestAppContext) {
    // One of Codex has no sort, and at first nothing that it did.
    let bare = Subagent {
        sort: String::new(),
        line: String::new(),
        calls: 0,
        ..agent(2001, 0, RUNS)
    };
    let (app, cx) = open(cx, TILED, std::slice::from_ref(&bare));
    for (list, row) in [(false, "call 2001"), (true, "subagent 2001")] {
        if list {
            key(cx, KEY);
        }
        app.news(vec![bare.clone()], vec![], cx);
        let middle = |cx: &mut VisualTestContext, name| place(cx, name).unwrap().center().y;
        assert_eq!(place(cx, "2001 says "), None, "{row}");
        assert_eq!(middle(cx, "2001 says Working"), middle(cx, row));
        let height = place(cx, row).unwrap().size.height;
        app.news(vec![agent(2001, 0, RUNS)], vec![], cx);
        assert!(place(cx, "2001 says Read main.rs").is_some(), "{row}");
        assert_eq!(place(cx, row).unwrap().size.height, height);
    }
}

#[gpui::test]
fn the_row_that_enter_opens_is_marked_from_the_first_frame(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, DONE), agent(2001, 0, RUNS)]);
    let ringed = |cx: &VisualTestContext| app.agents(cx).read_with(cx, |v, cx| v.ringed(cx));
    key(cx, KEY);
    assert_eq!(ringed(cx), Some(ItemId(2001)));
    key(cx, "down enter escape");
    assert_eq!(ringed(cx), Some(ItemId(2000)));
    key(cx, "escape");
    focused(cx, context::COMPOSER);
    assert_eq!(ringed(cx), None);
}

#[gpui::test]
fn the_filter_finds_by_title_and_sort(cx: &mut TestAppContext) {
    let all: Vec<_> = (2000..2200).map(|id| agent(id, 0, DONE)).collect();
    let (app, cx) = open(cx, TILED, &all);
    key(cx, &format!("{KEY} w r i t e r space 2 1 0"));
    let odd: Vec<_> = [2109, 2107, 2105, 2103, 2101].map(|id| (id, 0)).into();
    assert_eq!(app.rows(cx), odd);
    // One that comes meanwhile is looked at too.
    let late = Subagent {
        title: "Another 210".into(),
        ..agent(2201, 0, DONE)
    };
    app.news(vec![late, agent(2202, 0, DONE)], vec![], cx);
    assert_eq!(app.rows(cx)[0], (2201, 0));
    key(cx, "x");
    assert!(app.rows(cx).is_empty());
    key(cx, "enter escape");
    assert_eq!(app.rows(cx).len(), 202);
    focused(cx, "Input");
    key(cx, "escape");
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn three_deep_and_back_to_the_same_place(cx: &mut TestAppContext) {
    let all = [
        agent(1500, 0, DONE),
        agent(2000, 0, RUNS),
        agent(3000, 2000, RUNS),
        agent(4000, 3000, RUNS),
    ];
    let all = all.map(|s| Subagent {
        title: s.title.repeat(8),
        ..s
    });
    for width in [WIDE, TILED] {
        let (app, cx) = open(cx, width, &all);
        key(cx, &format!("{KEY} enter"));
        let mut places = vec![];
        for (id, nested) in [(2000, &all[2]), (3000, &all[3])] {
            app.give(id, inside(id, Some(nested)), cx);
            focused(cx, context::TRANSCRIPT);
            // The nested one is the first call from the top.
            key(cx, &format!("home{}", " down".repeat(31)));
            places.push(app.place(cx));
            assert!(app.place(cx).0 > 3);
            key(cx, "enter");
        }
        app.give(4000, inside(4000, None), cx);
        // Where one is has more room than the way there.
        let widths = ["back 1", "back 2", "here"].map(|name| place(cx, name).unwrap().size.width);
        assert!(widths[2] > widths[0] + widths[1], "{widths:?}");
        for (id, nested) in [(3000, &all[3]), (2000, &all[2])] {
            key(cx, "escape");
            let at = places.pop();
            assert_eq!(Some(app.place(cx)), at, "before it is here again");
            assert!(place(cx, "label").is_none(), "its rows are here");
            app.give(id, inside(id, Some(nested)), cx);
            assert_eq!(Some(app.place(cx)), at);
            focused(cx, context::TRANSCRIPT);
            // The cursor is on the row that was opened, so Enter goes there again.
            key(cx, "enter");
            app.give(nested.id.0, inside(nested.id.0, None), cx);
            key(cx, "escape");
            app.give(id, inside(id, Some(nested)), cx);
            assert_eq!(Some(app.place(cx)), at);
        }
        key(cx, "escape");
        focused(cx, "Input");
        assert_eq!(app.rows(cx).len(), 4);
        key(cx, "escape");
        focused(cx, context::COMPOSER);
        assert_eq!(app.tab(cx).is_none(), width == TILED);
    }
}

#[gpui::test]
fn the_path_keeps_something_of_every_step(cx: &mut TestAppContext) {
    let all: [_; 4] = std::array::from_fn(|i| {
        let id = 2000 + 1000 * i as i64;
        let parent = if i == 0 { 0 } else { id - 1000 };
        let one = agent(id, parent, RUNS);
        let title = one.title.repeat(8);
        Subagent { title, ..one }
    });
    let (app, cx) = open(cx, WIDE, &all);
    key(cx, KEY);
    // As narrow as a window makes it, and as somebody can.
    for width in [480., 360.] {
        app.shell.update(cx, |s, cx| {
            s.panel.width = px(width);
            cx.notify();
        });
        key(cx, "home enter");
        for (i, before) in ["back 1", "back 2", "back 3"].into_iter().enumerate() {
            let nested = TranscriptEvent::Subagent(all[i + 1].id);
            let inside = app.agents(cx).read_with(cx, |v, _| v.inside().unwrap());
            inside.update(cx, |_, cx| cx.emit(nested));
            cx.run_until_parked();
            let wide = |cx: &mut VisualTestContext, name| place(cx, name).unwrap().size.width;
            assert!(wide(cx, before) >= px(40.));
            assert!(wide(cx, "here") >= px(56.), "{width}, {before}");
            let state = [
                "3000 says Working",
                "4000 says Working",
                "5000 says Working",
            ][i];
            let edge = place(cx, "panel").unwrap().right();
            assert!(place(cx, state).unwrap().right() < edge);
        }
        key(cx, "escape escape escape escape");
        focused(cx, "Input");
    }
}

#[gpui::test]
fn one_that_ends_while_it_is_open_shows_its_report(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, RUNS)]);
    key(cx, &format!("{KEY} enter"));
    let mut t = inside(2000, None);
    t.live.activity = Activity::Working;
    let turn = t.page.turns[0].clone();
    app.give(2000, t, cx);
    let counts = |cx: &VisualTestContext| app.agents(cx).read_with(cx, |v, cx| v.counts(cx));
    assert_eq!(counts(cx), (true, false));
    let top = app.place(cx);
    let push = |items, turns, cx: &mut VisualTestContext| {
        let change = Change {
            thread: ThreadId(2000),
            turns,
            items,
            removed: vec![],
            live: None,
        };
        app.push(ServerMsg::Change(change), cx);
    };
    // It follows the end for as long as it runs.
    push(
        (3000..3010).map(|id| text(TurnId(2000), id)).collect(),
        vec![],
        cx,
    );
    assert!(app.place(cx).0 > top.0);
    let end = Turn {
        end: Some(End {
            at: 5000,
            outcome: Outcome::Completed,
        }),
        ..turn
    };
    push(vec![text(TurnId(2000), 3010)], vec![end], cx);
    app.news(vec![agent(2000, 0, DONE)], vec![], cx);
    assert_eq!(counts(cx), (false, false));
    focused(cx, context::TRANSCRIPT);
    // What it did folds into one line above the report, as in any conversation.
    key(cx, "home");
    assert_eq!(app.place(cx), (0, px(0.)));
    key(cx, "escape");
    assert_eq!(app.rows(cx), [(2000, 0)]);
}

#[gpui::test]
fn one_that_begins_with_a_call_has_space_above_it(cx: &mut TestAppContext) {
    let all = [agent(2000, 0, RUNS), agent(3000, 2000, RUNS)];
    let mut tops = vec![];
    // With older pages this is not where it begins.
    for more in [Some(2000), None] {
        let (app, cx) = open(cx, WIDE, &all);
        key(cx, &format!("{KEY} enter"));
        let mut t = inside(2000, Some(&all[1]));
        t.page.items.retain(|item| item.id == all[1].id);
        t.page.more = more;
        app.give(2000, t, cx);
        tops.push(place(cx, "call 3000").unwrap().top());
    }
    assert_eq!(tops[1] - tops[0], px(16.));
}

#[gpui::test]
fn one_that_is_taken_back_while_it_is_open_says_so(cx: &mut TestAppContext) {
    let all = [agent(2000, 0, RUNS), agent(3000, 2000, RUNS)];
    for width in [WIDE, TILED] {
        let (app, cx) = open(cx, width, &all);
        key(cx, &format!("{KEY} down enter"));
        app.give(3000, inside(3000, None), cx);
        app.news(vec![agent(2000, 0, RUNS)], vec![ItemId(3000)], cx);
        let gone = |cx: &mut VisualTestContext| place(cx, "gone").is_some();
        assert!(gone(cx));
        assert!(!app.asked().contains(&Call::Open {
            thread: ThreadId(3000)
        }));
        // The keyboard is still in the tab.
        assert_eq!(app.tab(cx), Some(Tab::Subagents));
        key(cx, "escape");
        assert!(!gone(cx));
        assert_eq!(app.rows(cx), [(2000, 0)]);
        key(cx, "enter");
        app.give(2000, inside(2000, None), cx);
        // The daemon was away meanwhile and knows neither.
        app.push(append(9), cx);
        app.answer(Call::Open { thread: ONE }, Reply::Opened(having(&[])), cx);
        assert!(gone(cx));
        key(cx, "escape");
        assert!(app.rows(cx).is_empty());
        focused(cx, context::PANEL);
    }
}

/// Text that does not continue what is there, so the window opens the thread again.
fn append(at: u64) -> ServerMsg {
    ServerMsg::Append(Append {
        thread: ONE,
        item: ItemId(1001),
        at,
        text: "lost".into(),
    })
}

#[gpui::test]
fn a_refused_one_says_why(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, DONE)]);
    key(cx, &format!("{KEY} enter"));
    let id = loop {
        let (id, call) = next_call(&app.sent);
        if call
            == (Call::Open {
                thread: ThreadId(2000),
            })
        {
            break id;
        }
    };
    let error = CallError {
        code: ErrorCode::NotFound,
        message: "There is no such thread.".into(),
    };
    assert!(place(cx, "label").is_none());
    cx.executor().advance_clock(Duration::from_millis(150));
    assert!(place(cx, "label").is_some(), "it says that it loads");
    app.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
    cx.run_until_parked();
    focused(cx, context::TRANSCRIPT);
    key(cx, "escape");
    focused(cx, "Input");
}

/// The items of one that did very much, as the daemon gives them: 200 at a time.
fn page(all: &[Item], before: i64) -> Page {
    let end = all.partition_point(|i| i.id.0 < before);
    let from = end.saturating_sub(200);
    Page {
        turns: vec![],
        items: all[from..end].to_vec(),
        more: (from > 0).then(|| all[from].id.0),
    }
}

#[gpui::test]
fn five_thousand_items_come_by_the_page_and_in_one_turn(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, RUNS), agent(2001, 0, RUNS)]);
    key(cx, &format!("{KEY} enter"));
    let turn = TurnId(2000);
    let mut all = inside(2000, None).page.items[..1].to_vec();
    // Nine calls, which make one row, and a text.
    let step = |id: i64| {
        let mut item = text(turn, id);
        if id % 10 != 8 {
            item.content = Content::Tool(Tool {
                name: "Bash".into(),
                kind: ToolKind::Command,
                label: "Read a page".into(),
                detail: String::new(),
                note: String::new(),
                changed: None,
                outside: None,
            });
        }
        item
    };
    all.extend((3000..7999).map(step));
    let newest = |cx: &mut VisualTestContext| {
        let mut t = inside(2000, None);
        t.page.items = vec![];
        let turns = std::mem::take(&mut t.page.turns);
        t.page = page(&all, i64::MAX);
        t.page.turns = turns;
        app.give(2000, t, cx);
    };
    newest(cx);
    assert!(app.asked().is_empty(), "nobody looks further back yet");
    let rows = |cx: &VisualTestContext| {
        let open = app.agents(cx).read_with(cx, |v, _| v.inside().unwrap());
        open.read_with(cx, |t, _| t.len())
    };
    assert_eq!(rows(cx), 40);
    let older = |cx: &mut VisualTestContext, before: i64| {
        let thread = ThreadId(2000);
        let reply = Reply::Older(page(&all, before));
        app.answer(Call::Older { thread, before }, reply, cx);
    };
    // Home goes to the first of what is here, and the one before it comes in above.
    key(cx, "home");
    older(cx, 7799);
    assert_eq!(rows(cx), 80);
    assert_eq!(app.place(cx).0, 40);
    key(cx, "up up up");
    let at = app.place(cx);
    // Out of sight it lets go of both pages, and it comes back to the same line.
    key(cx, KEY);
    assert!(app.asked().contains(&Call::Close {
        thread: ThreadId(2000)
    }));
    key(cx, KEY);
    assert_eq!(app.place(cx), at);
    newest(cx);
    assert_eq!((app.place(cx), rows(cx)), (at, 80));
    older(cx, 7799);
    assert_eq!((app.place(cx), rows(cx)), (at, 80));
    for before in (3199..7600).rev().step_by(200) {
        key(cx, "home");
        older(cx, before);
    }
    assert_eq!(rows(cx), 1001);
    key(cx, "home");
    assert_eq!(app.place(cx).0, 0);
    assert!(app.asked().is_empty());
    let open = app.agents(cx).read_with(cx, |v, _| v.inside().unwrap());
    open.update_in(cx, |t, window, cx| {
        t.assert_like_new("at the top", window, cx)
    });
}

#[gpui::test]
fn three_thousand_draw_only_what_is_in_sight(cx: &mut TestAppContext) {
    let status = |id| if id < 4950 { DONE } else { RUNS };
    let all: Vec<_> = (2000..5000).map(|id| agent(id, 0, status(id))).collect();
    let line = |id: i64, n: usize| Subagent {
        line: format!("Step {n}"),
        ..agent(id, 0, RUNS)
    };
    let second = |cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    };
    let counts =
        |app: &Fixture, cx: &VisualTestContext| app.agents(cx).read_with(cx, |v, cx| v.counts(cx));
    // The panel covers the conversation, which would count too.
    let (app, cx) = open(cx, TILED, &all);
    key(cx, KEY);
    let rows = app.rows(cx);
    assert_eq!(rows.len(), 3000);
    assert_eq!(rows[..2], [(4950, 0), (4951, 0)]);
    assert_eq!(rows[50..52], [(4949, 0), (4948, 0)]);
    assert!(place(cx, "subagent 4950").is_some());
    assert!(place(cx, "subagent 4980").is_none());
    let before = FRAMES.get();
    for n in 0..50 {
        app.news(vec![line(4980, n)], vec![], cx);
    }
    assert_eq!(FRAMES.get(), before, "nobody sees that one");
    app.news(vec![line(4951, 0)], vec![], cx);
    assert!(FRAMES.get() > before);
    assert_eq!(counts(&app, cx), (false, true));
    key(cx, "end");
    assert_eq!(counts(&app, cx), (false, false), "none of these runs");
    // The seconds go on in the rows alone.
    let (app, cx) = open(cx, WIDE, &all);
    key(cx, &format!("shift-f6 home {KEY}"));
    let conversation = |cx: &VisualTestContext| {
        app.shell
            .read_with(cx, |s, cx| s.pane.read(cx).last_frame(cx))
    };
    let (last, before) = (conversation(cx), FRAMES.get());
    second(cx);
    assert!(FRAMES.get() > before);
    assert!(Rc::ptr_eq(&last, &conversation(cx)));
}

#[gpui::test]
fn a_frame_for_something_else_leaves_the_list_as_it_is(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, DONE)]);
    key(cx, KEY);
    let drawings = |app: &Fixture, cx: &VisualTestContext| {
        app.agents(cx).read_with(cx, |v, cx| v.drawings(cx))
    };
    let before = (FRAMES.get(), drawings(&app, cx));
    // The field above the list marks itself as changed whenever it is drawn.
    for _ in 0..3 {
        app.shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }
    assert!(FRAMES.get() >= before.0 + 3);
    assert_eq!(drawings(&app, cx), before.1);
}

#[gpui::test]
fn a_hidden_tab_lets_go_of_everything(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, RUNS)]);
    let counts =
        |view: &Entity<Subagents>, cx: &VisualTestContext| view.read_with(cx, |v, cx| v.counts(cx));
    key(cx, KEY);
    let view = app.agents(cx);
    assert_eq!(counts(&view, cx), (false, true));
    key(cx, KEY);
    assert_eq!(counts(&view, cx), (false, false));
    app.news(vec![agent(2001, 0, RUNS)], vec![], cx);
    assert_eq!(view.read_with(cx, |v, cx| v.rows(cx).len()), 1);
    key(cx, KEY);
    assert_eq!(app.rows(cx).len(), 2);
    key(cx, "enter");
    app.give(2000, inside(2000, None), cx);
    assert_eq!(counts(&view, cx), (true, false));
    key(cx, KEY);
    assert_eq!(counts(&view, cx), (false, false));
    let close = Call::Close {
        thread: ThreadId(2000),
    };
    assert!(app.asked().contains(&close));
    let told = Rc::new(Cell::new(false));
    let tell = told.clone();
    let _watch = cx.update(|_, cx| cx.observe(&view, move |_, _| tell.set(true)));
    app.news(vec![agent(2000, 0, DONE)], vec![], cx);
    assert!(!told.get(), "it hears nothing");
    // It is open again where it was.
    key(cx, KEY);
    app.give(2000, inside(2000, None), cx);
    focused(cx, context::TRANSCRIPT);
    // Another thread lets go of it too.
    key(cx, "ctrl-2");
    assert!(app.asked().contains(&close));
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    app.push(ServerMsg::Thread(thread(1)), cx);
    assert_eq!(app.showing(cx), Some(Showing::Thread(TWO)));
}

#[gpui::test]
fn escapes_from_two_deep_stop_nothing(cx: &mut TestAppContext) {
    let all = [agent(2000, 0, RUNS), agent(3000, 2000, RUNS)];
    for size in [WIDE, TILED] {
        let (app, cx) = open(cx, size, &all);
        let live = Live {
            activity: Activity::Working,
            ..Default::default()
        };
        app.live(live, cx);
        key(cx, &format!("{KEY} enter"));
        app.give(2000, inside(2000, Some(&all[1])), cx);
        key(cx, &format!("home{} enter", " down".repeat(31)));
        app.give(3000, inside(3000, None), cx);
        app.asked();
        let stop = Call::Stop {
            thread: ONE,
            force: false,
        };
        key(cx, "escape escape");
        focused(cx, "Input");
        key(cx, "escape");
        focused(cx, context::COMPOSER);
        key(cx, "escape");
        assert!(!app.asked().contains(&stop));
        key(cx, "ctrl-.");
        assert_eq!(app.asked(), [stop]);
    }
}

#[gpui::test]
fn after_another_thread_the_tab_begins_with_its_list(cx: &mut TestAppContext) {
    let all = [agent(2000, 0, RUNS), agent(2001, 0, RUNS)];
    let (app, cx) = open(cx, TILED, &all);
    key(cx, &format!("{KEY} down enter"));
    app.give(2001, inside(2001, None), cx);
    key(cx, "home down down");
    key(cx, "ctrl-2");
    assert_eq!(app.showing(cx), Some(Showing::Thread(TWO)));
    assert_eq!(app.tab(cx), None);
    assert!(app.asked().contains(&Call::Close {
        thread: ThreadId(2001)
    }));
    assert!(place(cx, "transcript").is_some());
    key(cx, "ctrl-1");
    let again = Reply::Opened(having(&all));
    app.answer(Call::Open { thread: ONE }, again, cx);
    assert_eq!(app.tab(cx), None);
    resize(cx, WIDE);
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    focused(cx, context::COMPOSER);
    let view = app.agents(cx);
    let (inside, mark) = view.read_with(cx, |v, cx| (v.inside().is_some(), v.cursor(cx)));
    assert_eq!((inside, mark), (false, Some(ItemId(2000))));
    assert!(!app.asked().contains(&Call::Open {
        thread: ThreadId(2001)
    }));
}

#[gpui::test]
fn one_that_is_open_goes_and_comes_with_the_room(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, RUNS)]);
    key(cx, &format!("{KEY} enter"));
    app.give(2000, inside(2000, None), cx);
    key(cx, "home down down down");
    let at = app.place(cx);
    // Who reads it keeps it.
    for size in [TILED, WIDE] {
        resize(cx, size);
        focused(cx, context::PANEL);
        assert_eq!(app.place(cx), at);
    }
    // Who writes does not hear of it.
    press(cx, "field");
    resize(cx, TILED);
    assert_eq!(app.tab(cx), None);
    assert!(app.asked().contains(&Call::Close {
        thread: ThreadId(2000)
    }));
    focused(cx, context::COMPOSER);
    resize(cx, WIDE);
    app.give(2000, inside(2000, None), cx);
    assert_eq!(app.place(cx), at);
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn the_conversation_says_what_it_does_and_opens_it_in_the_panel(cx: &mut TestAppContext) {
    for width in [WIDE, TILED] {
        let (app, cx) = open(cx, width, &[agent(2000, 0, RUNS), agent(2001, 0, RUNS)]);
        let conversation = |cx: &VisualTestContext| {
            app.shell
                .read_with(cx, |s, cx| s.pane.read(cx).last_frame(cx))
        };
        let last = conversation(cx);
        let mut now = agent(2001, 0, RUNS);
        now.line = "Read lib.rs".into();
        app.news(vec![now], vec![], cx);
        assert!(!Rc::ptr_eq(&last, &conversation(cx)));
        assert!(app.asked().is_empty());
        key(cx, "shift-f6 up");
        let at = app.at(cx);
        key(cx, "enter");
        app.give(2000, inside(2000, None), cx);
        assert_eq!(app.tab(cx), Some(Tab::Subagents));
        focused(cx, context::PANEL);
        focused(cx, context::TRANSCRIPT);
        // The list is a step back, with the cursor on it, and its own key leads to the conversation.
        key(cx, "escape");
        let cursor = app.agents(cx).read_with(cx, |v, cx| v.cursor(cx));
        assert_eq!(cursor, Some(ItemId(2000)));
        key(cx, KEY);
        assert_eq!(app.tab(cx), None);
        focused(cx, context::TRANSCRIPT);
        assert_eq!(app.at(cx), at);
        // A click does the same, whatever is open there.
        press(cx, "call 2001");
        app.give(2001, inside(2001, None), cx);
        if width == WIDE {
            press(cx, "call 2000");
            app.give(2000, inside(2000, None), cx);
            assert!(place(cx, "back 1").is_none());
        }
        press(cx, "back 0");
        focused(cx, "Input");
    }
}

#[gpui::test]
fn one_opened_from_the_conversation_is_all_that_is_asked_for(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, RUNS), agent(2001, 0, RUNS)]);
    key(cx, &format!("{KEY} enter"));
    app.give(2000, inside(2000, None), cx);
    key(cx, &format!("{KEY} shift-f6 up up"));
    let at = app.at(cx);
    app.asked();
    press(cx, "call 2001");
    let asked = Call::Open {
        thread: ThreadId(2001),
    };
    assert!(app.asked().contains(&asked));
    focused(cx, context::PANEL);
    focused(cx, context::TRANSCRIPT);
    // It leads back to where one was.
    key(cx, KEY);
    focused(cx, context::TRANSCRIPT);
    assert_eq!(app.tab(cx), None);
    assert_eq!(app.at(cx), at);
}

#[gpui::test]
fn those_that_count_share_a_frame(cx: &mut TestAppContext) {
    let (_app, cx) = open(cx, WIDE, &[agent(2000, 0, RUNS)]);
    let frames = |cx: &mut VisualTestContext| {
        let tenths = (0..10).filter(|_| {
            let before = FRAMES.get();
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
            FRAMES.get() > before
        });
        tenths.count()
    };
    // A caret would blink.
    key(cx, "shift-f6");
    frames(cx);
    assert_eq!(frames(cx), 1, "the conversation alone");
    cx.executor().advance_clock(Duration::from_millis(300));
    key(cx, &format!("{KEY} shift-f6 shift-f6"));
    focused(cx, context::TRANSCRIPT);
    frames(cx);
    assert_eq!(frames(cx), 1, "with the list beside it");
}

#[gpui::test]
fn a_file_that_one_names_opens_beside_the_thread(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, DONE)]);
    key(cx, &format!("{KEY} enter"));
    let mut t = inside(2000, None);
    t.page.items.push(Item {
        content: Content::Text("It is in plan.md".into()),
        ..text(TurnId(2000), 2900)
    });
    app.give(2000, t, cx);
    app.asked();
    let open = app.agents(cx).read_with(cx, |v, _| v.inside().unwrap());
    let at = open.read_with(cx, |t, _| t.place(ItemId(2900), 12));
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(app.tab(cx), Some(Tab::File));
    let asked = Call::File {
        thread: ONE,
        path: "plan.md".into(),
        beside: None,
    };
    assert!(app.asked().contains(&asked));
}

#[gpui::test]
fn ctrl_f_filters_the_list_and_finds_in_an_open_one(cx: &mut TestAppContext) {
    let nested = agent(700, 500, Status::Done);
    let all = [agent(500, 0, Status::Running), nested.clone()];
    let (app, cx) = open(cx, WIDE, &all);
    key(cx, &format!("{KEY} ctrl-f"));
    focused(cx, "Input");
    assert!(place(cx, "find").is_none());
    key(cx, "enter");
    app.give(500, inside(500, Some(&nested)), cx);
    key(cx, "ctrl-f l e t t e r");
    focused(cx, context::FIND);
    // The name of the one that it started, as its row has it.
    assert!(place(cx, "found 1 of 1").is_some());
    let mut named = nested;
    named.title = "Letter to a letter".into();
    app.news(vec![named], vec![], cx);
    assert!(place(cx, "found 1 of 2").is_some());
    key(cx, "escape");
    assert!(place(cx, "find").is_none());
    focused(cx, context::PANEL);
    focused(cx, context::TRANSCRIPT);
}

#[gpui::test]
fn the_first_step_without_the_list_is_the_one_in_the_conversation(cx: &mut TestAppContext) {
    let all = [agent(2000, 0, RUNS), agent(3000, 2000, RUNS)];
    let (app, cx) = open(cx, WIDE, &all);
    app.push(ServerMsg::Off([Feature::Subagents].into()), cx);
    cx.update(|w, cx| {
        app.shell
            .update(cx, |s, cx| s.open_subagent(ItemId(99), w, cx))
    });
    assert_eq!(app.tab(cx), None);
    key(cx, "ctrl-shift-s shift-f6 enter");
    app.give(2000, inside(2000, Some(&all[1])), cx);
    focused(cx, context::TRANSCRIPT);
    assert!(place(cx, "tab Subagents").is_some());
    assert!(place(cx, "show Subagents").is_none());
    assert!(place(cx, "back 0").is_none());
    app.shell.read_with(cx, |s, _| {
        assert_eq!(s.panel.guest, Some(Tab::Subagents));
        assert!(!s.panel.tabs().any(|(a, _)| a.tab == Tab::Subagents));
    });
    key(cx, &format!("home{} enter", " down".repeat(31)));
    app.give(3000, inside(3000, None), cx);
    assert!(place(cx, "back 0").is_none());
    assert!(place(cx, "back 1").is_some());
    key(cx, "escape");
    app.give(2000, inside(2000, Some(&all[1])), cx);
    focused(cx, context::TRANSCRIPT);
    assert!(place(cx, "back 1").is_none());
    key(cx, "home down down down escape");
    let at = app.place(cx);
    focused(cx, context::COMPOSER);
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    key(cx, KEY);
    focused(cx, context::PANEL);
    focused(cx, context::TRANSCRIPT);
    key(cx, "escape");
    focused(cx, context::COMPOSER);
    resize(cx, TILED);
    assert_eq!(app.tab(cx), None);
    app.push(
        ServerMsg::Off([Feature::Subagents, Feature::Changes].into()),
        cx,
    );
    resize(cx, WIDE);
    app.give(2000, inside(2000, Some(&all[1])), cx);
    assert_eq!(app.place(cx), at);
    app.push(ServerMsg::Off([Feature::Changes].into()), cx);
    assert!(place(cx, "show Subagents").is_some());
    assert!(place(cx, "back 0").is_some());
    assert_eq!(app.place(cx), at);
    app.push(ServerMsg::Off([Feature::Subagents].into()), cx);
    assert_eq!(app.tab(cx), None);
    press(cx, "call 2000");
    app.give(2000, inside(2000, None), cx);
    let at = place(cx, "tab Subagents").unwrap().center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    focused(cx, context::TRANSCRIPT);
    key(cx, KEY);
    assert_eq!(app.tab(cx), None);
}

#[gpui::test]
fn an_unknown_subagent_does_not_search_the_open_one(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, RUNS)]);
    app.push(ServerMsg::Off([Feature::Subagents].into()), cx);
    press(cx, "call 2000");
    let mut t = inside(2000, None);
    t.page.more = Some(2000);
    app.give(2000, t, cx);
    cx.update(|w, cx| {
        app.shell
            .update(cx, |s, cx| s.reveal_inside(ItemId(99), ItemId(100), w, cx))
    });
    cx.run_until_parked();
    assert!(app.asked().is_empty());
}

#[gpui::test]
fn a_guest_belongs_to_neither_another_thread_nor_the_next_window(cx: &mut TestAppContext) {
    use crate::shell::view::View;
    for change in ["ctrl-2", "ctrl-n", "reload"] {
        let (app, cx) = open(cx, WIDE, &[agent(2000, 0, RUNS)]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("view");
        let view: View = serde_json::from_str(r#"{"thread":1}"#).unwrap();
        cx.update(|w, cx| {
            app.shell
                .update(cx, |s, cx| s.go_on(view, path.clone(), w, cx))
        });
        app.push(ServerMsg::Off([Feature::Subagents].into()), cx);
        press(cx, "call 2000");
        app.give(2000, inside(2000, None), cx);
        assert_eq!(app.tab(cx), Some(Tab::Subagents));
        cx.update(|w, cx| app.shell.update(cx, |s, cx| s.save_view_now(w, cx)));
        let saved = View::read(&path);
        let data = serde_json::to_value(&saved).unwrap();
        assert_eq!(data["thread"], 1);
        assert!(data["panel"].is_null());
        if change == "reload" {
            cx.update(|w, cx| app.shell.update(cx, |s, cx| s.go_on(saved, path, w, cx)));
        } else {
            key(cx, change);
        }
        app.push(ServerMsg::Off(Default::default()), cx);
        key(cx, "ctrl-1");
        app.shell.read_with(cx, |s, _| {
            assert!(s.panel.guest.is_none() && s.panel.back.is_none());
            assert_eq!(s.panel.tab(), None);
        });
    }
}

#[gpui::test]
fn a_subagent_looks_up_a_folder_in_its_parent_thread(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, DONE)]);
    key(cx, &format!("{KEY} enter"));
    let mut t = inside(2000, None);
    t.page.items.push(Item {
        content: Content::Text("See `src/`".into()),
        ..text(TurnId(2000), 2900)
    });
    app.give(2000, t, cx);
    app.asked();
    let open = app.agents(cx).read_with(cx, |v, _| v.inside().unwrap());
    let at = open.read_with(cx, |t, _| t.place(ItemId(2900), 5));
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::Find {
            thread: ONE,
            path: "src/".into(),
            beside: None
        }
    );
    app.reply(
        id,
        Reply::Found {
            path: "/work/src".into(),
            kind: bc_proto::FileKind::Folder,
        },
        cx,
    );
    shows_folder("/work/src", cx);
}

#[gpui::test]
fn corner_card_tracks_subagents_and_opens_them_in_the_panel(cx: &mut TestAppContext) {
    let all = [
        agent(2000, 0, DONE),
        agent(2001, 0, Status::Failed),
        agent(2002, 0, RUNS),
    ];
    let (app, cx) = open(cx, WIDE, &all);
    let corner_counts =
        |cx: &VisualTestContext| app.shell.read_with(cx, |s, cx| s.corner.read(cx).counts());
    assert!(place(cx, "corner subagents").is_some());
    assert!(place(cx, "corner agent 2002").is_some());
    assert!(place(cx, "corner previous").is_some());
    assert!(place(cx, "corner agent 2000").is_none());
    assert!(corner_counts(cx));

    // Expanding Previous agents reveals completed and failed entries in newest-first order.
    press(cx, "corner previous");
    assert!(place(cx, "corner agent 2001").is_some());
    assert!(place(cx, "corner agent 2000").is_some());

    // Collapsing turns the card into a compact pill and stops its 1-second clock.
    press(cx, "corner toggle");
    assert!(place(cx, "corner subagents").is_none());
    assert!(place(cx, "corner pill").is_some());
    assert!(!corner_counts(cx));

    // Clicking the pill expands the card back.
    press(cx, "corner pill");
    assert!(place(cx, "corner subagents").is_some());
    assert!(corner_counts(cx));

    // Opening Find hides the corner card; closing Find brings it back.
    key(cx, "ctrl-f");
    assert!(place(cx, "corner subagents").is_none());
    assert!(!corner_counts(cx));
    key(cx, "escape");
    assert!(place(cx, "corner subagents").is_some());

    // Clicking an agent in the corner card opens it in the right panel and hides the card.
    press(cx, "corner agent 2002");
    app.give(2002, inside(2002, None), cx);
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    assert!(place(cx, "corner subagents").is_none());
    assert!(!corner_counts(cx));

    // Closing the panel brings the corner card back.
    key(cx, KEY);
    assert_eq!(app.tab(cx), None);
    assert!(place(cx, "corner subagents").is_some());

    // Clicking the panel button on the card opens the Subagents list.
    press(cx, "corner open panel");
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    assert!(place(cx, "subagent 2002").is_some());

    // Turning Subagents off hides the corner card and stops its clock.
    key(cx, KEY);
    app.push(ServerMsg::Off([Feature::Subagents].into()), cx);
    assert!(place(cx, "corner subagents").is_none());
    assert!(place(cx, "corner pill").is_none());
    assert!(!corner_counts(cx));
}

#[gpui::test]
fn corner_card_does_not_tick_when_idle_or_redraw_on_line_only_updates(cx: &mut TestAppContext) {
    let all = [agent(2000, 0, DONE), agent(2001, 0, DONE)];
    let (app, cx) = open(cx, TILED, &all);
    let corner_counts =
        |cx: &VisualTestContext| app.shell.read_with(cx, |s, cx| s.corner.read(cx).counts());
    // On a tiled window with no running agents it starts collapsed as a pill and never ticks.
    assert!(place(cx, "corner pill").is_some());
    assert!(!corner_counts(cx));
    press(cx, "corner pill");
    assert!(place(cx, "corner subagents").is_some());
    assert!(!corner_counts(cx));

    // Progress-only updates (line/calls) do not force extra frames while the panel is closed.
    app.news(vec![agent(2002, 0, RUNS)], vec![], cx);
    assert!(place(cx, "corner agent 2002").is_some());
    let before = FRAMES.get();
    for n in 0..20 {
        let updated = Subagent {
            calls: n + 4,
            line: format!("Step {n}"),
            ..agent(2002, 0, RUNS)
        };
        app.news(vec![updated], vec![], cx);
    }
    assert_eq!(
        FRAMES.get(),
        before,
        "corner card ignores line/calls updates for off-screen rows"
    );
}

#[gpui::test]
fn delegated_thread_opens_its_real_thread_in_panel_and_jumps_to_main(cx: &mut TestAppContext) {
    let child_id = ThreadId(90);
    let child_thread = Thread {
        opened_by: Some(ONE),
        state: bc_proto::State::Approval,
        title: "Codex review".into(),
        ..thread(90)
    };
    let delegated = Subagent {
        id: ItemId(2050),
        opened: Some(child_id),
        engine: Some("codex".into()),
        account: Some(AccountId(1)),
        title: "Codex review".into(),
        sort: "gpt-6.3-astra · xhigh".into(),
        ..agent(2050, 0, RUNS)
    };
    let (app, cx) = open(cx, WIDE, std::slice::from_ref(&delegated));
    app.push(ServerMsg::Thread(child_thread), cx);

    // Appears in the corner card and clicking it opens the real child thread in the side panel.
    assert!(place(cx, "corner agent 2050").is_some());
    assert!(place(cx, "2050 says Approval").is_some());
    app.asked();
    press(cx, "corner agent 2050");
    app.give(child_id.0, long(child_id), cx);
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    assert!(place(cx, "open thread").is_some());

    // Escape inside the delegated thread steps back to the Subagents list.
    focused(cx, context::TRANSCRIPT);
    key(cx, "escape");
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    assert!(place(cx, "subagent 2050").is_some());

    // Re-entering and clicking the jump button opens the delegated thread as the main conversation.
    press(cx, "subagent 2050");
    app.give(child_id.0, long(child_id), cx);
    assert!(place(cx, "open thread").is_some());
    press(cx, "open thread");
    assert_eq!(app.showing(cx), Some(Showing::Thread(child_id)));
}

#[gpui::test]
fn legacy_opened_by_thread_without_item_still_shows_in_corner_and_panel(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[]);
    assert!(place(cx, "corner subagents").is_none());
    let child_id = ThreadId(91);
    app.push(
        ServerMsg::Thread(Thread {
            opened_by: Some(ONE),
            state: bc_proto::State::Working,
            title: "Kimi check".into(),
            ..thread(91)
        }),
        cx,
    );
    assert!(place(cx, "corner agent 91").is_some());
    app.asked();
    press(cx, "corner agent 91");
    app.give(child_id.0, long(child_id), cx);
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    key(cx, "escape");
    assert_eq!(app.rows(cx), [(91, 0)]);

    // Once a real delegated item arrives for the same child thread, the list replaces the legacy row without duplicating.
    let real = Subagent {
        id: ItemId(2060),
        opened: Some(child_id),
        engine: Some("kimi".into()),
        account: Some(AccountId(1)),
        title: "Kimi check".into(),
        ..agent(2060, 0, RUNS)
    };
    app.news(vec![real], vec![], cx);
    assert_eq!(app.rows(cx), [(2060, 0)]);
}

#[gpui::test]
fn outside_subagent_without_session_log_shows_notice_until_items_arrive(cx: &mut TestAppContext) {
    let kimi = Subagent {
        id: ItemId(2070),
        engine: Some("kimi".into()),
        calls: 0,
        line: String::new(),
        ..agent(2070, 0, DONE)
    };
    let codex = Subagent {
        id: ItemId(2071),
        engine: Some("codex".into()),
        calls: 0,
        line: String::new(),
        ..agent(2071, 0, RUNS)
    };
    let failed = Subagent {
        id: ItemId(2072),
        engine: Some("codex".into()),
        calls: 0,
        line: String::new(),
        ..agent(2072, 0, Status::Failed)
    };
    let (app, cx) = open(cx, WIDE, &[kimi, codex, failed]);
    let empty_turn = |id: i64, outcome: Option<Outcome>| {
        let activity = if outcome.is_none() {
            Activity::Working
        } else {
            Activity::Resting
        };
        Transcript {
            page: Page {
                turns: vec![Turn {
                    id: TurnId(id),
                    account: Some(AccountId(1)),
                    by_agent: false,
                    at: 1000,
                    end: outcome.map(|outcome| End { at: 5000, outcome }),
                }],
                items: vec![],
                more: None,
            },
            live: Live {
                activity,
                ..Live::default()
            },
            subagents: vec![],
            albums: vec![],
        }
    };

    // An ACP outside agent without a session reader shows the notice and Escape still steps back.
    key(cx, KEY);
    press(cx, "subagent 2070");
    app.give(2070, empty_turn(2070, Some(Outcome::Completed)), cx);
    assert!(place(cx, "no transcript").is_some());
    key(cx, "escape");
    assert!(place(cx, "subagent 2070").is_some());

    // A Codex outside agent without items shows the notice while running, then clears it once an item arrives.
    press(cx, "subagent 2071");
    app.give(2071, empty_turn(2071, None), cx);
    assert!(place(cx, "no transcript").is_some());
    app.push(
        ServerMsg::Change(Change {
            thread: ThreadId(2071),
            turns: vec![],
            items: vec![text(TurnId(2071), 20710)],
            removed: vec![],
            live: None,
        }),
        cx,
    );
    assert!(place(cx, "no transcript").is_none());
    key(cx, "escape");

    // A failed outside agent keeps its failure notice visible instead of showing the empty-log message.
    press(cx, "subagent 2072");
    app.give(
        2072,
        empty_turn(
            2072,
            Some(Outcome::Failed(bc_proto::Failure::Agent {
                message: "process exited".into(),
            })),
        ),
        cx,
    );
    assert!(place(cx, "no transcript").is_none());
}
