//! What the bars that are kept between frames show of a shell.

use super::*;

const PLACES: [&str; 2] = ["show Terminal", "tab Terminal"];

#[gpui::test]
fn the_mark_of_a_program_comes_and_goes_in_the_bars(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Keep));
    let (app, mut host, cx) = running(cx, 3);
    // The tabs of the tests take the room of the name in a narrower one.
    app.shell.update(cx, |s, cx| {
        s.panel.width = gpui::px(740.);
        cx.notify();
    });
    host.serve(&app, cx);
    let widths = |cx: &mut VisualTestContext| {
        PLACES.map(|name| cx.debug_bounds(name).map(|place| place.size.width))
    };
    // What is kept has none.
    host.print(&["more"], &app, cx);
    assert_eq!(
        widths(cx),
        [None; 2],
        "what a shell prints is not for a bar"
    );
    key(cx, "a");
    host.serve(&app, cx);
    assert_eq!(widths(cx), [None; 2], "nor is a key");

    let mut said = |runs, cx: &mut VisualTestContext| {
        app.push(ServerMsg::Program { thread: ONE, runs }, cx);
        let now = widths(cx).map(Option::unwrap);
        host.print(&["more"], &app, cx);
        assert_eq!(widths(cx), [None; 2]);
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert_eq!(
            widths(cx).map(Option::unwrap),
            now,
            "nothing older was kept"
        );
        now
    };
    let with = said(true, cx);
    let without = said(false, cx);
    assert!(with[0] > without[0] && with[1] > without[1]);
    assert_eq!(said(true, cx), with);
}
