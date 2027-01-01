use super::panel::{TILED, WIDE, asking, long, press, resize, width};
use super::shortcuts::{ONE, TWO};
use super::*;
use crate::keys::context::TERMINAL;
use crate::panel::Tab;
use crate::panel::terminal::{LAID, Terminal};
use crate::panel::tests::Sample;
use crate::theme::code_line;
use bc_proto::terminal::{
    self as proto, Colors, Cursor, Frame, Input, Key, Lines, MAX_LINES, Mods, Row, Run, Screen,
    Shape, Size,
};
use bc_proto::{CallError, ClientMsg, ErrorCode, encode};
use gpui::{
    Bounds, ClipboardItem, EntityInputHandler as _, KeyDownEvent, MouseButton, Pixels, Point,
    ScrollDelta, ScrollWheelEvent,
};
use gpui_component::theme::ThemeMode;
use std::time::Duration;

mod kept;
mod keyboard;
mod mouse;
mod others;

const OPEN: &str = "ctrl-shift-t";

/// Stands for the daemon. It has a shell in some threads, whose lines have the numbers from 0.
#[derive(Default)]
struct Host {
    /// Whether a shell runs in the thread that is asked about.
    up: bool,
    size: Size,
    lines: Vec<Row>,
    oldest: u64,
    alternate: bool,
    mouse: bool,
    /// What the window has, and the call that waits for more.
    shown: Screen,
    next: Option<u64>,
    /// Why nothing starts.
    broken: Option<&'static str>,
    /// Those of the window, each time it told them.
    colors: Vec<Colors>,
    /// Whether keys go there, each time the window told it.
    focus: Vec<bool>,
}

fn row(text: &str, continues: bool) -> Row {
    let run = Run {
        columns: text.chars().count() as u16,
        text: text.into(),
        wide: false,
        style: Default::default(),
    };
    let runs = if text.is_empty() { vec![] } else { vec![run] };
    Row { runs, continues }
}

fn done(id: u64, result: Result<Reply, ErrorCode>) -> ServerMsg {
    let error = |code| CallError {
        code,
        message: "The folder is gone: /work/café".into(),
    };
    ServerMsg::Reply {
        id,
        result: result.map_err(error),
    }
}

impl Host {
    fn screen(&self) -> Screen {
        let rows = usize::from(self.size.rows);
        let top = self.lines.len().saturating_sub(rows);
        let mut shown = self.lines[top..].to_vec();
        let last = shown.len().saturating_sub(1);
        let column = shown
            .last()
            .and_then(|row| row.runs.first())
            .map_or(0, |run| run.columns);
        shown.resize(rows, Row::default());
        let frame = Frame {
            size: self.size,
            dialog: None,
            top: top as u64,
            oldest: if self.alternate {
                top as u64
            } else {
                self.oldest
            },
            cursor: Some(Cursor {
                row: last as u16,
                column,
                shape: Shape::Block,
            }),
            alternate: self.alternate,
            mouse: self.mouse,
            ended: !self.up,
        };
        Screen { frame, rows: shown }
    }

    /// Answers what the window asks, until it asks for nothing more. Returns that, without `Next`, colours and focus.
    fn serve(&mut self, app: &Fixture, cx: &mut VisualTestContext) -> Vec<proto::Call> {
        let mut asked = vec![];
        cx.run_until_parked();
        loop {
            while let Ok(line) = app.sent.try_recv() {
                let Ok(ClientMsg::Call {
                    id,
                    call: Call::Terminal { call, .. },
                }) = serde_json::from_slice(&line)
                else {
                    continue;
                };
                let answer = match &call {
                    proto::Call::Open(_) if self.broken.is_some() => Err(ErrorCode::NotFound),
                    proto::Call::Show(_) if !self.up => Err(ErrorCode::Gone),
                    proto::Call::Open(size) | proto::Call::Show(size) => {
                        (self.up, self.size) = (true, *size);
                        self.shown = self.screen();
                        let all = self.shown.since(&Screen::default()).unwrap();
                        Ok(Reply::Terminal(all))
                    }
                    proto::Call::Next => {
                        self.next = Some(id);
                        continue;
                    }
                    proto::Call::Lines { from, to } => {
                        let top = self.screen().frame.top;
                        let from = (*from).clamp(self.oldest, top);
                        let to = (*to).clamp(from, top.min(from + MAX_LINES));
                        let rows = self.lines[from as usize..to as usize].to_vec();
                        Ok(Reply::Lines(Lines { from, rows }))
                    }
                    proto::Call::Resize(size) => {
                        self.size = *size;
                        Ok(Reply::Done)
                    }
                    proto::Call::Colors(colors) => {
                        self.colors.push(*colors);
                        app.push(done(id, Ok(Reply::Done)), cx);
                        continue;
                    }
                    proto::Call::Input(Input::Focus(on)) => {
                        self.focus.push(*on);
                        app.push(done(id, Ok(Reply::Done)), cx);
                        continue;
                    }
                    _ => Ok(Reply::Done),
                };
                app.push(done(id, answer), cx);
                asked.push(call);
            }
            let screen = self.screen();
            let news = screen.since(&self.shown).filter(|_| self.next.is_some());
            let Some((id, news)) = news.and_then(|news| Some((self.next.take()?, news))) else {
                return asked;
            };
            self.shown = screen;
            app.push(done(id, Ok(Reply::Terminal(news))), cx);
        }
    }

    fn print(&mut self, lines: &[&str], app: &Fixture, cx: &mut VisualTestContext) {
        self.lines.extend(lines.iter().map(|line| row(line, false)));
        self.serve(app, cx);
    }
}

fn text(text: &str) -> proto::Call {
    proto::Call::Input(Input::Text(text.into()))
}

/// With Control on a Mac too.
fn for_the_program(cx: &mut VisualTestContext, keys: &str) {
    for key in keys.split_whitespace() {
        hold(cx, Keystroke::parse(key).unwrap());
    }
}

fn pressed(key: Key, shift: bool, ctrl: bool) -> proto::Call {
    let mods = Mods {
        shift,
        ctrl,
        alt: false,
    };
    proto::Call::Input(Input::Key { key, mods })
}

/// A window with two threads.
fn window(cx: &mut TestAppContext, width: f32) -> (Fixture, Host, &mut VisualTestContext) {
    let (app, cx) = setup(cx, snapshot(5));
    resize(cx, width);
    app.opened(ONE, long(ONE), cx);
    let mut host = Host::default();
    host.serve(&app, cx);
    (app, host, cx)
}

/// With the terminal open, and that many numbered lines in it.
fn running(cx: &mut TestAppContext, lines: usize) -> (Fixture, Host, &mut VisualTestContext) {
    let (app, mut host, cx) = window(cx, WIDE);
    host.lines = (0..lines)
        .map(|i| row(&format!("line {i}"), false))
        .collect();
    key(cx, OPEN);
    host.serve(&app, cx);
    (app, host, cx)
}

impl Fixture {
    fn terminal(&self, cx: &VisualTestContext) -> Entity<Terminal> {
        let view = self
            .shell
            .read_with(cx, |s, _| s.panel.made().unwrap().view());
        view.downcast().unwrap()
    }

    /// The first line in sight, and what the bar at the bottom says.
    fn sees(&self, cx: &VisualTestContext) -> (u64, String) {
        self.terminal(cx).read_with(cx, |view, _| view.sees())
    }

    fn copied(&self, cx: &mut VisualTestContext) -> Option<String> {
        cx.read_from_clipboard()?.text()
    }

    fn mark(&self, cx: &VisualTestContext) -> Option<gpui::SharedString> {
        self.shell.read_with(cx, |s, _| {
            let mut tabs = s.panel.tabs();
            tabs.find(|(about, _)| about.tab == Tab::Terminal)
                .unwrap()
                .1
                .text()
        })
    }
}

/// The middle of that cell.
fn cell(app: &Fixture, cx: &mut VisualTestContext, column: f32, row: f32) -> Point<Pixels> {
    let (origin, width) = app.terminal(cx).read_with(cx, |view, _| view.first_cell());
    origin + point(width * (column + 0.5), px(code_line() * (row + 0.5)))
}

/// Over the twelfth column of the fifth row, both from 0.
fn wheel(app: &Fixture, by: f32, cx: &mut VisualTestContext) {
    let position = cell(app, cx, 12., 5.);
    let delta = ScrollDelta::Pixels(point(px(0.), px(by)));
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta,
        ..Default::default()
    });
}

/// A frame that takes the view from the last one does not know its parts.
fn part(app: &Fixture, cx: &mut VisualTestContext, name: &'static str) -> Option<Bounds<Pixels>> {
    app.terminal(cx).update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    cx.debug_bounds(name)
}

fn push(app: &Fixture, cx: &mut VisualTestContext, name: &'static str) {
    let at = part(app, cx, name).unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn its_key_starts_a_shell_and_everything_typed_arrives_in_order(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        let (app, mut host, cx) = window(cx, size);
        key(cx, OPEN);
        focused(cx, TERMINAL);
        // Before there is an answer.
        key(cx, "l s enter");
        let screen = part(&app, cx, "screen").unwrap();
        let width = app
            .terminal(cx)
            .read_with(cx, |view, _| view.first_cell().1);
        let columns = ((screen.size.width - px(24.)) / width) as u16;
        let rows = ((screen.size.height - px(4.)) / px(code_line())) as u16;
        assert_eq!(
            host.serve(&app, cx),
            [
                proto::Call::Open(Size { columns, rows }),
                text("l"),
                text("s"),
                pressed(Key::Enter, false, false),
            ]
        );
        for_the_program(
            cx,
            "a escape ctrl-c tab shift-tab ctrl-j f6 ctrl-/ ctrl-b shift-up",
        );
        assert_eq!(
            host.serve(&app, cx),
            [
                text("a"),
                pressed(Key::Escape, false, false),
                pressed(Key::Char('c'), false, true),
                pressed(Key::Tab, false, false),
                pressed(Key::Tab, true, false),
                pressed(Key::Char('j'), false, true),
                pressed(Key::F(6), false, false),
                pressed(Key::Char('/'), false, true),
                pressed(Key::Char('b'), false, true),
                pressed(Key::Up, true, false),
            ]
        );
        assert_eq!(app.draft(cx), "");
        // Its key closes it, and the shell stays. With the key it comes back.
        key(cx, OPEN);
        assert_eq!(host.serve(&app, cx), [proto::Call::Close]);
        focused(cx, context::COMPOSER);
        key(cx, OPEN);
        assert_eq!(
            host.serve(&app, cx),
            [proto::Call::Open(Size { columns, rows })]
        );
    }
}

#[gpui::test]
fn composed_letters_arrive_whole(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    let view = app.terminal(cx);
    let compose = |text: &str, cx: &mut VisualTestContext| {
        view.update_in(cx, |view, window, cx| {
            view.replace_and_mark_text_in_range(None, text, None, window, cx);
        });
    };
    compose("~", cx);
    assert_eq!(host.serve(&app, cx), []);
    let marked = view.update_in(cx, |view, window, cx| view.marked_text_range(window, cx));
    assert_eq!(marked, Some(0..1));
    // The key that ends it has a name of its own.
    let mut stroke = Keystroke::parse("a").unwrap();
    (stroke.key, stroke.key_char) = ("atilde".into(), Some("ã".into()));
    hold(cx, stroke);
    let marked = view.update_in(cx, |view, window, cx| view.marked_text_range(window, cx));
    assert_eq!(marked, None);
    cx.simulate_input("çé");
    // An input method can bring whole words.
    view.update_in(cx, |view, window, cx| {
        view.replace_text_in_range(None, "日本語", window, cx);
    });
    assert_eq!(host.serve(&app, cx), ["ã", "ç", "é", "日本語"].map(text));
    // The list of the input method opens at the cursor.
    let at = view.update_in(cx, |view, window, cx| {
        view.bounds_for_range(0..0, Default::default(), window, cx)
    });
    assert!(at.unwrap().contains(&cell(&app, cx, 6., 2.)));
}

#[gpui::test]
fn the_daemon_knows_the_colours_of_the_window(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    let mut told = |cx: &mut VisualTestContext| {
        host.serve(&app, cx);
        std::mem::take(&mut host.colors)
    };
    let dark = told(cx);
    assert!(matches!(dark[..], [Colors { ground, .. }] if ground[0] < 60));
    cx.update(|window, cx| {
        crate::theme::apply(ThemeMode::Light, cx);
        window.refresh();
    });
    cx.run_until_parked();
    let light = told(cx);
    assert!(matches!(light[..], [Colors { ground, .. }] if ground[0] > 200));
    // Another shell has to hear it too.
    key(cx, &format!("{OPEN} {OPEN}"));
    assert_eq!(told(cx), light);
}

#[gpui::test]
fn a_dead_key_alone_sends_nothing(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    // As it comes from the desktop. A simulated key would have a character.
    for dead in ["dead_tilde", "shift-dead_diaeresis", "alt-dead_acute"] {
        cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(dead).unwrap(),
            is_held: false,
            prefer_character_input: false,
        });
    }
    assert_eq!(host.serve(&app, cx), []);
}

#[gpui::test]
fn the_keys_for_the_next_thread_lead_out_of_a_shell(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        for next in ["ctrl-tab", "ctrl-shift-tab"] {
            let (app, mut host, cx) = running(cx, 3);
            resize(cx, size);
            host.serve(&app, cx);
            focused(cx, TERMINAL);
            key(cx, next);
            assert_ne!(app.showing(cx), Some(Showing::Thread(ONE)));
            let asked = host.serve(&app, cx);
            // Beside the conversation the tab comes along.
            match size {
                WIDE => assert!(matches!(
                    asked[..],
                    [proto::Call::Close, proto::Call::Show(_)]
                )),
                _ => assert_eq!(asked, [proto::Call::Close], "{next}"),
            }
        }
    }
}

#[gpui::test]
fn after_a_shell_escape_does_what_the_status_line_says(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        for runs in [true, false] {
            let (app, mut host, cx) = window(cx, size);
            let button = |cx: &mut VisualTestContext| width(cx, "stop").unwrap();
            let esc = button(cx);
            key(cx, OPEN);
            host.serve(&app, cx);
            key(cx, "escape escape");
            assert_eq!(
                host.serve(&app, cx),
                [Key::Escape, Key::Escape].map(|key| pressed(key, false, false))
            );
            host.up = runs;
            host.serve(&app, cx);
            // Where no shell runs, Escape leads out too.
            key(cx, if runs { OPEN } else { "escape" });
            host.serve(&app, cx);
            focused(cx, context::COMPOSER);
            assert_eq!(button(cx) == esc, runs);
            key(cx, "escape");
            let why = cx.debug_bounds("That Esc stopped nothing. Ctrl+. stops.");
            if runs {
                let stop = Call::Stop {
                    thread: ONE,
                    force: false,
                };
                assert_eq!(app.call().1, stop);
                assert!(why.is_none());
            } else {
                assert!(app.sent.is_empty());
                assert!(why.is_some());
                key(cx, "left");
                assert_eq!(button(cx), esc);
            }
        }
    }
}

#[gpui::test]
fn a_shell_goes_on_behind_the_conversation_of_another_thread(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 100);
    resize(cx, TILED);
    host.serve(&app, cx);
    assert_eq!(app.tab(cx), Some(Tab::Terminal));
    key(cx, "ctrl-tab");
    assert_eq!(app.showing(cx), Some(Showing::Thread(TWO)));
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
    assert_eq!(host.serve(&app, cx), [proto::Call::Close]);
    host.lines.push(row("done meanwhile", false));
    // There is no room for it yet.
    key(cx, "ctrl-shift-tab");
    assert_eq!(app.tab(cx), None);
    assert_eq!(host.serve(&app, cx), []);
    resize(cx, WIDE);
    // It asks for the shell that runs, and starts none.
    let asked = host.serve(&app, cx);
    assert!(matches!(asked[..], [proto::Call::Show(_)]), "{asked:?}");
    assert_eq!(app.tab(cx), Some(Tab::Terminal));
    let view = app.terminal(cx);
    let sees = view.read_with(cx, |view, _| view.text_in_sight());
    assert!(sees.ends_with("line 98\nline 99\ndone meanwhile"), "{sees}");
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn another_thread_shows_its_shell_or_offers_one(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    press(cx, "field");
    host.up = false;
    // The next thread shows its own at once, and none stays open behind it.
    for thread in ["ctrl-2", "ctrl-3", "ctrl-4", "ctrl-2"] {
        key(cx, thread);
        let asked = host.serve(&app, cx);
        assert!(
            matches!(asked[..], [proto::Call::Close, proto::Call::Show(_)]),
            "{asked:?}"
        );
    }
    assert!(part(&app, cx, "start shell").is_some());
    focused(cx, context::COMPOSER);
    // Keys do nothing there, but those of the window work, and Enter starts one.
    key(cx, "shift-f6 shift-f6 shift-f6");
    focused(cx, "Screen");
    key(cx, "a down ctrl-shift-v ctrl-shift-q");
    assert_eq!(host.serve(&app, cx), []);
    assert_eq!(app.draft(cx), "");
    key(cx, "enter");
    let asked = host.serve(&app, cx);
    assert!(matches!(asked[..], [proto::Call::Open(_)]), "{asked:?}");
    focused(cx, TERMINAL);
    // The other one has its own still.
    press(cx, "field");
    key(cx, "ctrl-1");
    let asked = host.serve(&app, cx);
    assert!(
        matches!(asked[..], [proto::Call::Close, proto::Call::Show(_)]),
        "{asked:?}"
    );
    assert!(part(&app, cx, "start shell").is_none());
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn when_the_shell_ends_its_last_screen_stays_until_enter(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 100);
    // The key that ended it is still down.
    let enter = Keystroke::parse("enter").unwrap();
    hold(cx, enter.clone());
    host.up = false;
    host.serve(&app, cx);
    hold(cx, enter);
    key(cx, "a ctrl-c");
    assert_eq!(host.serve(&app, cx), []);
    assert_eq!(app.draft(cx), "");
    let (first, says) = app.sees(cx);
    assert!(first > 50);
    assert_eq!(says, "The shell ended.");
    assert!(part(&app, cx, "end shell").is_none());
    // It can still be copied.
    mouse::clicks(&app, cx, 1., f32::from(host.size.rows) - 1., 3);
    key(cx, "ctrl-shift-c");
    assert_eq!(app.copied(cx).unwrap(), "line 99");
    // Whoever comes back to it sees it too.
    key(cx, &format!("ctrl-k {OPEN}"));
    assert_eq!(host.serve(&app, cx), []);
    host.lines.clear();
    key(cx, "enter");
    let asked = host.serve(&app, cx);
    assert!(matches!(asked[..], [proto::Call::Open(_)]), "{asked:?}");
    assert_eq!(app.sees(cx), (0, String::new()));
    focused(cx, TERMINAL);
}

#[gpui::test]
fn it_says_why_no_shell_started(cx: &mut TestAppContext) {
    let (app, mut host, cx) = window(cx, TILED);
    host.broken = Some("gone");
    key(cx, OPEN);
    host.serve(&app, cx);
    let why = app
        .terminal(cx)
        .read_with(cx, |view, _| view.failed().map(str::to_owned));
    assert_eq!(why.unwrap(), "The folder is gone: /work/café");
    // The keys of the window work, and it can be tried again.
    host.broken = None;
    push(&app, cx, "start shell");
    host.serve(&app, cx);
    focused(cx, TERMINAL);
    assert!(part(&app, cx, "start shell").is_none());
    // The last screen of the one before is not below what says why.
    host.print(&["ready"], &app, cx);
    host.up = false;
    host.serve(&app, cx);
    host.broken = Some("gone");
    let sees = |cx: &mut VisualTestContext| {
        let view = app.terminal(cx);
        view.read_with(cx, |view, _| {
            (view.failed().is_some(), view.text_in_sight())
        })
    };
    assert_eq!(sees(cx), (false, "ready".into()));
    key(cx, "enter");
    host.serve(&app, cx);
    assert_eq!(sees(cx), (true, String::new()));
}

#[gpui::test]
fn a_shell_that_hangs_can_be_ended(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    push(&app, cx, "end shell");
    assert_eq!(host.serve(&app, cx), [proto::Call::End]);
    assert_eq!(app.sees(cx).1, "Ending the shell.");
    focused(cx, TERMINAL);
    let end = Keystroke::parse("ctrl-shift-q").unwrap();
    for _ in 0..3 {
        hold(cx, end.clone());
    }
    assert_eq!(host.serve(&app, cx), [proto::Call::End]);
}

#[gpui::test]
fn its_size_follows_the_panel_once_for_each_change(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    let before = host.size;
    let edge = cx.debug_bounds("edge").unwrap().center();
    let drag = |by: f32, cx: &mut VisualTestContext| {
        let to = edge - point(px(by), px(0.));
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    };
    cx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::none());
    let width = f32::from(
        app.terminal(cx)
            .read_with(cx, |view, _| view.first_cell().1),
    );
    // Dot by dot over ten columns, while the daemon answers now and then.
    let mut asked = vec![];
    for by in 0..(width * 10.) as i32 + 1 {
        drag(by as f32, cx);
        if by % 4 == 0 {
            asked.extend(host.serve(&app, cx));
        }
    }
    asked.extend(host.serve(&app, cx));
    let last = Size {
        columns: before.columns + 10,
        ..before
    };
    assert_eq!(asked.last(), Some(&proto::Call::Resize(last)));
    assert!((2..=10).contains(&asked.len()), "{asked:?}");
    let sizes: Vec<_> = asked.iter().map(|call| format!("{call:?}")).collect();
    assert!(sizes.windows(2).all(|two| two[0] != two[1]));
    // It asks for nothing while an answer is missing.
    for by in [0., 100., 200.] {
        drag(by, cx);
    }
    let waiting: Vec<_> = std::iter::from_fn(|| app.sent.try_recv().ok()).collect();
    assert_eq!(waiting.len(), 1);
    resize(cx, WIDE);
}

#[gpui::test]
fn somebody_who_types_has_the_size_of_their_window(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    let own = host.size;
    host.size = Size {
        columns: 200,
        rows: 100,
    };
    host.serve(&app, cx);
    assert_eq!(app.sees(cx).0, 0);
    key(cx, "a");
    assert_eq!(host.serve(&app, cx), [proto::Call::Resize(own), text("a")]);
    key(cx, "b");
    assert_eq!(host.serve(&app, cx), [text("b")]);
}

#[gpui::test]
fn what_somebody_reads_stays_until_they_type(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 5000);
    let end = app.sees(cx).0;
    key(cx, "shift-pageup shift-pageup");
    let asked = host.serve(&app, cx);
    assert!(
        matches!(asked[..], [proto::Call::Lines { .. }]),
        "{asked:?}"
    );
    let (at, says) = app.sees(cx);
    let page = u64::from(host.size.rows) - 1;
    assert_eq!(
        (at, says),
        (end - 2 * page, format!("{} lines below", 2 * page))
    );
    let more: Vec<String> = (0..300).map(|i| format!("more {i}")).collect();
    for lines in more.chunks(7) {
        host.print(
            &lines.iter().map(|line| &**line).collect::<Vec<_>>(),
            &app,
            cx,
        );
        assert_eq!(app.sees(cx).0, at);
    }
    assert_eq!(app.sees(cx).1, format!("{} lines below", 2 * page + 300));
    key(cx, "shift-pagedown");
    assert_eq!(app.sees(cx).0, at + page);
    key(cx, "x");
    assert_eq!(app.sees(cx), (end + 300, String::new()));
    // To the start and back, with everything that is on the way.
    for _ in 0..500 {
        key(cx, "shift-pageup");
        host.serve(&app, cx);
        let seen = app
            .terminal(cx)
            .read_with(cx, |view, _| view.text_in_sight());
        let first = app.sees(cx).0;
        let expected = match first.checked_sub(5000) {
            Some(more) => format!("more {more}\n"),
            None => format!("line {first}\n"),
        };
        assert!(seen.starts_with(&expected), "{seen}");
        if app.sees(cx).0 == 0 {
            break;
        }
    }
    assert_eq!(app.sees(cx).0, 0);
}

#[gpui::test]
fn what_moves_up_stays_in_sight_before_the_daemon_says_it_again(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 200);
    // Half of what is in sight then is still on the screen.
    let half = u64::from(host.size.rows) / 2;
    wheel(&app, code_line() * half as f32, cx);
    host.serve(&app, cx);
    let view = app.terminal(cx);
    let seen = |cx: &VisualTestContext| {
        let text = view.read_with(cx, |view, _| view.text_in_sight());
        (app.sees(cx).0, text)
    };
    let before = seen(cx);
    let first = before.0;
    let all: Vec<_> = (first..first + u64::from(host.size.rows))
        .map(|i| format!("line {i}"))
        .collect();
    assert_eq!(before.1, all.join("\n"));
    host.lines
        .extend((0..half).map(|i| row(&format!("more {i}"), false)));
    // The update alone. What the window asks for then has no answer yet.
    let screen = host.screen();
    let news = screen.since(&host.shown).unwrap();
    host.shown = screen;
    let id = host.next.take().unwrap();
    app.push(done(id, Ok(Reply::Terminal(news))), cx);
    assert_eq!(seen(cx), before);
    host.serve(&app, cx);
    assert_eq!(seen(cx), before);
}

#[gpui::test]
fn the_wheel_scrolls_unless_the_program_has_it(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 200);
    let end = app.sees(cx).0;
    let wheel = |by: f32, cx: &mut VisualTestContext| wheel(&app, by, cx);
    wheel(code_line() * 3., cx);
    assert_eq!(app.sees(cx).0, end - 3);
    // Parts of a line add up.
    for _ in 0..4 {
        wheel(code_line() / 4., cx);
    }
    assert_eq!(app.sees(cx).0, end - 4);
    wheel(code_line() * -100., cx);
    assert_eq!(app.sees(cx).0, end);
    host.serve(&app, cx);
    host.alternate = true;
    host.serve(&app, cx);
    wheel(code_line() * 3., cx);
    wheel(code_line() * -2., cx);
    key(cx, "shift-pageup");
    let turned = |up, lines| {
        proto::Call::Input(Input::Wheel {
            up,
            lines,
            column: 12,
            row: 5,
        })
    };
    let page = pressed(Key::PageUp, true, false);
    let expected = [turned(true, 3), turned(false, 2), page];
    assert_eq!(host.serve(&app, cx), expected);
    // One that asked for the mouse hears of each turn once, whether it covers the lines or not.
    host.mouse = true;
    for alternate in [true, false] {
        host.alternate = alternate;
        host.serve(&app, cx);
        for by in [3., 3., -6., -1., -1.] {
            wheel(code_line() * by, cx);
        }
        assert_eq!(
            host.serve(&app, cx),
            [turned(true, 1), turned(true, 1), turned(false, 2)]
        );
        wheel(-code_line(), cx);
        assert_eq!(host.serve(&app, cx), [turned(false, 1)]);
    }
    // What was before is not the program's.
    key(cx, "shift-pageup");
    let above = app.sees(cx).0;
    wheel(code_line() * 6., cx);
    assert_eq!(app.sees(cx).0, above - 6);
    let asked = host.serve(&app, cx);
    assert!(
        asked
            .iter()
            .all(|call| matches!(call, proto::Call::Lines { .. })),
        "{asked:?}"
    );
}

#[gpui::test]
fn it_pastes_once_and_as_it_is(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    let copied = "make\n\tall é\n";
    cx.write_to_clipboard(ClipboardItem::new_string(copied.into()));
    let paste = proto::Call::Input(Input::Paste(copied.into()));
    for stroke in ["ctrl-shift-v", "shift-insert"] {
        for _ in 0..3 {
            hold(cx, keys::pressed(stroke));
        }
        assert_eq!(
            host.serve(&app, cx),
            std::slice::from_ref(&paste),
            "{stroke}"
        );
    }
    cx.write_to_clipboard(ClipboardItem::new_string("\u{1}".repeat(5 << 20)));
    key(cx, "ctrl-shift-v");
    assert_eq!(host.serve(&app, cx), []);
    assert_eq!(app.sees(cx).1, "The copied text is too long to paste.");
    let longest = encode(&ClientMsg::Call {
        id: 1,
        call: Call::Terminal {
            thread: ONE,
            call: proto::Call::Input(Input::Paste("\u{1}".repeat(4 << 20))),
        },
    });
    assert!(longest.len() < bc_proto::MAX_CALL_BYTES);
    key(cx, "a");
    host.serve(&app, cx);
    assert_eq!(app.sees(cx).1, "");
}

#[gpui::test]
fn its_button_shows_that_something_runs_also_while_it_is_closed(cx: &mut TestAppContext) {
    let (app, mut host, cx) = window(cx, WIDE);
    let program = |thread, runs| ServerMsg::Program { thread, runs };
    assert_eq!(app.mark(cx), None);
    app.push(program(ONE, true), cx);
    assert_eq!(app.mark(cx).unwrap(), "●");
    key(cx, "ctrl-2");
    assert_eq!(app.mark(cx), None);
    app.push(program(TWO, true), cx);
    app.push(program(ONE, false), cx);
    assert!(app.mark(cx).is_some());
    key(cx, "ctrl-1");
    assert_eq!(app.mark(cx), None);
    assert_eq!(host.serve(&app, cx), [], "nothing is asked for it");
}

#[gpui::test]
fn it_comes_back_with_the_connection(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    let again = |cx: &mut VisualTestContext| {
        app.store.update(cx, |store, cx| {
            store.receive(vec![Event::Down(Down::Lost("gone".into()))], cx);
        });
        cx.run_until_parked();
        key(cx, "x");
        assert_eq!(app.sees(cx).1, "There was no connection to the daemon.");
        let (send, sent) = smol::channel::unbounded();
        app.store
            .update(cx, |store, cx| store.receive(vec![Event::Up { send }], cx));
        cx.run_until_parked();
        sent
    };
    let app = Fixture {
        sent: again(cx),
        shell: app.shell.clone(),
        store: app.store.clone(),
    };
    host.next = None;
    host.focus.clear();
    let asked = host.serve(&app, cx);
    assert_eq!(host.focus, [true]);
    // Then the banner about the connection goes, and there is more room.
    assert!(
        matches!(asked[..], [proto::Call::Show(_), proto::Call::Resize(_)]),
        "{asked:?}"
    );
    host.print(&["back"], &app, cx);
    let seen = app
        .terminal(cx)
        .read_with(cx, |view, _| view.text_in_sight());
    assert!(seen.ends_with("line 2\nback"), "{seen}");
}

#[gpui::test]
fn without_a_connection_only_a_start_fails(cx: &mut TestAppContext) {
    let (app, _host, cx) = running(cx, 3);
    app.store.update(cx, |store, cx| {
        store.receive(vec![Event::Down(Down::Lost("gone".into()))], cx);
    });
    press(cx, "field");
    key(cx, "ctrl-2");
    let failed = |cx: &mut VisualTestContext| {
        let view = app.terminal(cx);
        view.read_with(cx, |view, _| view.failed().map(str::to_owned))
    };
    assert_eq!(failed(cx), None);
    assert!(part(&app, cx, "start shell").is_none());
    key(cx, &format!("{OPEN} {OPEN} {OPEN}"));
    let why = "There was no connection to the daemon.";
    assert_eq!(failed(cx).unwrap(), why);
}

#[gpui::test]
fn it_draws_once_for_an_update_and_not_at_all_without(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    app.opened(ONE, Default::default(), cx);
    let mut host = Host::default();
    key(cx, OPEN);
    host.serve(&app, cx);
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    let before = FRAMES.get();
    // The ages in the sidebar count minutes.
    cx.executor().advance_clock(Duration::from_secs(30));
    cx.run_until_parked();
    assert_eq!(FRAMES.get(), before);
    host.print(&["more"], &app, cx);
    assert_eq!(FRAMES.get(), before + 1);
    // Hidden it hears nothing.
    key(cx, OPEN);
    assert_eq!(host.serve(&app, cx), [proto::Call::Close]);
    let before = FRAMES.get();
    host.print(&["more"], &app, cx);
    assert_eq!(FRAMES.get(), before);
}

#[gpui::test]
fn what_nobody_sees_asks_for_nothing_more(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    let view = app.terminal(cx);
    let sees = |cx: &VisualTestContext| view.read_with(cx, |view, _| view.text_in_sight());
    host.print(&["one"], &app, cx);
    // The window paints it no more, as when no part of the window is in sight.
    cx.update(|w, cx| app.shell.update(cx, |s, cx| s.panel.put::<Sample>(w, cx)));
    app.shell.update(cx, |_, cx| cx.notify());
    // It has asked for the next one already, and leaves that as it is.
    host.print(&["two"], &app, cx);
    host.print(&["three"], &app, cx);
    assert!(sees(cx).ends_with("one\ntwo"));
    assert!(host.next.is_none());
}

#[gpui::test]
fn only_what_an_update_changed_is_laid_out_again(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 100);
    let view = app.terminal(cx);
    let rows = usize::from(host.size.rows);
    let laid = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        LAID.take()
    };
    assert_eq!(laid(cx), rows);
    let frames = FRAMES.get();
    view.update(cx, |_, cx| cx.notify());
    assert_eq!(laid(cx), 0);
    assert_eq!(FRAMES.get(), frames + 1);
    host.print(&["more", "and more"], &app, cx);
    assert_eq!(laid(cx), 2);
    cx.update(|window, cx| {
        crate::theme::apply(ThemeMode::Light, cx);
        window.refresh();
    });
    assert_eq!(laid(cx), rows);
}

#[gpui::test]
fn the_window_keeps_its_keys_and_shows_a_question(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        for (stroke, part) in [
            ("ctrl-shift-n", context::PICKER),
            ("ctrl-shift-a", context::PICKER),
            ("ctrl-shift-m", context::PICKER),
            ("ctrl-shift-e", context::PICKER),
        ] {
            let (app, mut host, cx) = window(cx, size);
            key(cx, OPEN);
            host.serve(&app, cx);
            focused(cx, TERMINAL);
            key(cx, stroke);
            focused(cx, part);
            assert_eq!(
                host.serve(&app, cx)
                    .iter()
                    .filter(|call| matches!(call, proto::Call::Input(_)))
                    .count(),
                0
            );
        }
        // Another tab, and out.
        let (app, mut host, cx) = window(cx, size);
        key(cx, OPEN);
        host.serve(&app, cx);
        assert!(cx.debug_bounds("way out").is_some());
        key(cx, super::panel::SAMPLE);
        assert_eq!(app.tab(cx), Some(Tab::Sample));
        key(cx, &format!("{OPEN} {OPEN}"));
        assert_eq!(app.tab(cx), None);
        focused(cx, context::COMPOSER);
    }
    // One that covers the conversation has the question below it, and that takes its rows from the shell.
    let (app, cx) = setup(cx, snapshot(5));
    resize(cx, TILED);
    app.opened(ONE, asking(ONE), cx);
    let mut host = Host::default();
    key(cx, OPEN);
    host.serve(&app, cx);
    focused(cx, TERMINAL);
    let asked = part(&app, cx, "screen").unwrap().size.height;
    app.live(Default::default(), cx);
    let asked_nothing = part(&app, cx, "screen").unwrap().size.height;
    assert!(asked < asked_nothing);
    let sizes = host.serve(&app, cx);
    assert!(matches!(sizes[..], [proto::Call::Resize(_)]), "{sizes:?}");
}
