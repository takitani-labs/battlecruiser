//! A terminal beside the other tabs of the panel.

use super::super::changes::{all, changed, diff, worktree};
use super::super::subagents::{agent, inside};
use super::*;
use crate::panel::{changes::Changes, subagents::Subagents};
use bc_proto::Status;

impl Fixture {
    fn in_panel<V: gpui::Render>(&self, cx: &VisualTestContext) -> Entity<V> {
        let made = |s: &Shell, _: &gpui::App| s.panel.made().unwrap().view();
        self.shell.read_with(cx, made).downcast().unwrap()
    }

    /// Answers the first call about changes. What else it asked for is not looked at.
    fn git(&self, reply: Reply, cx: &mut VisualTestContext) {
        loop {
            let (id, call) = self.call();
            if matches!(call, Call::Changes { .. } | Call::Diff { .. }) {
                return self.reply(id, reply, cx);
            }
        }
    }
}

#[gpui::test]
fn the_shell_of_a_removed_worktree_says_what_brings_it_back(cx: &mut TestAppContext) {
    let (app, mut host, cx) = window(cx, TILED);
    let removed = Some((
        "The worktree is removed".to_owned(),
        "The next message brings it back.".to_owned(),
        None,
    ));
    let offers = |cx: &mut VisualTestContext| {
        let view = app.terminal(cx);
        view.read_with(cx, |view, cx| {
            let (title, body, label) = view.offers(cx)?;
            Some((title.to_owned(), body.to_owned(), label))
        })
    };
    app.has(worktree("x", true), cx);
    host.broken = Some("removed");
    key(cx, OPEN);
    host.serve(&app, cx);
    assert_eq!(offers(cx), removed);
    assert!(cx.debug_bounds("start shell").is_none());
    // Whoever tries all the same gets the same answer.
    key(cx, "enter");
    host.serve(&app, cx);
    assert_eq!(offers(cx), removed);
    // It is back, and nobody has to find that out by trying.
    host.broken = None;
    app.has(worktree("x", false), cx);
    let (_, body, label) = offers(cx).unwrap();
    assert_eq!(body, "It starts in the folder of the thread.");
    assert_eq!(label, Some("Start a shell"));
    assert!(cx.debug_bounds("start shell").is_some());
    key(cx, "enter");
    host.serve(&app, cx);
    assert_eq!(offers(cx), None);
}

#[gpui::test]
fn the_tabs_take_turns_and_each_is_as_it_was_left(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 100);
    let agents = [2000, 2001].map(|id| agent(id, 0, Status::Running));
    app.news(agents.to_vec(), vec![], cx);
    key(cx, "shift-pageup");
    host.serve(&app, cx);
    let sees = |cx: &VisualTestContext| {
        let text = |view: &Terminal, _: &gpui::App| view.text_in_sight();
        (app.sees(cx), app.terminal(cx).read_with(cx, text))
    };
    let shell = sees(cx);
    assert_eq!(shell.0.1, "31 lines below");
    assert!(shell.1.starts_with("line 37\nline 38\n"), "{shell:?}");

    // Its agents changed files too.
    key(cx, "ctrl-shift-d");
    app.git(all(["a", "by-an-agent"].map(changed).to_vec()), cx);
    key(cx, "down enter");
    app.git(diff("@@ -1 +1 @@\n-one\n+two\n"), cx);
    key(cx, "ctrl-shift-s");
    key(cx, "down enter");
    app.give(2001, inside(2001, None), cx);

    for _ in 0..2 {
        key(cx, "ctrl-shift-d");
        assert_eq!(app.tab(cx), Some(Tab::Changes));
        let changes = app.in_panel::<Changes>(cx);
        let open = changes.read_with(cx, |changes, _| changes.open());
        assert_eq!(open.unwrap().0, "by-an-agent");
        focused(cx, context::CHANGES);

        key(cx, OPEN);
        host.serve(&app, cx);
        assert_eq!(app.tab(cx), Some(Tab::Terminal));
        assert_eq!(sees(cx), shell);
        assert!(host.up, "it goes on without anybody who looks");
        focused(cx, TERMINAL);

        key(cx, "ctrl-shift-s");
        assert_eq!(app.tab(cx), Some(Tab::Subagents));
        app.give(2001, inside(2001, None), cx);
        let agents = app.in_panel::<Subagents>(cx);
        assert!(agents.read_with(cx, |agents, _| agents.inside().is_some()));
        focused(cx, context::TRANSCRIPT);
    }
}
