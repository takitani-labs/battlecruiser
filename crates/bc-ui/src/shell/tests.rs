use super::dialog::Dialog;
use super::*;
use crate::link::{Down, Event};
use crate::store::next_call;
use bc_proto::{
    Account, AccountId, Call, Config, Defaults, Project, Recent, Reply, ServerMsg,
    Shell as Snapshot, State, Thread,
};
use gpui::{Keystroke, Modifiers, TestAppContext, VisualTestContext, point, size};
use gpui_component::{Root, theme::ThemeMode};
use smol::channel::Receiver;
use std::cell::Cell;

pub(super) fn thread(i: i64) -> Thread {
    Thread {
        id: ThreadId(i),
        project: ProjectId(1 + i % 2),
        title: format!("Issue number {i}"),
        config: Config {
            mode: None,
            account: AccountId(1),
            model: None,
            effort: None,
            teleport: None,
            ultracode: false,
        },
        state: State::Idle,
        since: 0,
        returned: -i,
        unseen: false,
        worktree: None,
        elsewhere: None,
        closed: None,
        snoozed: None,
        highlights: vec![],
        highlights_more: 0,
        suggestion: None,
        opened_by: None,
        approach: Default::default(),
    }
}

pub(super) fn project(i: i64, name: &str) -> Project {
    Project {
        id: ProjectId(i),
        name: name.into(),
        path: format!("/work/{name}"),
        config: None,
        in_worktree: None,
    }
}

pub(super) fn snapshot(n: i64) -> Snapshot {
    Snapshot {
        search: Some(true),
        in_worktrees: false,
        off: Default::default(),
        translation: Default::default(),
        releases: vec![],
        threads: (1..=n).map(thread).collect(),
        projects: vec![project(1, "café"), project(2, "zebra"), project(3, "empty")],
        accounts: vec![Account {
            modes: vec![],
            id: AccountId(1),
            name: "personal".into(),
            home: "/account".into(),
            engine: "claude".into(),
            agent: "Claude".into(),
            shares: true,
            signs_in: true,
            used: Some(true),
            present: true,
            models: vec![],
            model: None,
            effort: None,
            defaults: Defaults::default(),
            limited_until: None,
            mode: None,
            quota: None,
        }],
        interrupted: Default::default(),
        links_inbox: 0,
        skills: vec![],
    }
}

pub(super) struct Fixture {
    pub shell: Entity<Shell>,
    pub store: Entity<Store>,
    pub sent: Receiver<Vec<u8>>,
}

impl Fixture {
    pub fn showing(&self, cx: &VisualTestContext) -> Option<Showing> {
        self.shell.read_with(cx, |s, cx| s.pane.read(cx).showing())
    }

    pub fn call(&self) -> (u64, Call) {
        loop {
            let (id, call) = next_call(&self.sent);
            if !matches!(
                call,
                Call::Draft { .. }
                    | Call::Open { .. }
                    | Call::Close { .. }
                    | Call::InRepository { .. }
                    | Call::Recent
            ) {
                return (id, call);
            }
        }
    }

    pub fn reply(&self, id: u64, reply: Reply, cx: &mut VisualTestContext) {
        self.store.update(cx, |s, cx| s.reply(id, Ok(reply), cx));
        cx.run_until_parked();
    }

    /// As if agents had worked in these folders, there last in the first one.
    pub fn worked_in(&self, paths: &[&str], cx: &mut VisualTestContext) {
        self.store.update(cx, |s, _| s.look_for_projects());
        self.found(paths, cx);
    }

    /// Answers the look for projects that was asked for first.
    pub fn found(&self, paths: &[&str], cx: &mut VisualTestContext) {
        let id = loop {
            if let (id, Call::Recent) = next_call(&self.sent) {
                break id;
            }
        };
        let found = paths.iter().enumerate().map(|(i, path)| Recent {
            path: path.to_string(),
            last: 1000 - i as i64,
            repo: true,
        });
        self.reply(id, Reply::Recent(found.collect()), cx);
    }

    pub fn push(&self, msg: ServerMsg, cx: &mut VisualTestContext) {
        self.store.update(cx, |s, cx| s.push(msg, cx));
        cx.run_until_parked();
    }

    fn shown(&self, cx: &VisualTestContext) -> Vec<ThreadId> {
        self.shell.read_with(cx, |s, cx| {
            s.threads
                .read(cx)
                .rows
                .iter()
                .map(|r| r.thread().unwrap())
                .collect()
        })
    }

    fn cursor(&self, cx: &VisualTestContext) -> Option<ThreadId> {
        self.shell
            .read_with(cx, |s, cx| s.threads.read(cx).cursor.and_then(Row::thread))
    }

    fn visible(&self, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| self.shell.read(cx).visible(window))
    }

    pub fn dialog(&self, cx: &VisualTestContext) -> bool {
        self.shell.read_with(cx, |s, _| s.layer.is_some())
    }
}

pub(super) fn setup(cx: &mut TestAppContext, data: Snapshot) -> (Fixture, &mut VisualTestContext) {
    let mut sent = None;
    let store = cx.new(|cx| {
        let (store, calls) = Store::fake(data, cx);
        sent = Some(calls);
        store
    });
    let (shell, cx) = mount(cx, store.clone());
    (
        Fixture {
            shell,
            store,
            sent: sent.unwrap(),
        },
        cx,
    )
}

/// With this a frame keeps what it can, as in the released window.
pub(super) struct Keep;
impl gpui::Global for Keep {}

thread_local!(pub(super) static FRAMES: Cell<usize> = const { Cell::new(0) });

/// Goes up with every frame of the window.
struct Counted(Entity<Shell>);

impl Render for Counted {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        FRAMES.set(FRAMES.get() + 1);
        self.0.clone()
    }
}

pub(super) fn mount(
    cx: &mut TestAppContext,
    store: Entity<Store>,
) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        // Some tests go through several windows.
        if !cx.has_global::<gpui_component::Theme>() {
            gpui_component::init(cx);
            crate::theme::apply(ThemeMode::Dark, cx);
            keys::bind(cx);
        }
    });
    let mut out = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let shell = cx.new(|cx| Shell::new(store, window, cx));
        out = Some(shell.clone());
        let counted = cx.new(|_| Counted(shell));
        Root::new(counted, window, cx).bordered(false)
    });
    cx.update(|w, _| w.activate_window());
    cx.simulate_resize(size(px(1200.), px(800.)));
    cx.run_until_parked();
    (out.unwrap(), cx)
}

/// What a click on a folder leads to: only Linux opens it.
#[track_caller]
fn shows_folder(path: &str, cx: &mut VisualTestContext) {
    if cfg!(target_os = "linux") {
        assert_eq!(cx.opened_url(), Some(format!("file://{path}")));
        return;
    }
    let shown = cx.read(|cx| cx.global::<crate::shell::panel::Revealed>().0.clone());
    assert_eq!((shown.as_str(), cx.opened_url()), (path, None));
}

pub(super) fn key(cx: &mut VisualTestContext, key: &str) {
    for key in key.split_whitespace() {
        let mut stroke = keys::pressed(key);
        if key == "enter" {
            stroke.key_char = None;
        }
        hold(cx, stroke.clone());
        cx.simulate_event(gpui::KeyUpEvent { keystroke: stroke });
    }
}

/// It is still down after that.
pub(super) fn hold(cx: &mut VisualTestContext, key: Keystroke) {
    cx.update(|w, cx| w.dispatch_keystroke(key, cx));
    cx.run_until_parked();
}

pub(super) fn click(cx: &mut VisualTestContext, x: f32, y: f32) {
    cx.simulate_click(point(px(x), px(y)), Modifiers::none());
}

pub(super) fn focused(cx: &mut VisualTestContext, name: &str) {
    cx.update(|w, _| {
        assert!(
            in_part(w, name),
            "wanted {name}, got {:?}",
            w.context_stack()
        )
    });
}

#[gpui::test]
fn filter_searches_all_names_and_enter_opens_the_first_match(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(10_000));
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(1))));
    focused(cx, context::COMPOSER);
    key(cx, "ctrl-k");
    focused(cx, "Input");
    key(cx, "c a f e space p e r space 1 0 0 0 0");
    assert_eq!(app.shown(cx), [ThreadId(10_000)]);
    key(cx, "enter");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(10_000))));
    focused(cx, context::COMPOSER);
    key(cx, "ctrl-k x");
    assert!(app.shown(cx).is_empty());
    key(cx, "enter escape");
    assert_eq!(app.shown(cx).len(), 10_000);
    focused(cx, "Input");
    key(cx, "escape");
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn cursor_moves_by_row_and_page_and_follows_its_thread(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(2000));
    key(cx, "f6 down down up");
    assert_eq!(app.cursor(cx), Some(ThreadId(2)));
    key(cx, "pagedown");
    assert!(app.cursor(cx).unwrap().0 >= 10);
    key(cx, "pageup");
    assert_eq!(app.cursor(cx), Some(ThreadId(2)));
    key(cx, "end");
    assert_eq!(app.cursor(cx), Some(ThreadId(2000)));
    let scroll = app
        .shell
        .read_with(cx, |s, cx| s.threads.read(cx).scroll.clone());
    let offset = scroll.0.borrow().base_handle.offset();
    assert!(offset.y < px(-90_000.));
    let mut last = thread(2000);
    last.state = State::Question;
    app.push(ServerMsg::Thread(last), cx);
    assert_eq!(app.cursor(cx), Some(ThreadId(2000)));
    assert_eq!(offset, scroll.0.borrow().base_handle.offset());
    key(cx, "enter");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(2000))));
    assert_eq!(scroll.0.borrow().base_handle.offset().y, px(0.));
    key(cx, "f6 end home down enter");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(1))));
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn clicks_and_shortcuts_use_filtered_rows_and_wrap(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(24));
    click(cx, 50., 220.);
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(2))));
    focused(cx, context::COMPOSER);
    key(cx, "ctrl-k z ctrl-9");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(17))));
    key(cx, "ctrl-1 ctrl-shift-tab");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(23))));
    key(cx, "ctrl-tab");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(1))));
    key(cx, "shift-f6 ctrl-tab");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(3))));
    key(cx, "ctrl-k home down enter");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(3))));
}

#[gpui::test]
fn parts_cycle_in_both_directions_and_skip_a_hidden_sidebar(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    for (step, part) in [
        ("f6", context::SIDEBAR),
        ("f6", context::TRANSCRIPT),
        ("f6", context::COMPOSER),
        ("shift-f6", context::TRANSCRIPT),
        ("shift-f6", context::SIDEBAR),
        ("shift-f6", context::COMPOSER),
        ("ctrl-b f6", context::TRANSCRIPT),
        ("f6", context::COMPOSER),
        ("shift-f6", context::TRANSCRIPT),
        ("shift-f6", context::COMPOSER),
    ] {
        key(cx, step);
        focused(cx, part);
    }
    assert!(!app.visible(cx));
    key(cx, "ctrl-k");
    assert!(app.visible(cx));
    focused(cx, "Input");
    key(cx, "ctrl-b");
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn sidebar_becomes_an_overlay_below_860(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    for (width, visible) in [(860., true), (859., false)] {
        cx.simulate_resize(size(px(width), px(700.)));
        cx.run_until_parked();
        assert_eq!(app.visible(cx), visible);
    }
    key(cx, "ctrl-b");
    focused(cx, context::SIDEBAR);
    assert!(app.visible(cx));
    key(cx, "down enter");
    assert!(!app.visible(cx));
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(2))));
    focused(cx, context::COMPOSER);
    key(cx, "ctrl-k");
    focused(cx, "Input");
    key(cx, "escape");
    assert!(!app.visible(cx));
    focused(cx, context::COMPOSER);
    key(cx, "ctrl-k x");
    click(cx, 700., 300.);
    assert!(!app.visible(cx));
    focused(cx, context::COMPOSER);
    key(cx, "ctrl-b shift-f6");
    focused(cx, context::COMPOSER);
    key(cx, "ctrl-b ctrl-b");
    assert!(!app.visible(cx));
    key(cx, "f6");
    focused(cx, context::TRANSCRIPT);
}

#[gpui::test]
fn losing_focus_restores_the_composer(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, snapshot(2));
    key(cx, "ctrl-k");
    cx.update(|w, _| w.blur());
    cx.run_until_parked();
    focused(cx, context::COMPOSER);
    key(cx, "f6");
    click(cx, 400., 10.);
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn filters_follow_changes_and_ctrl_j_finds_asks_then_unseen(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(8));
    key(cx, "ctrl-k f i x");
    assert!(app.shown(cx).is_empty());
    let mut row = thread(5);
    row.title = "Fix it".into();
    row.unseen = true;
    app.push(ServerMsg::Thread(row), cx);
    assert_eq!(app.shown(cx), [ThreadId(5)]);
    let mut ask = thread(8);
    ask.state = State::Approval;
    app.push(ServerMsg::Thread(ask), cx);
    key(cx, "ctrl-j");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(8))));
    key(cx, "ctrl-j");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(5))));
    app.push(ServerMsg::Thread(thread(8)), cx);
    key(cx, "ctrl-j");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(5))));
}

#[gpui::test]
fn chooser_starts_on_current_project_and_searches_empty_projects(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(6));
    click(cx, 204., 20.);
    focused(cx, context::PICKER);
    key(cx, "enter");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(2))));
    focused(cx, context::COMPOSER);
    key(cx, "ctrl-shift-n e m p enter");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(3))));
    focused(cx, context::COMPOSER);
    app.push(ServerMsg::ProjectGone(ProjectId(3)), cx);
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(1))));
    key(cx, "ctrl-2 ctrl-k ctrl-n");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(1))));
}

#[gpui::test]
fn rename_selects_the_title_respects_escape_and_sends_once(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(8));
    key(cx, "ctrl-k f2");
    focused(cx, context::RENAME);
    app.shell.read_with(cx, |s, cx| {
        let Dialog::Rename { field, .. } = &s.layer.as_ref().unwrap().content else {
            panic!()
        };
        assert_eq!(field.read(cx).selected_value().as_ref(), "Issue number 1");
    });
    key(cx, "ctrl-n ctrl-3 ctrl-b ctrl-k ctrl-o f6 ctrl-/ escape");
    assert!(!app.dialog(cx));
    focused(cx, context::SIDEBAR);
    focused(cx, "Input");
    key(cx, "f2 backspace enter");
    assert!(!app.dialog(cx));
    key(cx, "f2 n e w enter enter");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::Rename {
            thread: ThreadId(1),
            title: "new".into()
        }
    );
    assert!(app.sent.is_empty());
    app.reply(id, Reply::Done, cx);
    assert!(!app.dialog(cx));
    focused(cx, "Input");
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn the_menu_of_a_field_is_over_its_dialog(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(2));
    key(cx, "ctrl-k f2");
    // On the title, which is selected.
    let field = cx.debug_bounds("new title").unwrap();
    let at = point(field.left() + px(30.), field.center().y);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    // Cut comes first.
    cx.simulate_click(at + point(px(20.), px(15.)), Modifiers::none());
    let cut = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(cut.as_deref(), Some("Issue number 1"));
    assert!(app.dialog(cx));
}

#[gpui::test]
fn a_click_in_a_dialog_leaves_the_threads_behind_it_alone(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(100));
    let bar = cx.debug_bounds("threads bar").unwrap();
    let at = point(bar.right() - px(6.), bar.top() + px(200.));
    let scrolled = |cx: &mut VisualTestContext| {
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        let threads = app.shell.read_with(cx, |s, _| s.threads.clone());
        threads.read_with(cx, |list, _| {
            list.scroll.0.borrow().base_handle.offset().y < px(0.)
        })
    };
    key(cx, "ctrl-,");
    assert!(!scrolled(cx) && app.dialog(cx));
    key(cx, "escape");
    assert!(scrolled(cx));
}

#[gpui::test]
fn keyboard_help_traps_focus_and_closes_to_the_transcript(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(8));
    key(cx, "shift-f6 ctrl-/");
    assert!(app.dialog(cx));
    key(cx, "tab tab ctrl-o ctrl-3 ctrl-n ctrl-. f6");
    assert!(app.dialog(cx));
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(1))));
    key(cx, "escape");
    focused(cx, context::TRANSCRIPT);
    click(cx, 214., 782.);
    assert!(app.dialog(cx));
}

#[gpui::test]
fn reconnect_preserves_the_open_thread_and_filter(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(8));
    key(cx, "ctrl-k z down enter");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(3))));
    app.store.update(cx, |s, cx| {
        s.receive(vec![Event::Down(Down::Lost("closed".into()))], cx)
    });
    cx.run_until_parked();
    app.shell
        .read_with(cx, |s, cx| assert!(s.banner(cx).is_some()));
    let (send, sent) = smol::channel::unbounded();
    app.store
        .update(cx, |s, cx| s.receive(vec![Event::Up { send }], cx));
    let (watch, call) = next_call(&sent);
    assert_eq!(call, Call::Watch);
    assert_eq!(
        next_call(&sent).1,
        Call::Open {
            thread: ThreadId(3)
        }
    );
    app.reply(watch, Reply::Shell(snapshot(12)), cx);
    app.shell
        .read_with(cx, |s, cx| assert!(s.banner(cx).is_none()));
    assert_eq!(app.shown(cx).len(), 6);
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(3))));
}

mod changes;
mod chords;
mod closed;
mod closing;
mod copying;
mod dragging;
mod families;
mod features;
mod finding;
mod grid;
mod layout;
mod links;
mod panel;
mod pictures;
mod prompts;
mod reader;
mod releases;
mod reload;
mod resume;
mod scribes;
mod shortcuts;
mod subagents;
mod terminal;
mod viewer;
mod worktrees;

#[gpui::test]
fn project_chooser_pages_and_filters_all_projects(cx: &mut TestAppContext) {
    let mut data = snapshot(1);
    data.projects
        .extend((4..=2000).map(|i| project(i, &format!("xyz{i:04}"))));
    let (app, cx) = setup(cx, data);
    key(
        cx,
        "ctrl-shift-n ctrl-n ctrl-k ctrl-b ctrl-2 ctrl-o ctrl-/ f2 f6",
    );
    focused(cx, context::PICKER);
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(1))));
    key(cx, "pageup pagedown enter");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(2))));
    key(cx, "ctrl-shift-n 2 0 0 0 enter");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(2000))));
    key(cx, "ctrl-shift-n up enter");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(1999))));
    key(cx, "ctrl-shift-n");
    click(cx, 400., 220.);
    assert!(!app.dialog(cx));
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn the_pointer_reaches_the_threads_of_a_narrow_window(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    cx.simulate_resize(size(px(800.), px(700.)));
    cx.run_until_parked();
    for (x, y, visible) in [
        (40., 18., true),
        (700., 300., false),
        (40., 18., true),
        (100., 220., false),
    ] {
        click(cx, x, y);
        assert_eq!(app.visible(cx), visible);
    }
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(2))));
}

#[gpui::test]
fn a_sidebar_that_opens_shows_where_the_keyboard_is(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, snapshot(5));
    for (width, keys) in [(1200., "ctrl-b ctrl-k"), (700., "ctrl-b"), (700., "ctrl-k")] {
        cx.simulate_resize(size(px(width), px(800.)));
        key(cx, keys);
        assert!(cx.debug_bounds("row ring").is_some(), "{width} {keys}");
        key(cx, "escape");
        assert!(cx.debug_bounds("row ring").is_none(), "{width} {keys}");
    }
}

#[gpui::test]
fn hiding_and_showing_a_sidebar_beside_the_pane_keeps_the_focus(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, snapshot(2));
    cx.simulate_resize(size(px(1280.), px(800.)));
    key(cx, "ctrl-1 ctrl-b ctrl-b");
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn a_click_on_a_button_leaves_the_focus_in_the_composer(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(2));
    cx.simulate_resize(size(px(1280.), px(800.)));
    key(cx, "ctrl-1");
    for (name, x, y) in [
        ("Add project", 48., 782.),
        ("Keys", 203., 782.),
        ("New thread", 214., 20.),
    ] {
        for close in [Some("escape"), None] {
            click(cx, x, y);
            assert!(app.dialog(cx), "{name}");
            match close {
                Some(keys) => key(cx, keys),
                None => click(cx, 1270., 790.),
            }
            assert!(!app.dialog(cx), "{name}");
            focused(cx, context::COMPOSER);
        }
    }
}

#[gpui::test]
fn the_list_of_keys_scrolls_as_far_as_it_goes(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    cx.simulate_resize(size(px(480.), px(600.)));
    key(cx, "ctrl-/");
    let offset = |cx: &VisualTestContext| {
        app.shell
            .read_with(cx, |s, _| match &s.layer.as_ref().unwrap().content {
                dialog::Dialog::Keys { scroll, .. } => (-scroll.offset().y, scroll.max_offset().y),
                _ => panic!(),
            })
    };
    let end = offset(cx).1;
    assert!(end > px(0.));
    for (keys, at) in [
        ("up", px(0.)),
        ("down", px(20.)),
        ("up", px(0.)),
        ("end", end),
        ("down", end),
        ("home", px(0.)),
    ] {
        key(cx, keys);
        assert_eq!(offset(cx).0, at, "{keys}");
    }
    key(cx, "pagedown");
    assert!(offset(cx).0 > px(20.));
}

#[gpui::test]
fn a_tiled_window_shows_the_whole_title_of_a_thread(cx: &mut TestAppContext) {
    let mut data = snapshot(1);
    data.threads[0].title = "Socket handshake with versions".into();
    data.projects[1].path = "/home/me/work/repos/client-tools/importer".into();
    let (f, cx) = setup(cx, data);
    assert_eq!(f.showing(cx), Some(Showing::Thread(ThreadId(1))));
    let mut at = |width| {
        cx.simulate_resize(size(px(width), px(713.)));
        cx.run_until_parked();
        let title = cx.debug_bounds("title").unwrap();
        (
            title.size.width,
            title.right() < cx.debug_bounds("path").unwrap().right(),
        )
    };
    let whole = at(1600.);
    assert_eq!(at(929.), whole);
}
