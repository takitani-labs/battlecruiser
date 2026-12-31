use super::grid::place;
use super::panel::press;
use super::*;
use bc_proto::{CallError, ErrorCode};
use std::collections::BTreeSet;

fn cut(ids: impl IntoIterator<Item = i64>) -> BTreeSet<ThreadId> {
    ids.into_iter().map(ThreadId).collect()
}

fn stopped(all: i64, of: i64) -> Snapshot {
    let mut data = snapshot(of);
    for thread in &mut data.threads[..all as usize] {
        thread.state = State::Failed;
    }
    data.interrupted = cut(1..=all);
    data
}

impl Fixture {
    fn answers(&self) -> Vec<(u64, i64, bool)> {
        let mut answers = vec![];
        while !self.sent.is_empty() {
            if let (id, Call::Resume { thread, go_on }) = next_call(&self.sent) {
                answers.push((id, thread.0, go_on));
            }
        }
        answers
    }

    fn left(&self, ids: impl IntoIterator<Item = i64>, cx: &mut VisualTestContext) {
        self.push(ServerMsg::Interrupted(cut(ids)), cx);
    }
}

#[gpui::test]
fn the_window_asks_and_the_ticked_ones_go_on(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, stopped(3, 5));
    assert!(app.dialog(cx));
    focused(cx, context::RESUME);
    // Enter only ticks, so whoever was typing when the window asked starts nothing.
    key(cx, "down enter");
    assert!(app.answers().is_empty());
    key(cx, "ctrl-enter");
    let answers = app.answers();
    let what: Vec<_> = answers.iter().map(|(_, id, go)| (*id, *go)).collect();
    assert_eq!(what, [(1, true), (2, false), (3, true)]);
    key(cx, "ctrl-enter");
    assert!(app.answers().is_empty(), "it asks the daemon once");
    app.left([], cx);
    assert!(!app.dialog(cx));
    focused(cx, context::COMPOSER);
    assert!(place(cx, "resume").is_none());
}

#[gpui::test]
fn who_decides_later_finds_it_below_the_threads(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, stopped(2, 3));
    key(cx, "escape");
    assert!(!app.dialog(cx) && app.answers().is_empty());
    focused(cx, context::COMPOSER);
    app.push(ServerMsg::Thread(thread(3)), cx);
    app.left([2], cx);
    assert!(!app.dialog(cx), "it asks once");
    assert!(place(cx, "1 stopped agent").is_some());
    press(cx, "resume");
    assert!(place(cx, "stopped Issue number 2").is_some());
    press(cx, "leave all stopped");
    let answers = app.answers();
    assert!(matches!(answers[..], [(_, 2, false)]));
    app.left([], cx);
    assert!(!app.dialog(cx));
    // The daemon went down again.
    app.left([2], cx);
    assert!(app.dialog(cx));
}

#[gpui::test]
fn what_could_not_go_on_stays_with_the_reason(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, stopped(2, 2));
    key(cx, "ctrl-enter");
    let answers = app.answers();
    app.left([2], cx);
    app.reply(answers[0].0, Reply::Done, cx);
    let why = CallError {
        code: ErrorCode::NotFound,
        message: "Not in use.".into(),
    };
    app.store
        .update(cx, |s, cx| s.reply(answers[1].0, Err(why), cx));
    cx.run_until_parked();
    assert!(app.dialog(cx));
    assert!(place(cx, "Not in use.").is_some());
    assert!(place(cx, "stopped Issue number 1").is_none());
    key(cx, "ctrl-enter");
    assert!(matches!(app.answers()[..], [(_, 2, true)]));
}

#[gpui::test]
fn without_a_tick_nothing_goes_on(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, stopped(4, 4));
    press(cx, "select stopped");
    key(cx, "ctrl-enter");
    press(cx, "resume ticked");
    assert!(app.answers().is_empty());
    press(cx, "stopped Issue number 3");
    press(cx, "resume ticked");
    let go_on = app.answers().into_iter().filter(|(_, _, go_on)| *go_on);
    assert_eq!(go_on.map(|(_, id, _)| id).collect::<Vec<_>>(), [3]);
}

#[gpui::test]
fn thousands_fit_a_small_window(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, stopped(5000, 5000));
    cx.simulate_resize(size(px(640.), px(400.)));
    cx.run_until_parked();
    let button = cx.debug_bounds("resume ticked").unwrap();
    assert!(button.bottom() <= px(400.) && button.right() <= px(640.));
    key(cx, "end enter ctrl-enter");
    let answers = app.answers();
    assert_eq!(answers.len(), 5000);
    assert!(matches!(answers.last(), Some((_, 5000, false))));
}

#[gpui::test]
fn turned_off_it_asks_nothing(cx: &mut TestAppContext) {
    let mut data = stopped(2, 2);
    data.off = [Feature::Resume].into();
    let (app, cx) = setup(cx, data);
    assert!(!app.dialog(cx));
    assert!(place(cx, "2 stopped agents").is_none());
    app.push(ServerMsg::Off(Default::default()), cx);
    assert!(app.dialog(cx));
    app.push(ServerMsg::Off([Feature::Resume].into()), cx);
    assert!(!app.dialog(cx));
}
