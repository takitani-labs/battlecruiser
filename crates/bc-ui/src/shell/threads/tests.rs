use super::*;
use crate::shell::tests::thread;

#[test]
fn states_keep_their_word_and_time() {
    let now = 3_600_000;
    let later = now + 900_000;
    for (state, unseen, text, mark, ink, bold) in [
        (State::Approval, false, "Approval 5m", None, Ink::Ask, false),
        (State::Question, false, "Question 5m", None, Ink::Ask, false),
        (
            State::Working,
            false,
            "Working 5m",
            Some(Mark::Ring),
            Ink::Muted,
            false,
        ),
        (
            State::Background,
            false,
            "Background 5m",
            Some(Mark::ThinRing),
            Ink::Muted,
            false,
        ),
        (
            State::Background,
            true,
            "Background 5m",
            Some(Mark::ThinRing),
            Ink::Normal,
            true,
        ),
        (
            State::Limited { until: None },
            true,
            "Limit",
            Some(Mark::Bars),
            Ink::Normal,
            false,
        ),
        (
            State::Limited { until: Some(later) },
            false,
            &format!("Limit {}", clock(later, now)),
            Some(Mark::Bars),
            Ink::Normal,
            false,
        ),
        (
            State::Limited { until: Some(now) },
            true,
            "Limit over",
            None,
            Ink::Idle,
            false,
        ),
        (
            State::Failed,
            true,
            "Failed 5m",
            Some(Mark::Cross),
            Ink::Fault,
            true,
        ),
        (
            State::Failed,
            false,
            "Failed 5m",
            Some(Mark::Cross),
            Ink::Fault,
            false,
        ),
        (
            State::Idle,
            true,
            "Done 1h",
            Some(Mark::Disc),
            Ink::Normal,
            true,
        ),
        (State::Idle, false, "1h", None, Ink::Idle, false),
    ] {
        let row = Thread {
            state,
            since: now - 300_000,
            returned: 0,
            unseen,
            ..thread(1)
        };
        assert_eq!(
            label(&row, now),
            StateLabel {
                text: text.into(),
                mark,
                ink,
                bold
            }
        );
    }
    let mut row = thread(1);
    row.returned = i64::MIN;
    assert_eq!(label(&row, i64::MAX).text, age(i64::MAX));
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
