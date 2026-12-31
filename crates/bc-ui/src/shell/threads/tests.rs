use super::*;
use crate::shell::tests::thread;

#[test]
fn states_keep_their_word_and_time() {
    let now = 3_600_000;
    let later = now + 900_000;
    let limit = |until| State::Limited { until };
    let at = clock(later, now);
    for (state, unseen, word, time, bold) in [
        (
            State::Approval,
            false,
            Some(("Approval", Mark::Approval)),
            "5m",
            false,
        ),
        (
            State::Question,
            false,
            Some(("Question", Mark::Question)),
            "5m",
            false,
        ),
        (
            State::Working,
            false,
            Some(("Working", Mark::Working)),
            "5m",
            false,
        ),
        (
            State::Background,
            false,
            Some(("Background", Mark::Background)),
            "5m",
            false,
        ),
        (
            State::Background,
            true,
            Some(("Background", Mark::Background)),
            "5m",
            true,
        ),
        (limit(None), true, Some(("Limit", Mark::Limit)), "", false),
        (
            limit(Some(later)),
            false,
            Some(("Limit", Mark::Limit)),
            &at,
            false,
        ),
        (limit(Some(now)), true, None, "Limit over", false),
        (
            State::Failed,
            true,
            Some(("Failed", Mark::Failed)),
            "5m",
            true,
        ),
        (
            State::Failed,
            false,
            Some(("Failed", Mark::Failed)),
            "5m",
            false,
        ),
        (State::Idle, true, Some(("Done", Mark::Done)), "1h", true),
        (State::Idle, false, None, "1h", false),
    ] {
        let row = Thread {
            state,
            since: now - 300_000,
            returned: 0,
            unseen,
            ..thread(1)
        };
        let time = time.into();
        assert_eq!(label(&row, now), Label { state: word, time });
        assert_eq!(unread(&row), bold);
    }
    let closed = Thread {
        state: State::Failed,
        unseen: true,
        closed: Some(now - 180_000),
        ..thread(1)
    };
    let time = "Closed 3m".into();
    assert_eq!(label(&closed, now), Label { state: None, time });
    let snoozed_idle = Thread {
        state: State::Idle,
        unseen: false,
        snoozed: Some(now - 240_000),
        ..thread(1)
    };
    assert_eq!(
        label(&snoozed_idle, now),
        Label {
            state: None,
            time: "Snoozed 4m".into(),
        }
    );
    let snoozed_working = Thread {
        state: State::Working,
        since: now - 300_000,
        snoozed: Some(now - 240_000),
        ..thread(1)
    };
    assert_eq!(
        label(&snoozed_working, now),
        Label {
            state: Some(("Working", Mark::Working)),
            time: "5m".into(),
        }
    );
    let mut row = thread(1);
    row.returned = i64::MIN;
    assert_eq!(label(&row, i64::MAX).time, age(i64::MAX));
}

#[test]
fn order_then_all_words_with_accents() {
    let data = [
        Thread {
            state: State::Approval,
            ..thread(3)
        },
        thread(1),
        Thread {
            returned: -1,
            ..thread(2)
        },
        Thread {
            state: State::Question,
            ..thread(4)
        },
    ];
    let ids = ordered(data.iter());
    let mut names = HashMap::new();
    for row in data {
        let mut name = Names::default();
        let account = if row.id.0 % 2 == 0 { "Client" } else { "Team" };
        name.update(&row.title, "Café", account);
        names.insert(row.id, name);
    }
    for (query, expected) in [
        ("", vec![3, 4, 2, 1]),
        ("cafe", vec![3, 4, 2, 1]),
        ("client café", vec![4, 2]),
        ("Team  1 NUMBER", vec![1]),
        ("nothing", vec![]),
    ] {
        assert_eq!(
            matching(&ids, &names, query),
            expected.into_iter().map(ThreadId).collect::<Vec<_>>()
        );
    }
}

#[gpui::test]
fn minute_ticks_require_visible_times(cx: &mut gpui::TestAppContext) {
    use crate::shell::tests::{key, setup, snapshot};
    use std::{cell::Cell, rc::Rc};
    let mut data = snapshot(50);
    for row in data.threads.iter_mut().take(25) {
        row.state = State::Limited { until: None };
    }
    let (app, cx) = setup(cx, data);
    let threads = app.shell.read_with(cx, |s, _| s.threads.clone());
    let ticks = Rc::new(Cell::new(0));
    let count = ticks.clone();
    let _watch = cx.update(|_, cx| cx.observe(&threads, move |_, _| count.set(count.get() + 1)));
    for (keys, expected) in [
        ("", 0),
        ("f6 end", 1),
        ("ctrl-b", 0),
        ("ctrl-b", 1),
        ("f6 home", 0),
    ] {
        key(cx, keys);
        ticks.set(0);
        cx.executor().advance_clock(Duration::from_secs(59));
        cx.run_until_parked();
        assert_eq!(ticks.get(), 0);
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(ticks.get(), expected, "{keys}");
    }
}

#[gpui::test]
fn a_started_thread_becomes_the_selection_even_when_the_list_moves(cx: &mut gpui::TestAppContext) {
    use crate::pane::PaneEvent;
    use crate::shell::tests::{key, setup, snapshot};
    use bc_proto::ServerMsg;
    let (app, cx) = setup(cx, snapshot(4));
    key(cx, "ctrl-n");
    let (pane, threads) = app
        .shell
        .read_with(cx, |s, _| (s.pane.clone(), s.threads.clone()));
    assert!(threads.read_with(cx, |s, _| s.selected.is_none()));
    app.push(ServerMsg::Thread(thread(5)), cx);
    pane.update(cx, |_, cx| cx.emit(PaneEvent::Started(ThreadId(5))));
    cx.run_until_parked();
    let mut changed = thread(5);
    changed.state = State::Question;
    app.push(ServerMsg::Thread(changed), cx);
    threads.read_with(cx, |s, _| {
        assert_eq!(s.selected, Some(ThreadId(5)));
        assert_eq!(s.position(s.selected), Some(0));
    });
}

#[gpui::test]
fn a_list_that_fits_has_no_scrollbar(cx: &mut gpui::TestAppContext) {
    use crate::keys::context;
    use crate::shell::tests::{focused, setup, snapshot};
    use gpui::{Modifiers, VisualTestContext, point, size};

    // Half a point is one pixel on the screen of the tests. Nobody needs a scrollbar for it.
    for (less, scrolls) in [(0., false), (0.5, false), (1., true)] {
        let (app, cx) = setup(cx, snapshot(5));
        let list = |cx: &VisualTestContext| {
            app.shell.read_with(cx, |s, cx| {
                s.threads.read(cx).scroll.0.borrow().base_handle.bounds()
            })
        };
        let around = px(800.) - list(cx).size.height;
        cx.simulate_resize(size(px(1200.), around + px(ROW * 5. - less)));
        cx.run_until_parked();
        let list = list(cx);
        assert_eq!(list.size.height, px(ROW * 5. - less));
        // A scrollbar would keep the click for itself.
        let edge = point(list.right() - px(4.), list.center().y);
        cx.simulate_click(edge, Modifiers::none());
        cx.run_until_parked();
        let part = if scrolls {
            context::COMPOSER
        } else {
            context::SIDEBAR
        };
        focused(cx, part);
    }
}

#[test]
fn a_move_counts_places_before_it_begins() {
    use super::order::{by_hand, moved};
    for (id, to, order) in [
        (1, 0, None),
        (1, 1, None),
        (1, 2, Some([2, 1, 3])),
        (1, 3, Some([2, 3, 1])),
        (1, 4, None),
        (3, 0, Some([3, 1, 2])),
        (3, 2, None),
        (4, 0, None),
    ] {
        assert_eq!(moved(&[1, 2, 3], id, to), order.map(Vec::from), "{id} {to}");
    }
    let mut ids = [1, 2, 3, 4, 5];
    by_hand(&mut ids, &[4, 9, 2]);
    assert_eq!(ids, [4, 2, 1, 3, 5]);
}

#[test]
fn a_list_goes_on_only_near_its_ends() {
    for (at, way) in [(0., -1.), (31., -1.), (32., 0.), (168., 0.), (169., 1_f32)] {
        let step = pull(px(at), px(200.));
        assert_eq!(step.partial_cmp(&px(0.)), way.partial_cmp(&0.), "{at}");
    }
}
