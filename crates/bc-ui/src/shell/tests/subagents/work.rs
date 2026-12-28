//! What is no subagent, and has a list of its own.

use super::*;
use bc_proto::{End, Follow, Format, Outcome, Part, Printed, Sort, Work};

const KEY: &str = "ctrl-shift-b";

fn work(id: i64, sort: Sort, status: Status) -> Subagent {
    Subagent {
        title: format!("Job {id}"),
        sort: sort.name().into(),
        work: Some(Work {
            sort,
            command: format!("./job.sh {id}"),
            note: String::new(),
        }),
        calls: 0,
        line: String::new(),
        ..agent(id, 0, status)
    }
}

fn command(id: i64, status: Status) -> Subagent {
    work(id, Sort::Command, status)
}

fn item(turn: Option<TurnId>, s: &Subagent) -> Item {
    let part = |format, file| Part {
        format,
        before: 0,
        bytes: 0,
        total: 0,
        file,
        picture: None,
    };
    let file = format!("/tmp/{}.output", s.id.0);
    let mut item = call(TurnId(1), s);
    item.turn = turn;
    item.parts = vec![
        part(Format::Command, None),
        part(Format::Output, Some(file)),
    ];
    item
}

/// All there is in the entry of some work.
fn alone(s: &Subagent) -> Transcript {
    let mut t = Transcript::default();
    t.page.items.push(item(None, s));
    t
}

const fn last(id: i64) -> Follow {
    Follow {
        item: ItemId(id),
        whole: false,
    }
}

const fn whole(id: i64) -> Follow {
    Follow {
        item: ItemId(id),
        whole: true,
    }
}

fn lines(n: usize) -> String {
    (0..n).map(|n| format!("line {n}\n")).collect()
}

impl Fixture {
    fn printed(&self, of: Follow, text: &str, cx: &mut VisualTestContext) {
        let news = Printed {
            of,
            before: 0,
            keep: 0,
            text: text.into(),
            gone: false,
        };
        self.push(ServerMsg::Printed(news), cx);
    }

    /// Which outputs the window began to follow and which it let go of.
    fn followed(&self) -> (Vec<Follow>, Vec<Follow>) {
        let (mut new, mut gone) = (vec![], vec![]);
        for call in self.asked() {
            match call {
                Call::Follow(of) => new.push(of),
                Call::Unfollow(of) => gone.push(of),
                _ => {}
            }
        }
        new.sort_by_key(|of| of.item);
        gone.sort_by_key(|of| of.item);
        (new, gone)
    }

    /// Beside the names of the two tabs.
    fn says(&self, cx: &VisualTestContext) -> [Option<String>; 2] {
        let thread = self.shell.read_with(cx, |s, cx| s.pane.read(cx).thread());
        let thread = thread.unwrap();
        [subagents::ABOUT, subagents::BACKGROUND].map(|about| {
            let says = thread.read_with(cx, |t, cx| (about.says)(t, self.store.read(cx)));
            says.text().map(|says| says.to_string())
        })
    }
}

#[gpui::test]
fn subagents_and_other_work_have_a_tab_each(cx: &mut TestAppContext) {
    const ALONE: &str =
        "The agent works alone so far. When it starts a subagent, you can follow that here.";
    const NOTHING: &str = "Nothing runs in the background. When the agent leaves a command running, you can follow that here.";
    let other = Sort::Other("dream".into());
    let jobs = [
        command(2002, DONE),
        work(2003, Sort::Monitor, RUNS),
        work(2004, other, RUNS),
    ];
    let agents = [agent(2000, 0, DONE), agent(2001, 0, RUNS)];
    let both = [&agents[..], &jobs[..]].concat();
    let (some, more) = (&[2001, 2000][..], &[2003, 2004, 2002][..]);
    // What is over has no count. A subagent that is over still has a button, and other work has none.
    for (all, says, buttons, rows) in [
        (
            &agents[..],
            [Some("1 running"), None],
            [true, false],
            [some, &[]],
        ),
        (
            &jobs[..],
            [None, Some("2 running")],
            [false, true],
            [&[], more],
        ),
        (
            &both[..],
            [Some("1 running"), Some("2 running")],
            [true, true],
            [some, more],
        ),
        (&agents[..1], [None, None], [true, false], [&[2000], &[]]),
        (&jobs[..1], [None, None], [false, false], [&[], &[2002]]),
        (&[], [None, None], [false, false], [&[], &[]]),
    ] {
        let (app, cx) = open(cx, WIDE, all);
        assert_eq!(app.says(cx).each_ref().map(Option::as_deref), says);
        let shown = ["show Subagents", "show Background"].map(|name| place(cx, name).is_some());
        assert_eq!(shown, buttons);
        let tabs = [
            (super::KEY, Tab::Subagents, ALONE),
            (KEY, Tab::Background, NOTHING),
        ];
        for ((open, tab, nothing), rows) in tabs.into_iter().zip(rows) {
            key(cx, open);
            assert_eq!(app.tab(cx), Some(tab));
            let ids: Vec<_> = app.rows(cx).iter().map(|row| row.0).collect();
            assert_eq!(ids, rows);
            assert_eq!(place(cx, nothing).is_some(), rows.is_empty());
        }
    }
}

#[gpui::test]
fn what_a_subagent_left_running_says_whose_it_is(cx: &mut TestAppContext) {
    let of = |id, parent| Subagent {
        parent: Some(ItemId(parent)),
        ..command(id, RUNS)
    };
    // One of a subagent that is over, and one of a subagent that nobody knows.
    let all = [
        agent(2000, 0, DONE),
        of(2001, 2000),
        of(2002, 1999),
        command(2003, RUNS),
    ];
    let (app, cx) = open(cx, TILED, &all);
    key(cx, KEY);
    assert_eq!(app.rows(cx), [(2001, 0), (2002, 0), (2003, 0)]);
    assert!(place(cx, "2001 by Letter 2000").is_some());
    // The subagent itself is over, and stands so in its own list.
    key(cx, super::KEY);
    assert_eq!(app.rows(cx), [(2000, 0)]);
    assert!(place(cx, "2000 says Done").is_some());
}

/// Somebody who looks at the commands opens a subagent in the conversation.
#[gpui::test]
fn a_subagent_opens_in_its_own_tab(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, RUNS), command(2001, RUNS)]);
    key(cx, KEY);
    let id = ItemId(2000);
    app.shell.update_in(cx, |s, window, cx| {
        s.open_subagent(id, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    app.give(2000, inside(2000, None), cx);
    key(cx, KEY);
    assert_eq!(app.rows(cx), [(2001, 0)]);
}

#[gpui::test]
fn the_tabs_have_room_at_any_width(cx: &mut TestAppContext) {
    let runs = |id| [agent(id, 0, RUNS), command(id + 1, RUNS)];
    let all: Vec<_> = (0..12).flat_map(|n| runs(2000 + 2 * n)).collect();
    let (_, cx) = open(cx, WIDE, &all);
    let tabs = [
        "tab Subagents",
        "tab Background",
        "tab Terminal",
        "tab Changes",
        "tab Pictures",
    ];
    for open in [super::KEY, KEY] {
        key(cx, open);
        // The narrowest one, the first, and the widest.
        for x in [1240., 1060., 700.] {
            let from = place(cx, "edge").unwrap().center();
            let to = gpui::point(px(x), from.y);
            cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            for _ in 0..2 {
                cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
            }
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            let tabs = tabs.map(|name| place(cx, name).unwrap());
            for (one, next) in tabs.iter().zip(&tabs[1..]) {
                assert!(one.size.width >= px(32.) && one.right() < next.left());
            }
            let way = place(cx, "way out").unwrap();
            assert!(tabs[4].right() < way.left(), "at {x}");
        }
    }
}

#[gpui::test]
fn a_row_says_what_sort_of_work_it_is_and_how_it_ended(cx: &mut TestAppContext) {
    let mut failed = command(2001, Status::Failed);
    failed.work.as_mut().unwrap().note = "exit 2".into();
    failed.line = "No such page".into();
    let mut without_code = command(2005, Status::Failed);
    without_code.work.as_mut().unwrap().note = "failed".into();
    let all = [
        command(2000, RUNS),
        failed,
        work(2002, Sort::Monitor, Status::Stopped),
        work(2003, Sort::Other("dream".into()), DONE),
        command(2004, Status::Failed),
        without_code,
    ];
    let (app, cx) = open(cx, TILED, &all);
    key(cx, KEY);
    for says in [
        "2000 says Command",
        "2000 says Running",
        "2001 says Failed, exit 2",
        "2001 says No such page",
        "2002 says Monitor",
        "2002 says Stopped",
        "2003 says dream",
        "2003 says Done",
        "2004 says Failed",
        "2005 says Failed",
    ] {
        assert!(place(cx, says).is_some(), "{says}");
    }
    let pictures: std::collections::HashSet<_> = (all[1..4].iter())
        .chain([&agent(1, 0, DONE)])
        .map(|s| crate::subagent::picture(s, None))
        .collect();
    assert_eq!(pictures.len(), 4);
    // A subagent has the mark of who runs it, and a command has none.
    let account = app
        .store
        .read_with(cx, |s, _| s.account(AccountId(1)).cloned());
    let marks =
        [&agent(1, 0, DONE), &all[1]].map(|s| crate::subagent::picture(s, account.as_ref()));
    assert_eq!(marks[0], "bc/agents/claude.svg");
    assert!(!marks[1].starts_with("bc/agents"));
    // One that a command started has its own, whether its account is known or not.
    let outside = Subagent {
        engine: Some("codex".into()),
        ..agent(1, 0, DONE)
    };
    for account in [None, account.as_ref()] {
        let mark = crate::subagent::picture(&outside, account);
        assert_eq!(mark, "bc/agents/codex.svg");
    }
    // What was typed finds it too.
    key(cx, "j o b . s h space 2 0 0 3");
    assert_eq!(app.rows(cx), [(2003, 0)]);
    key(cx, "x");
    assert!(place(cx, "Nothing matches \"job.sh 2003x\".").is_some());
}

#[gpui::test]
fn a_row_shows_the_line_that_its_program_printed_last(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[agent(2000, 0, RUNS), command(2001, RUNS)]);
    app.asked();
    key(cx, KEY);
    assert_eq!(app.followed(), (vec![last(2001)], vec![]));
    for line in ["page 1", "page 2"] {
        app.printed(last(2001), line, cx);
        let says = Box::leak(format!("2001 says {line}").into_boxed_str());
        assert!(place(cx, says).is_some(), "{line}");
    }
    // The daemon reads the file once more after the end, and says then what the last line was.
    app.news(vec![command(2001, DONE)], vec![], cx);
    assert!(place(cx, "2001 says page 2").is_some());
    let line = "page 3".into();
    let entry = Subagent {
        line,
        ..command(2001, DONE)
    };
    app.news(vec![entry], vec![], cx);
    assert!(place(cx, "2001 says page 3").is_some());
    assert_eq!(app.followed(), (vec![], vec![last(2001)]));
}

#[gpui::test]
fn of_thousands_only_those_in_sight_are_followed(cx: &mut TestAppContext) {
    let all: Vec<_> = (2000..5000).map(|id| command(id, RUNS)).collect();
    let (app, cx) = open(cx, TILED, &all);
    app.asked();
    // Closed it costs nothing.
    app.news(vec![command(4000, RUNS)], vec![], cx);
    assert_eq!(app.followed(), (vec![], vec![]));
    key(cx, KEY);
    let (first, gone) = app.followed();
    assert!(first.len() < 30 && gone.is_empty(), "{}", first.len());
    assert_eq!(first[0], last(2000));
    key(cx, "end");
    let (new, gone) = app.followed();
    assert_eq!(gone, first);
    assert!(new.len() < 30 && new.contains(&last(4999)));
    // Nothing is drawn for one that is on its way from before.
    let before = FRAMES.get();
    app.printed(last(2000), "late", cx);
    assert_eq!(FRAMES.get(), before);
    key(cx, KEY);
    assert_eq!(app.followed(), (vec![], new.clone()));
    key(cx, KEY);
    assert_eq!(app.followed(), (new.clone(), vec![]));
    key(cx, "x x x");
    assert_eq!(app.followed(), (vec![], new));
}

/// Such as those of a window on another workspace. The next one follows again.
#[gpui::test]
fn the_list_lets_go_when_it_gets_no_frames(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, &[command(2000, RUNS)]);
    app.asked();
    key(cx, KEY);
    assert_eq!(app.followed(), (vec![last(2000)], vec![]));
    let output = app
        .store
        .update(cx, |s, cx| s.output(last(2000), cx).downgrade());
    cx.update(|_, cx| {
        let news = move |cx: &mut App| {
            let _ = output.update(cx, |_, cx| cx.notify());
        };
        news(cx);
        cx.defer(news);
    });
    assert_eq!(app.followed(), (vec![last(2000)], vec![last(2000)]));
}

#[gpui::test]
fn nothing_is_drawn_while_nobody_looks_at_what_runs(cx: &mut TestAppContext) {
    // The agent is done, and what it started goes on.
    let mut t = having(&[command(2000, RUNS)]);
    t.page.turns[0].end = Some(End {
        at: 0,
        outcome: Outcome::Completed,
    });
    t.live.background = vec!["./job.sh 2000".into()];
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, t, cx);
    // A caret would blink.
    key(cx, "shift-f6 end");
    app.asked();
    let before = FRAMES.get();
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    assert_eq!(FRAMES.get(), before);
    assert!(app.asked().is_empty());
}

#[gpui::test]
fn an_entry_shows_all_that_its_program_printed(cx: &mut TestAppContext) {
    let all = [command(2000, RUNS)];
    for width in [WIDE, TILED] {
        let (app, cx) = open(cx, width, &all);
        key(cx, &format!("{KEY} enter"));
        app.give(2000, alone(&all[0]), cx);
        let command = Call::Body {
            item: ItemId(2000),
            part: 0,
        };
        app.answer(command, Reply::Body("./job.sh 2000".into()), cx);
        assert_eq!(app.followed().0, [whole(2000)]);
        app.printed(whole(2000), &lines(3000), cx);
        let view = app.agents(cx).read_with(cx, |v, _| v.inside().unwrap());
        // The command, and every line.
        let len = |cx: &VisualTestContext| view.read_with(cx, |t, _| t.len());
        assert_eq!(len(cx), 3001);
        let bottom = app.place(cx);
        assert!(bottom.0 > 2900);
        let before = FRAMES.get();
        app.printed(whole(2000), &lines(3001), cx);
        assert_eq!(app.place(cx).0, bottom.0 + 1);
        assert_eq!(FRAMES.get(), before + 1);
        // The mark went along with the end.
        let marked = |cx: &VisualTestContext| view.read_with(cx, |t, _| t.marked());
        assert_eq!(marked(cx), Some(3001));
        key(cx, "up");
        app.printed(whole(2000), &lines(3002), cx);
        assert_eq!(marked(cx), Some(3000));
        key(cx, "pageup pageup");
        assert_eq!(app.followed(), (vec![], vec![whole(2000)]));
        let place = app.place(cx);
        app.printed(whole(2000), &lines(3400), cx);
        assert_eq!((len(cx), app.place(cx)), (3003, place));
        key(cx, "end");
        assert_eq!(app.followed(), (vec![whole(2000)], vec![]));
        key(cx, KEY);
        assert_eq!(app.followed(), (vec![], vec![whole(2000)]));
        key(cx, KEY);
        app.give(2000, alone(&all[0]), cx);
        assert_eq!(app.followed().0, [whole(2000)]);
        // Another thread lets go of it too.
        key(cx, "ctrl-2");
        assert_eq!(app.followed().1, [whole(2000)]);
    }
}

#[gpui::test]
fn what_is_over_opens_at_its_end(cx: &mut TestAppContext) {
    let entry = command(2000, DONE);
    let (app, cx) = open(cx, TILED, std::slice::from_ref(&entry));
    key(cx, &format!("{KEY} enter"));
    app.give(2000, alone(&entry), cx);
    for (part, text) in [(0, "./job.sh 2000".into()), (1, lines(3000))] {
        let item = ItemId(2000);
        app.answer(Call::Body { item, part }, Reply::Body(text), cx);
    }
    let view = app.agents(cx).read_with(cx, |v, _| v.inside().unwrap());
    let marked = view.read_with(cx, |t, _| (t.marked(), t.len()));
    assert_eq!(marked, (Some(3000), 3001));
    assert!(app.place(cx).0 > 2900);
    assert_eq!(app.followed(), (vec![], vec![]));
}

#[gpui::test]
fn in_the_conversation_it_unfolds_where_it_stands(cx: &mut TestAppContext) {
    let entry = command(2000, RUNS);
    let mut t = having(&[]);
    t.page.items.push(item(Some(TurnId(1)), &entry));
    t.subagents = vec![entry.clone()];
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, t, cx);
    app.asked();
    key(cx, "shift-f6 end enter");
    assert_eq!(app.tab(cx), None);
    assert_eq!(app.followed(), (vec![whole(2000)], vec![]));
    // Its entry says more about it, and it stays open.
    let more = Subagent {
        line: "page 1".into(),
        ..entry
    };
    app.news(vec![more], vec![], cx);
    assert_eq!(app.followed(), (vec![], vec![]));
    // There no conversation is drawn.
    key(cx, "ctrl-n");
    assert_eq!(app.followed(), (vec![], vec![whole(2000)]));
}

#[gpui::test]
fn without_the_tab_the_conversation_follows_the_job_and_closing_still_asks(
    cx: &mut TestAppContext,
) {
    let entry = command(2000, RUNS);
    let mut t = having(&[]);
    t.page.items.push(item(Some(TurnId(1)), &entry));
    t.subagents = vec![entry];
    t.page.turns[0].end = Some(End {
        at: 0,
        outcome: Outcome::Completed,
    });
    t.live.background = vec!["./job.sh 2000".into()];
    let (app, cx) = setup(cx, snapshot(1));
    resize(cx, WIDE);
    app.opened(ONE, t, cx);
    app.push(ServerMsg::Off([Feature::Background].into()), cx);
    assert!(place(cx, "1 running in the background: ./job.sh 2000").is_some());
    app.asked();
    key(cx, "shift-f6 end up enter");
    assert_eq!(app.followed(), (vec![whole(2000)], vec![]));
    let rows = |cx: &VisualTestContext| {
        app.shell
            .read_with(cx, |s, cx| s.pane.read(cx).transcript().read(cx).len())
    };
    let before = rows(cx);
    app.printed(whole(2000), &lines(100), cx);
    assert!(rows(cx) > before);
    key(cx, "ctrl-w");
    let asked = app.asks();
    let [
        (
            id,
            Call::CloseThread {
                thread: ONE,
                stop: false,
            },
        ),
    ] = asked[..]
    else {
        panic!("{asked:?}");
    };
    let result = Err(CallError {
        code: ErrorCode::Busy,
        message: "One job is running.".into(),
    });
    app.push(ServerMsg::Reply { id, result }, cx);
    assert!(app.dialog(cx));
}
