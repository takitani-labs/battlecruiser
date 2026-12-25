//! What the bars that are kept between frames show of a worktree.

use super::*;

/// What is kept has no place in a frame.
fn drawn(cx: &mut VisualTestContext) -> [bool; 3] {
    ["title", "branch", "worktree removed"].map(|name| cx.debug_bounds(name).is_some())
}

#[gpui::test]
fn the_header_and_the_sidebar_follow_a_worktree(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Keep));
    let (app, cx) = with(cx, vec![changed("a"), changed("b")]);
    key(cx, "down");
    assert_eq!(drawn(cx), [false; 3], "the list is not for the header");
    let mut no_branch = worktree("x", false);
    no_branch.as_mut().unwrap().branch = None;
    for (worktree, header, sidebar) in [
        (worktree("x", false), [true, true, false], true),
        (worktree("another", false), [true, true, false], true),
        (no_branch, [true, true, false], true),
        (worktree("x", true), [true; 3], false),
        (worktree("x", false), [true, true, false], true),
        (None, [true, false, false], false),
    ] {
        app.has(worktree, cx);
        assert_eq!(drawn(cx), header);
        assert_eq!(cx.debug_bounds("worktree of 1").is_some(), sidebar);
        for key_of_the_list in ["up", "down"] {
            key(cx, key_of_the_list);
            assert_eq!(drawn(cx), [false; 3]);
        }
    }
}
