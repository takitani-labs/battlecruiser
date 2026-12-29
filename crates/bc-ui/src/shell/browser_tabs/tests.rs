use super::*;
use crate::shell::dialog::Dialog;
use crate::shell::tests::{Fixture, focused, key, setup, snapshot};
use crate::store::next_call;
use bc_proto::{CallError, ErrorCode, Prompt, Transcript};
use gpui::{Modifiers, TestAppContext, VisualTestContext};

fn tab(id: usize, title: &str, address: &str) -> BrowserTab {
    BrowserTab {
        id: id.to_string(),
        title: title.into(),
        address: address.into(),
    }
}

fn listed(n: usize) -> Reply {
    Reply::Tabs {
        list: (0..n)
            .map(|i| tab(i, &format!("Story {i:04}"), &format!("https://site/{i}")))
            .collect(),
        unsure: 0,
    }
}

fn open(app: &Fixture, cx: &mut VisualTestContext) -> (Entity<BrowserTabs>, u64) {
    key(cx, "ctrl-shift-i");
    focused(cx, context::BROWSER_TABS);
    let (id, call) = app.call();
    assert_eq!(call, Call::Tabs);
    let view = app
        .shell
        .read_with(cx, |s, _| match &s.layer.as_ref().unwrap().content {
            Dialog::BrowserTabs(view, _) => view.clone(),
            _ => panic!(),
        });
    (view, id)
}

fn keep(app: &Fixture, tab: usize) -> u64 {
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::KeepTab {
            id: tab.to_string()
        }
    );
    id
}

fn refuse(app: &Fixture, id: u64, why: &str, cx: &mut VisualTestContext) {
    app.store.update(cx, |s, cx| {
        s.reply(
            id,
            Err(CallError {
                code: ErrorCode::Internal,
                message: why.into(),
            }),
            cx,
        )
    });
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, what: &'static str) {
    let center = cx.debug_bounds(what).unwrap().center();
    cx.simulate_click(center, Modifiers::none());
}

fn composer(cx: &mut VisualTestContext) -> String {
    focused(cx, context::COMPOSER);
    cx.update(|w, cx| focused_field(w, cx).unwrap().read(cx).value().to_string())
}

#[test]
fn site_then_title_then_address_with_title_matches_first() {
    let all = rows(vec![
        tab(0, "Café Note", "https://z.org"),
        tab(1, "Café", "https://www.b.org/note"),
        tab(2, "Café", "https://b.org/another"),
        tab(3, "", "https://a.org"),
        tab(4, "Anything", "http://www.b.org/"),
    ]);
    let order = |filter| {
        matching(&all, filter)
            .into_iter()
            .map(|i| all[i].tab.id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(""), ["3", "4", "2", "1", "0"]);
    assert_eq!(order("  NOTE caFe "), ["0", "1"]);
    assert_eq!(order("B.org CAFÉ"), ["2", "1"]);
}

#[gpui::test]
fn five_thousand_tabs_hidden_ticks_and_one_undo_at_the_caret(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    for reply in [
        Reply::Opened(Transcript::default()),
        Reply::Draft(Prompt::from("ab").into()),
    ] {
        let (id, _) = next_call(&app.sent);
        app.reply(id, reply, cx);
    }
    key(cx, "left");
    let (view, id) = open(&app, cx);
    app.reply(id, listed(5000), cx);
    let count = |cx: &VisualTestContext| view.read_with(cx, |s, cx| s.count(cx));
    assert_eq!(count(cx), "5,000 tabs");
    key(cx, "pagedown");
    assert!(view.read_with(cx, |s, _| s.cursor > 1));
    key(cx, "pageup down tab");
    assert_eq!(view.read_with(cx, |s, _| s.cursor), 2);
    key(cx, "4 9 9 9");
    assert_eq!(count(cx), "1 of 5,000 tabs, 1 ticked");
    click(cx, "Story 4999");
    assert_eq!(count(cx), "1 of 5,000 tabs, 2 ticked");
    key(cx, "ctrl-a backspace tab up tab up tab");
    assert_eq!(
        view.read_with(cx, |s, _| s.ticked.clone()),
        ["1", "4999", "0"]
    );
    click(cx, "Add 3 tabs");
    let ids = [1, 4999, 0].map(|tab| keep(&app, tab));
    assert!(
        cx.debug_bounds("Reading 3 tabs. One that Chrome had unloaded takes some seconds.")
            .is_some()
    );
    key(cx, "enter tab down x");
    assert_eq!(count(cx), "5,000 tabs, 3 ticked");
    app.reply(ids[2], Reply::Tab("[Tab #3 c]".into()), cx);
    app.reply(ids[1], Reply::Tab("[Tab #2 b]".into()), cx);
    app.reply(ids[0], Reply::Tab("[Tab #1 a]".into()), cx);
    assert_eq!(composer(cx), "a [Tab #1 a] [Tab #2 b] [Tab #3 c] b");
    key(cx, "ctrl-z");
    assert_eq!(composer(cx), "ab");
}

#[gpui::test]
fn undo_removes_the_tab_then_the_earlier_typing(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    key(cx, "a b left");
    std::thread::sleep(Duration::from_millis(1100));
    let (_, id) = open(&app, cx);
    app.reply(id, listed(1), cx);
    key(cx, "enter");
    app.reply(keep(&app, 0), Reply::Tab("[Tab #1 News]".into()), cx);
    assert_eq!(composer(cx), "a [Tab #1 News] b");
    key(cx, "ctrl-z");
    assert_eq!(composer(cx), "ab");
    key(cx, "ctrl-z");
    assert_eq!(composer(cx), "");
}

#[gpui::test]
fn enter_uses_the_cursor_and_escape_discards_a_read(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let (_, id) = open(&app, cx);
    app.reply(id, listed(2), cx);
    key(cx, "down enter escape");
    let read = keep(&app, 1);
    app.reply(read, Reply::Tab("[Tab #1 bad]".into()), cx);
    assert_eq!(composer(cx), "");
    let (_, id) = open(&app, cx);
    app.reply(id, listed(2), cx);
    key(cx, "enter");
    app.reply(keep(&app, 0), Reply::Tab("[Tab #2 ok]".into()), cx);
    assert_eq!(composer(cx), "[Tab #2 ok] ");
}

#[gpui::test]
fn success_goes_in_and_failures_stay_ticked_for_retry(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let (view, id) = open(&app, cx);
    app.reply(id, listed(3), cx);
    key(cx, "tab tab tab enter");
    app.reply(keep(&app, 0), Reply::Tab("[Tab #1 ok]".into()), cx);
    refuse(&app, keep(&app, 1), "No text.", cx);
    refuse(&app, keep(&app, 2), "No text.", cx);
    focused(cx, context::BROWSER_TABS);
    assert!(cx.debug_bounds("No text.").is_some());
    assert!(cx.debug_bounds("2 tabs could not be read.").is_some());
    assert_eq!(view.read_with(cx, |s, _| s.ticked.clone()), ["1", "2"]);
    click(cx, "again");
    let (id, call) = app.call();
    assert_eq!(call, Call::Tabs);
    app.reply(id, listed(2), cx);
    assert_eq!(view.read_with(cx, |s, _| s.ticked.clone()), ["1"]);
    key(cx, "enter");
    app.reply(keep(&app, 1), Reply::Tab("[Tab #4 done]".into()), cx);
    assert_eq!(composer(cx), "[Tab #1 ok] [Tab #4 done] ");
}

#[gpui::test]
#[cfg_attr(windows, ignore = "the letters have other widths there")]
fn the_title_makes_room_for_the_whole_reason(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let (_, id) = open(&app, cx);
    app.reply(id, listed(1), cx);
    let title = cx.debug_bounds("Story 0000").unwrap();
    let address = cx.debug_bounds("site/0").unwrap();
    assert_eq!(title.size.width, address.size.width);
    key(cx, "enter");
    let why = "Can't reach Chrome. Open it and turn on remote debugging at chrome://inspect/#remote-debugging.";
    refuse(&app, keep(&app, 0), why, cx);
    // GPUI's test font gives every character the same width.
    let text = gpui_platform::current_platform(true).text_system();
    text.add_fonts(vec![std::borrow::Cow::Borrowed(include_bytes!(
        "../../../assets/fonts/Inter-Regular.ttf"
    ))])
    .unwrap();
    let run = gpui::FontRun {
        len: why.len(),
        font_id: text.font_id(&gpui::font(crate::theme::UI_FONT)).unwrap(),
    };
    let needed = text.layout_line(why, px(12.), &[run]).width;
    let reason = cx.debug_bounds(why).unwrap();
    assert!(reason.size.width >= needed, "{reason:?} needs {needed:?}");
    assert!(reason.right() <= address.right());
    assert!(cx.debug_bounds("Story 0000").unwrap().right() < reason.left());
}

#[gpui::test]
fn delay_failure_empty_list_and_empty_filter_result(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let (_, id) = open(&app, cx);
    let waiting =
        "Waiting for Chrome. If it asks whether to allow remote debugging, allow it there.";
    cx.executor().advance_clock(Duration::from_millis(149));
    cx.run_until_parked();
    assert!(cx.debug_bounds(waiting).is_none());
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(cx.debug_bounds(waiting).is_some());
    refuse(&app, id, "No text.", cx);
    assert!(cx.debug_bounds("No text.").is_some());
    click(cx, "again");
    let (id, call) = app.call();
    assert_eq!(call, Call::Tabs);
    app.reply(id, listed(0), cx);
    assert!(
        cx.debug_bounds("Chrome has no open tabs outside private windows.")
            .is_some()
    );
    key(cx, "escape");
    let (view, id) = open(&app, cx);
    let list = vec![tab(0, "", "https://a.org/")];
    app.reply(id, Reply::Tabs { list, unsure: 1200 }, cx);
    let count = "1 tab, 1,200 left out that may be private";
    assert_eq!(view.read_with(cx, |s, cx| s.count(cx)), count);
    assert!(cx.debug_bounds("No title").is_some());
    assert!(cx.debug_bounds("a.org/").is_some());
    key(cx, "x");
    assert!(cx.debug_bounds("No tab matches \"x\".").is_some());
}

#[gpui::test]
fn no_request_without_an_editable_composer(cx: &mut TestAppContext) {
    let (empty, w) = setup(cx, snapshot(0));
    assert_eq!(empty.showing(w), None);
    key(w, "ctrl-shift-i");
    assert!(empty.shell.read_with(w, |s, _| s.layer.is_none()));
    let (app, w) = setup(cx, snapshot(1));
    for reply in [
        Reply::Opened(Transcript::default()),
        Reply::Draft(Default::default()),
    ] {
        let (id, _) = next_call(&app.sent);
        app.reply(id, reply, w);
    }
    key(w, "a enter");
    assert!(matches!(app.call().1, Call::Send { .. }));
    key(w, "ctrl-shift-i");
    assert!(app.shell.read_with(w, |s, _| s.layer.is_none()));
    assert!(app.sent.is_empty());
}
