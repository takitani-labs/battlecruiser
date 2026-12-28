use super::grid::album;
use super::panel::{WIDE, long, press, resize, text};
use super::shortcuts::ONE;
use super::*;
use crate::panel::Tab;
use crate::panel::reader::Reader;
use crate::previews::tests::photo;
use bc_proto::{
    CallError, Change, Content, ErrorCode, Item, ItemId, Prompt, Tool, ToolKind, Transcript, TurnId,
};
use gpui::{Pixels, ScrollDelta, ScrollWheelEvent};

const PLAN: &str = "/work/docs/plan.md";

/// The first thread, where the last answer is this one.
fn answered(answer: &str) -> Transcript {
    let mut t = long(ONE);
    t.page.items.push(Item {
        content: Content::Text(answer.into()),
        ..text(TurnId(1), 5000)
    });
    t
}

fn file(path: &str, text: &str) -> Reply {
    Reply::File {
        path: path.into(),
        text: text.into(),
    }
}

/// A command of the agent that is over, so it can have changed any file.
fn command(id: i64) -> Change {
    let tool = Tool {
        name: "Bash".into(),
        kind: ToolKind::Command,
        label: "Run".into(),
        detail: String::new(),
        note: String::new(),
        changed: None,
        outside: None,
    };
    Change {
        thread: ONE,
        turns: vec![],
        items: vec![Item {
            content: Content::Tool(tool),
            ..text(TurnId(1), id)
        }],
        removed: vec![],
        live: None,
    }
}

impl Fixture {
    fn reader(&self, cx: &VisualTestContext) -> Entity<Reader> {
        let made = |s: &Shell, _: &gpui::App| s.panel.made().unwrap().view();
        self.shell.read_with(cx, made).downcast().unwrap()
    }

    /// The row at the top of the document, and how much of it is above.
    fn read_to(&self, cx: &VisualTestContext) -> (usize, Pixels) {
        let view = self.reader(cx).read_with(cx, |v, _| v.view().unwrap());
        view.read_with(cx, |t, _| t.at())
    }

    fn asks_for_file(&self, path: &str, beside: Option<&str>) -> u64 {
        let (id, call) = self.call();
        let asked = Call::File {
            thread: ONE,
            path: path.into(),
            beside: beside.map(Into::into),
        };
        assert_eq!(call, asked);
        id
    }

    /// Clicks on this character of the last answer.
    fn click_answer(&self, offset: usize, cx: &mut VisualTestContext) {
        let place = |s: &Shell, cx: &gpui::App| {
            let transcript = s.pane.read(cx).transcript().read(cx);
            transcript.place(ItemId(5000), offset)
        };
        let at = self.shell.read_with(cx, place);
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    /// Clicks on this character of the first line of the document.
    fn click_document(&self, offset: usize, cx: &mut VisualTestContext) {
        let view = self.reader(cx).read_with(cx, |v, _| v.view().unwrap());
        let at = view.read_with(cx, |t, _| t.place(ItemId(1), offset));
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    fn refuse(&self, id: u64, why: &str, cx: &mut VisualTestContext) {
        let error = CallError {
            code: ErrorCode::NotFound,
            message: why.into(),
        };
        self.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn a_click_on_a_name_opens_it_and_it_leads_to_others(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, answered("It is in `docs/plan.md`, see there."), cx);
    app.click_answer(3, cx);
    assert_eq!(app.tab(cx), None);
    app.click_answer(12, cx);
    assert_eq!(app.tab(cx), Some(Tab::File));
    let id = app.asks_for_file("docs/plan.md", None);
    app.reply(id, file(PLAN, "Then [later](later.md#one)."), cx);
    assert!(cx.debug_bounds("here").is_some());
    assert!(cx.debug_bounds("back").is_none());
    focused(cx, context::PANEL);
    focused(cx, context::TRANSCRIPT);
    app.click_document(6, cx);
    let id = app.asks_for_file("later.md", Some(PLAN));
    app.reply(id, file("/work/docs/later.md", "Back to plan.md"), cx);
    app.click_document(9, cx);
    let id = app.asks_for_file("plan.md", Some("/work/docs/later.md"));
    app.refuse(id, "There is no plan.md in /work.", cx);
    assert!(cx.debug_bounds("There is no plan.md in /work.").is_some());
    assert!(cx.debug_bounds("back").is_some());
    // Each step back shows what is there now.
    key(cx, "escape");
    app.asks_for_file("/work/docs/later.md", Some(PLAN));
    press(cx, "back");
    app.asks_for_file(PLAN, None);
    assert!(cx.debug_bounds("back").is_none());
    key(cx, "escape");
    focused(cx, context::COMPOSER);
    assert_eq!(app.tab(cx), Some(Tab::File));
    assert!(app.sent.is_empty());
}

#[gpui::test]
fn a_long_document_begins_at_its_start_and_keeps_its_place(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, answered("plan.md"), cx);
    app.click_answer(1, cx);
    let lines = |n: usize| {
        (0..n)
            .map(|i| format!("Line {i} of it.\n\n"))
            .collect::<String>()
    };
    let id = app.asks_for_file("plan.md", None);
    app.reply(id, file(PLAN, &lines(900)), cx);
    assert_eq!(app.read_to(cx), (0, px(0.)));
    key(cx, "end");
    let end = app.read_to(cx);
    assert!(end.0 > 800, "{end:?}");
    // The end of a document is not followed.
    app.push(ServerMsg::Change(command(6000)), cx);
    let id = app.asks_for_file(PLAN, None);
    app.reply(id, file(PLAN, &lines(950)), cx);
    assert_eq!(app.read_to(cx).0, end.0);
    key(cx, "home");
    assert_eq!(app.read_to(cx), (0, px(0.)));
    // It is the same file, so it stays as it is.
    key(cx, "pagedown");
    let place = app.read_to(cx);
    assert!(place.0 > 0);
    app.click_answer(1, cx);
    app.asks_for_file(PLAN, None);
    assert_eq!(app.read_to(cx), place);
}

#[gpui::test]
fn it_is_read_again_only_in_sight(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, answered("plan.md, other.md"), cx);
    key(cx, "ctrl-shift-f");
    let nothing = "Click the name of a .md file in the conversation, and it opens here.";
    assert!(cx.debug_bounds(nothing).is_some());
    app.push(ServerMsg::Change(command(6000)), cx);
    assert!(app.sent.is_empty());
    app.click_answer(1, cx);
    let id = app.asks_for_file("plan.md", None);
    app.reply(id, file(PLAN, "one"), cx);
    app.push(ServerMsg::Change(command(6001)), cx);
    let id = app.asks_for_file(PLAN, None);
    app.refuse(id, "There is no plan.md.", cx);
    assert!(cx.debug_bounds("failed").is_some());
    key(cx, "ctrl-shift-f");
    assert_eq!(app.tab(cx), None);
    app.push(ServerMsg::Change(command(6002)), cx);
    assert!(app.sent.is_empty());
    key(cx, "ctrl-shift-f");
    let id = app.asks_for_file(PLAN, None);
    app.reply(id, file(PLAN, "two"), cx);
    assert!(cx.debug_bounds("failed").is_none());
    // Another one, while this one is out of sight.
    key(cx, "ctrl-shift-f");
    app.click_answer(12, cx);
    app.asks_for_file("other.md", None);
    assert!(app.sent.is_empty());
}

#[gpui::test]
fn what_a_person_wrote_leads_to_files_and_to_its_pictures(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    let mut t = long(ONE);
    let prompt = Prompt {
        text: "[Image #2] is not in @plan.md".into(),
        pictures: vec![photo(1), photo(2)],
    };
    t.page.items.push(Item {
        content: Content::User(prompt),
        ..text(TurnId(1), 5000)
    });
    let mut own = album(1, 0, vec![photo(1).into(), photo(2).into()]);
    (own.item, own.call, own.tool) = (ItemId(5000), None, None);
    t.albums = vec![own];
    app.opened(ONE, t, cx);
    let click = |app: &Fixture, offset, cx: &mut VisualTestContext| {
        let place = |s: &Shell, cx: &gpui::App| {
            let transcript = s.pane.read(cx).transcript().read(cx);
            transcript.place_in_message(ItemId(5000), offset)
        };
        let at = app.shell.read_with(cx, place);
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    };
    click(&app, 25, cx);
    let named = |call: &Call| matches!(call, Call::File { path, .. } if path == "plan.md");
    assert!(
        std::iter::from_fn(|| (!app.sent.is_empty()).then(|| app.call())).any(|(_, c)| named(&c))
    );
    click(&app, 3, cx);
    focused(cx, context::PHOTO);
    assert!(cx.debug_bounds("number 2 of 2").is_some());
}

#[gpui::test]
fn it_has_a_find_bar_of_its_own(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, answered("See docs/plan.md for the end."), cx);
    app.click_answer(6, cx);
    let id = app.asks_for_file("docs/plan.md", None);
    // There is nothing to look through yet.
    key(cx, "ctrl-f");
    focused(cx, context::PANEL);
    assert!(cx.debug_bounds("find").is_none());
    let text = format!("{}The end.", "One line.\n\n".repeat(300));
    app.reply(id, file(PLAN, &text), cx);
    key(cx, "ctrl-f t h e space e n d");
    focused(cx, context::PANEL);
    focused(cx, context::FIND);
    assert!(cx.debug_bounds("found 1 of 1").is_some());
    assert!(app.read_to(cx).0 > 100);
    let (bar, panel) = (cx.debug_bounds("find"), cx.debug_bounds("edge"));
    assert!(bar.unwrap().left() > panel.unwrap().left());
    key(cx, "escape");
    focused(cx, context::PANEL);
    assert!(cx.debug_bounds("find").is_none());
    assert!(app.read_to(cx).0 > 100);
    key(cx, "escape");
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn file_links_follow_the_switch_wherever_the_words_are(cx: &mut TestAppContext) {
    for who in ["agent", "person", "subagent"] {
        let (app, cx) = setup(cx, snapshot(1));
        resize(cx, WIDE);
        let mut t = long(ONE);
        let mut inside = super::subagents::inside(2000, None);
        let page = if who == "subagent" {
            &mut inside.page
        } else {
            &mut t.page
        };
        let line = page.items.iter_mut().nth_back(6).unwrap();
        let item = line.id;
        let words = "See docs/plan.md";
        line.content = if who == "person" {
            Content::User(words.into())
        } else {
            Content::Text(words.into())
        };
        let agent = super::subagents::agent(2000, 0, bc_proto::Status::Running);
        t.subagents = vec![agent];
        app.opened(ONE, t, cx);
        let view = if who == "subagent" {
            cx.update(|w, cx| {
                app.shell
                    .update(cx, |s, cx| s.open_subagent(ItemId(2000), w, cx))
            });
            app.give(2000, inside, cx);
            app.agents(cx).read_with(cx, |v, _| v.inside().unwrap())
        } else {
            app.shell
                .read_with(cx, |s, cx| s.pane.read(cx).transcript().clone())
        };
        let top = |cx: &VisualTestContext| view.read_with(cx, |v, _| v.at());
        let link = |cx: &VisualTestContext| {
            view.read_with(cx, |v, _| {
                if who == "person" {
                    v.place_in_message(item, 6)
                } else {
                    v.place(item, 6)
                }
            })
        };
        let end = top(cx);
        cx.simulate_event(ScrollWheelEvent {
            position: link(cx),
            delta: ScrollDelta::Pixels(point(px(0.), px(80.))),
            ..Default::default()
        });
        cx.run_until_parked();
        let before = top(cx);
        assert!(before < end, "{who}");
        let at = link(cx);
        let was = app.tab(cx);
        app.push(ServerMsg::Off([Feature::File].into()), cx);
        assert_eq!(top(cx), before);
        cx.simulate_click(at, Modifiers::none());
        cx.dispatch_action(keys::OpenFile("docs/plan.md".into()));
        cx.run_until_parked();
        assert_eq!(app.tab(cx), was);
        assert!(app.sent.is_empty());
        assert_eq!(top(cx), before);
        app.push(ServerMsg::Off(Default::default()), cx);
        assert_eq!(top(cx), before);
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(app.tab(cx), Some(Tab::File), "{who} at {at:?}");
        app.asks_for_file("docs/plan.md", None);
    }
}
