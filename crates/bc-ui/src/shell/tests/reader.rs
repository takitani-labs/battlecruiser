use super::grid::album;
use super::panel::{WIDE, long, press, resize, text};
use super::shortcuts::ONE;
use super::*;
use crate::panel::Tab;
use crate::panel::reader::Reader;
use crate::previews::tests::photo;
use crate::transcript::Wish;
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
    let nothing = "Click the name of a file in the conversation, and it opens here.";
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
        cx.dispatch_action(keys::OpenFile("docs/plan.md".into(), Wish::Open, None));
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

impl Fixture {
    fn asks_to_find(&self, path: &str, beside: Option<&str>) -> u64 {
        let (id, call) = self.call();
        assert_eq!(
            call,
            Call::Find {
                thread: ONE,
                path: path.into(),
                beside: beside.map(Into::into),
            }
        );
        id
    }

    fn found_file(
        &self,
        id: u64,
        path: &str,
        kind: bc_proto::FileKind,
        cx: &mut VisualTestContext,
    ) {
        self.reply(
            id,
            Reply::Found {
                path: path.into(),
                kind,
            },
            cx,
        );
    }
}

#[gpui::test]
fn only_folders_and_media_go_to_the_desktop(cx: &mut TestAppContext) {
    use bc_proto::FileKind::*;
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(
        ONE,
        answered("`src/` and `doc.pdf` and ./program then `nowhere/`"),
        cx,
    );
    app.click_answer(26, cx);
    let id = app.asks_to_find("./program", None);
    assert_eq!(app.tab(cx), None);
    app.found_file(id, "/tmp/program", Other, cx);
    assert_eq!(
        cx.read(|cx| cx.global::<crate::shell::panel::Revealed>().0.clone()),
        "/tmp/program"
    );
    assert_eq!(cx.opened_url(), None);
    app.click_answer(2, cx);
    let id = app.asks_to_find("src/", None);
    app.found_file(id, "/tmp/~foo-._/src", Folder, cx);
    shows_folder("/tmp/~foo-._/src", cx);
    app.click_answer(11, cx);
    let id = app.asks_to_find("doc.pdf", None);
    app.found_file(id, "/tmp/a b/ç#1?.pdf", Media, cx);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("file:///tmp/a%20b/%C3%A7%231%3F.pdf")
    );
    assert_eq!(app.tab(cx), None);
    app.click_answer(37, cx);
    let id = app.asks_to_find("nowhere/", None);
    app.refuse(id, "Lookup failed.", cx);
    assert_eq!(app.tab(cx), Some(Tab::File));
    let id = app.asks_for_file("nowhere/", None);
    app.refuse(id, "The file is missing.", cx);
    assert!(cx.debug_bounds("here").unwrap().size.width > px(0.));
    assert!(cx.debug_bounds("The file is missing.").is_some());
    assert!(app.sent.is_empty());
    key(cx, "ctrl-shift-f");
    app.click_answer(26, cx);
    let id = app.asks_to_find("./program", None);
    app.refuse(id, "It moved.", cx);
    assert_eq!(app.tab(cx), Some(Tab::File));
    let id = app.asks_for_file("./program", None);
    app.reply(id, file("/work/program", "found"), cx);
    assert!(cx.debug_bounds("line 1").is_some());
    assert!(app.sent.is_empty());
}

#[gpui::test]
fn a_page_opens_in_the_browser_unless_the_person_says_otherwise(cx: &mut TestAppContext) {
    use bc_proto::FileKind::*;
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(
        ONE,
        answered("out/a.html and out/b.HTM:3 and `latest/` then out/run.html"),
        cx,
    );
    app.click_answer(2, cx);
    let id = app.asks_to_find("out/a.html", None);
    app.found_file(id, "/work/out/a b.html", Page, cx);
    let opened = Some("file:///work/out/a%20b.html");
    assert_eq!(cx.opened_url().as_deref(), opened);
    assert_eq!(app.tab(cx), None);

    app.click_answer(47, cx);
    let id = app.asks_to_find("out/run.html", None);
    app.found_file(id, "/work/run.sh", Text, cx);
    assert_eq!(cx.opened_url().as_deref(), opened, "a script by that name");
    let id = app.asks_for_file("/work/run.sh", None);
    app.reply(id, file("/work/run.sh", "rm"), cx);
    assert_eq!(app.tab(cx), Some(Tab::File));

    app.click_answer(17, cx);
    let id = app.asks_for_file("out/b.HTM", None);
    app.reply(id, file("/work/out/b.HTM", "1\n2\n3"), cx);
    assert_eq!(
        cx.opened_url().as_deref(),
        opened,
        "lines are of the source"
    );

    app.push(ServerMsg::Off([Feature::HtmlInBrowser].into()), cx);
    app.click_answer(2, cx);
    let id = app.asks_for_file("out/a.html", None);
    app.reply(id, file("/work/out/a.html", "<p>"), cx);
    app.click_answer(32, cx);
    let id = app.asks_to_find("latest/", None);
    app.found_file(id, "/work/out/c.html", Page, cx);
    app.asks_for_file("/work/out/c.html", None);
    assert_eq!(cx.opened_url().as_deref(), opened, "the person said no");
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn the_source_of_a_page_is_in_the_menu(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, answered("out/a.html"), cx);
    let second = |cx: &mut VisualTestContext| {
        let at = app.shell.read_with(cx, |s, cx| {
            let transcript = s.pane.read(cx).transcript().read(cx);
            transcript.place(ItemId(5000), 2)
        });
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        key(cx, "down down enter");
    };
    second(cx);
    let id = app.asks_for_file("out/a.html", None);
    app.reply(id, file("/work/out/a.html", "<p>"), cx);
    assert_eq!(app.tab(cx), Some(Tab::File));
    assert_eq!(cx.opened_url(), None);
    app.push(ServerMsg::Off([Feature::HtmlInBrowser].into()), cx);
    second(cx);
    let id = app.asks_to_find("out/a.html", None);
    app.found_file(id, "/work/out/a.html", bc_proto::FileKind::Page, cx);
    assert_eq!(
        cx.read(|cx| cx.global::<crate::shell::panel::Revealed>().0.clone()),
        "/work/out/a.html",
        "a click shows the source, so the folder comes first"
    );
}

#[gpui::test]
fn the_named_lines_show_once_even_when_the_file_is_read_again(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(
        ONE,
        answered("src/a.rs:71-73 src/a.rs src/b.rs#L400 src/b.rs:9999"),
        cx,
    );
    let small = "fn main() {}\r\n".repeat(130);
    let large = "fn hello() {}\n".repeat(850);
    for (offset, name, text, line) in [(10, "src/a.rs", &small, 71), (29, "src/b.rs", &large, 400)]
    {
        app.click_answer(offset, cx);
        assert_eq!(app.tab(cx), Some(Tab::File));
        let id = app.asks_for_file(name, None);
        let path = format!("/work/{name}");
        app.reply(id, file(&path, text), cx);
        assert_eq!(app.read_to(cx), (line - 4, px(0.)));
        if line == 71 {
            for (row, named) in [("line 71", "named 71"), ("line 73", "named 73")] {
                let number = cx.debug_bounds(row).unwrap();
                assert!(cx.debug_bounds(named).unwrap().left() < number.left());
            }
            assert!(cx.debug_bounds("named 70").is_none());
            assert!(cx.debug_bounds("named 74").is_none());
        } else {
            assert!(cx.debug_bounds("named 400").is_some());
        }
        key(cx, "home pagedown");
        let at = app.read_to(cx);
        assert_ne!(at.0, line - 4);
        app.push(ServerMsg::Change(command(6000 + line as i64)), cx);
        let id = app.asks_for_file(&path, None);
        app.reply(id, file(&path, &format!("{text}last\n")), cx);
        assert_eq!(app.read_to(cx), at);
        if line == 71 {
            app.click_answer(17, cx);
            app.asks_for_file(&path, None);
            assert_eq!(app.read_to(cx), at);
        }
        app.click_answer(offset, cx);
        app.asks_for_file(&path, None);
        assert_eq!(app.read_to(cx), (line - 4, px(0.)));
    }
    app.click_answer(47, cx);
    let id = app.asks_for_file("src/b.rs", None);
    app.reply(id, file("/work/src/b.rs", &format!("{large}last\n")), cx);
    assert!(cx.debug_bounds("line 851").is_some());
}

#[gpui::test]
fn a_link_reaches_a_new_line_in_an_open_file(cx: &mut TestAppContext) {
    for width in [5, 50] {
        let (app, cx) = setup(cx, snapshot(3));
        resize(cx, WIDE);
        app.opened(ONE, answered("src/a.rs src/a.rs:150"), cx);
        let row = format!("{}\n", "x".repeat(width));
        app.click_answer(2, cx);
        let id = app.asks_for_file("src/a.rs", None);
        app.reply(id, file("/work/src/a.rs", &row.repeat(10)), cx);
        assert!(cx.debug_bounds("line 10").is_some());
        app.click_answer(12, cx);
        let id = app.asks_for_file("src/a.rs", None);
        app.reply(id, file("/work/src/a.rs", &row.repeat(200)), cx);
        assert_eq!(app.read_to(cx), (146, px(0.)));
        assert!(cx.debug_bounds("named 150").is_some());
    }
}

#[gpui::test]
fn a_text_found_beside_a_document_is_another_step(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, answered("plan.md"), cx);
    app.click_answer(2, cx);
    let id = app.asks_for_file("plan.md", None);
    app.reply(id, file(PLAN, "./LICENSE:42 and src/a.rs:5"), cx);
    app.click_document(10, cx);
    let id = app.asks_to_find("./LICENSE", Some(PLAN));
    assert!(cx.debug_bounds("back").is_none());
    app.found_file(id, "/work/LICENSE", bc_proto::FileKind::Text, cx);
    let id = app.asks_for_file("/work/LICENSE", Some(PLAN));
    app.reply(id, file("/work/LICENSE", &"text\n".repeat(120)), cx);
    assert_eq!(app.read_to(cx).0, 38);
    press(cx, "back");
    let id = app.asks_for_file(PLAN, None);
    app.reply(id, file(PLAN, "src/a.rs:5"), cx);
    app.click_document(3, cx);
    app.asks_for_file("src/a.rs", Some(PLAN));
}

#[gpui::test]
fn another_click_step_or_thread_cancels_a_lookup(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, answered("./x ./y plan.md"), cx);
    app.click_answer(1, cx);
    let x = app.asks_to_find("./x", None);
    app.click_answer(5, cx);
    let y = app.asks_to_find("./y", None);
    app.click_answer(11, cx);
    let id = app.asks_for_file("plan.md", None);
    app.found_file(x, "/tmp", bc_proto::FileKind::Folder, cx);
    app.refuse(y, "gone", cx);
    app.reply(id, file(PLAN, "next.md"), cx);
    app.click_document(3, cx);
    let id = app.asks_for_file("next.md", Some(PLAN));
    let next = "/work/docs/next.md";
    app.reply(id, file(next, "./z"), cx);
    app.click_document(1, cx);
    let z = app.asks_to_find("./z", Some(next));
    app.push(ServerMsg::Change(command(6000)), cx);
    let id = app.asks_for_file(next, Some(PLAN));
    let moved = "/work/moved/next.md";
    app.reply(id, file(moved, "./z"), cx);
    app.found_file(z, "/tmp", bc_proto::FileKind::Folder, cx);
    assert_eq!(cx.opened_url(), None);
    app.click_document(1, cx);
    let z = app.asks_to_find("./z", Some(moved));
    key(cx, "escape");
    app.asks_for_file(PLAN, None);
    app.found_file(z, "/tmp", bc_proto::FileKind::Folder, cx);
    app.click_answer(1, cx);
    let x = app.asks_to_find("./x", None);
    app.shell
        .update_in(cx, |s, w, cx| s.open(Showing::Thread(ThreadId(2)), w, cx));
    app.found_file(x, "/tmp", bc_proto::FileKind::Folder, cx);
    assert_eq!(cx.opened_url(), None);
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn a_path_menu_looks_beside_the_document_and_copies_even_on_failure(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, answered("plan.md"), cx);
    app.click_answer(2, cx);
    let id = app.asks_for_file("plan.md", None);
    app.reply(id, file(PLAN, "src/x.rs:7"), cx);
    let view = app.reader(cx).read_with(cx, |v, _| v.view().unwrap());
    let at = view.read_with(cx, |t, _| t.place(ItemId(1), 8));
    let choose = |keys, cx: &mut VisualTestContext| {
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        key(cx, keys);
        app.asks_to_find("src/x.rs", Some(PLAN))
    };
    let copy = "down down down enter";
    let folder = "down down enter";
    let id = choose(copy, cx);
    app.refuse(id, "gone", cx);
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "src/x.rs"
    );
    let id = choose(copy, cx);
    app.found_file(id, "/work/x.rs", bc_proto::FileKind::Text, cx);
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "/work/x.rs"
    );
    let id = choose(folder, cx);
    app.found_file(id, "/work/x.rs", bc_proto::FileKind::Media, cx);
    assert_eq!(
        cx.read(|cx| cx.global::<crate::shell::panel::Revealed>().0.clone()),
        "/work/x.rs"
    );
    assert_eq!(cx.opened_url(), None);
    assert!(cx.debug_bounds("back").is_none());
    let id = choose(folder, cx);
    app.refuse(id, "Lookup failed.", cx);
    let id = app.asks_for_file("src/x.rs", Some(PLAN));
    app.refuse(id, "gone", cx);
    assert!(cx.debug_bounds("gone").is_some());
    assert!(cx.debug_bounds("back").is_some());
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn the_menu_for_a_tab_mark_or_document_uses_the_whole_path(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    let mut t = long(ONE);
    t.page.items.push(Item {
        content: Content::User(Prompt::from("plan.md [Tab #12 The news] ./docs")),
        ..text(TurnId(1), 5000)
    });
    app.opened(ONE, t, cx);
    let choose = |offset, keys, cx: &mut VisualTestContext| {
        let at = app.shell.read_with(cx, |s, cx| {
            s.pane
                .read(cx)
                .transcript()
                .read(cx)
                .place_in_message(ItemId(5000), offset)
        });
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        key(cx, keys);
    };
    let tab = bc_proto::home::tab(&bc_proto::home::home().unwrap(), 12);
    for (offset, name) in [(2, "plan.md"), (14, tab.to_str().unwrap())] {
        choose(offset, "down down down enter", cx);
        let id = app.asks_to_find(name, None);
        app.found_file(id, PLAN, bc_proto::FileKind::Text, cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), PLAN);
        assert_eq!(app.tab(cx), None);
    }
    choose(30, "down down enter", cx);
    let id = app.asks_to_find("./docs", None);
    app.found_file(id, "/tmp/docs", bc_proto::FileKind::Folder, cx);
    shows_folder("/tmp/docs", cx);
    assert_eq!(app.tab(cx), None);
}

#[gpui::test]
fn search_skips_the_numbers_in_a_code_file(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, answered("src/page.xml"), cx);
    app.click_answer(2, cx);
    let id = app.asks_for_file("src/page.xml", None);
    let source = format!("{}<p>123</p>", "<div/>\n".repeat(500));
    app.reply(id, file("/work/src/page.xml", &source), cx);
    key(cx, "ctrl-f 1 2 3");
    assert!(cx.debug_bounds("found 1 of 1").is_some());
    assert!(app.read_to(cx).0 > 400);
    assert_eq!(cx.opened_url(), None);
}

#[gpui::test]
fn remote_files_stay_in_the_reader_or_on_the_clipboard(cx: &mut TestAppContext) {
    use bc_proto::FileKind::*;
    let (app, cx) = setup(cx, snapshot(3));
    app.store.update(cx, |store, _| {
        store.fake_remote("desk");
        assert!(store.has(Feature::HtmlInBrowser));
    });
    resize(cx, WIDE);
    app.opened(ONE, answered("out/a.html"), cx);
    app.click_answer(2, cx);
    let id = app.asks_to_find("out/a.html", None);
    app.found_file(id, "/work/out/a.html", Page, cx);
    let id = app.asks_for_file("/work/out/a.html", None);
    app.reply(id, file("/work/out/a.html", "<p>hello</p>"), cx);
    assert_eq!(app.tab(cx), Some(Tab::File));

    cx.dispatch_action(keys::OpenFile("report.html".into(), Wish::Open, None));
    let id = app.asks_to_find("report.html", None);
    app.found_file(id, "/work/report.html", Folder, cx);
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "/work/report.html"
    );

    for (wish, kind, path) in [
        (Wish::Open, Folder, "/work/src"),
        (Wish::Open, Media, "/work/cover.jpg"),
        (Wish::Open, Other, "/work/bin"),
        (Wish::Folder, Text, "/work/source.rs"),
        (Wish::Folder, Page, "/work/preview.html"),
    ] {
        cx.dispatch_action(keys::OpenFile("./link".into(), wish, None));
        let id = app.asks_to_find("./link", None);
        app.found_file(id, path, kind, cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), path);
    }
    cx.dispatch_action(keys::OpenFile("./link".into(), Wish::Source, None));
    let id = app.asks_to_find("./link", None);
    app.found_file(id, "/work/doc.html", Page, cx);
    app.asks_for_file("/work/doc.html", None);
    assert_eq!(cx.opened_url(), None);
    assert!(!cx.read(|cx| cx.has_global::<crate::shell::panel::Revealed>()));
}
