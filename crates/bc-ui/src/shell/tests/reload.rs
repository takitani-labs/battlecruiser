use super::grid::many;
use super::panel::{WIDE, press, resize};
use super::shortcuts::ONE;
use super::*;
use crate::builds::Builds;
use crate::panel::Tab;
use crate::shell::reload::{Step, is_there};
use crate::shell::view::View;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const RELOAD: &str = "ctrl-shift-r";

impl Fixture {
    fn comes_from(&self, exe: &Path, cx: &mut VisualTestContext) {
        // What happens to files comes from outside.
        cx.executor().allow_parking();
        let builds = Builds::new(exe.into());
        cx.update(|w, cx| self.shell.update(cx, |s, cx| s.watch_builds(builds, w, cx)));
        cx.run_until_parked();
    }

    /// Whatever tells that somebody did something.
    fn something_happens(&self, cx: &mut VisualTestContext) {
        self.push(ServerMsg::Thread(thread(2)), cx);
    }

    fn rests(&self, cx: &VisualTestContext) -> bool {
        self.shell
            .read_with(cx, |s, _| matches!(s.reload.at, Step::Rest))
    }

    fn go_on(&self, at: &Path, cx: &mut VisualTestContext) {
        let (view, at) = (View::read(at), at.to_owned());
        cx.update(|w, cx| self.shell.update(cx, |s, cx| s.go_on(view, at, w, cx)));
        cx.run_until_parked();
    }
}

/// Another process does it, on a clock of its own.
fn wait(cx: &mut VisualTestContext, done: impl Fn(&mut VisualTestContext) -> bool) {
    let late = Instant::now() + Duration::from_secs(20);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < late, "it never came");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn shows(cx: &mut VisualTestContext, name: &'static str) -> bool {
    cx.debug_bounds(name).is_some()
}

/// The next look is a second later at most.
fn row_comes(cx: &mut VisualTestContext, comes: bool) {
    wait(cx, |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        shows(cx, "reload row") == comes
    });
}

/// A build puts another file there. It writes into none that may run.
fn build(exe: &Path) {
    let next = exe.with_file_name("next");
    fs::write(&next, "22").unwrap();
    fs::rename(next, exe).unwrap();
}

#[gpui::test]
#[cfg_attr(windows, ignore = "the system locks the file of a program that runs")]
fn another_build_shows_its_button_for_as_long_as_it_lies_there(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("battlecruiser");
    fs::write(&exe, "1").unwrap();
    let (app, cx) = setup(cx, snapshot(5));
    app.comes_from(&exe, cx);
    assert!(!shows(cx, "reload row"));
    // Nobody touches the window, and no thread says anything.
    for _ in 0..3 {
        build(&exe);
        row_comes(cx, true);
        fs::remove_file(&exe).unwrap();
        row_comes(cx, false);
    }
}

#[gpui::test]
fn somebody_who_comes_back_to_the_window_sees_the_button(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("release");
    let exe = folder.join("battlecruiser");
    fs::create_dir(&folder).unwrap();
    fs::write(&exe, "1").unwrap();
    let (app, cx) = setup(cx, snapshot(5));
    app.comes_from(&exe, cx);
    // Another folder, which nobody watches.
    fs::rename(&folder, dir.path().join("old")).unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(&exe, "22").unwrap();
    cx.deactivate_window();
    cx.update(|w, _| w.activate_window());
    row_comes(cx, true);
}

/// A window that runs this.
fn says(script: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("battlecruiser");
    fs::write(&exe, format!("#!/bin/sh\n{script}\n")).unwrap();
    #[cfg(unix)]
    fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    (dir, exe)
}

#[gpui::test]
#[cfg_attr(windows, ignore = "the system locks the file of a program that runs")]
fn this_window_goes_when_the_other_one_is_there(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    // It says what is asked of it.
    let (_dir, exe) = says("echo; sleep 30");
    app.comes_from(&exe, cx);
    hold(cx, keys::pressed(RELOAD));
    wait(cx, |cx| cx.windows().is_empty());
}

#[gpui::test]
#[cfg_attr(windows, ignore = "the system locks the file of a program that runs")]
fn this_window_stays_when_the_other_one_does_not_open(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    let ended = "ended (exit status: 1)";
    let (_dir, useless) = says("echo It is older.; exit 1");
    for (exe, says) in [
        (useless.to_str().unwrap(), "It is older."),
        ("/usr/bin/false", ended),
        ("/no/such/program", "/no/such/program: No such file"),
        ("/usr/bin/false", ended),
    ] {
        app.comes_from(Path::new(exe), cx);
        key(cx, RELOAD);
        let shell = app.shell.clone();
        wait(cx, |cx| {
            shell.read_with(
                cx,
                |s, _| matches!(&s.reload.at, Step::Failed(why) if why.contains(says)),
            )
        });
        assert!(app.shell.read_with(cx, |s, cx| s.banner(cx).is_some()));
    }
    // What works still does.
    key(cx, "ctrl-2");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(2))));
}

#[gpui::test]
fn a_window_that_can_show_nothing_leaves_the_one_before_it_there(cx: &mut TestAppContext) {
    let store = cx.new(|_| Store::fake_connecting().0);
    let mut shows = |down| {
        store.update(cx, |s, cx| {
            s.receive(vec![Event::Down(down)], cx);
            is_there(s)
        })
    };
    let lost = Down::Lost(String::new());
    assert_eq!(shows(lost), None);
    let why = "another build wrote it".to_owned();
    let unreachable = Down::Unreachable {
        why: why.clone(),
        log: None,
    };
    assert_eq!(shows(unreachable), Some(Err(why)));
    assert!(matches!(shows(Down::OldWindow), Some(Err(_))));
    // Somebody has to answer it.
    let asks = Down::OtherVersion {
        running: 0,
        backup: Some("/data/state.v2.bak".into()),
    };
    assert_eq!(shows(asks), Some(Ok(())));
}

#[gpui::test]
#[cfg_attr(windows, ignore = "the system locks the file of a program that runs")]
fn the_button_is_beside_the_threads_and_where_the_window_is_too_old(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("battlecruiser");
    fs::write(&exe, "1").unwrap();
    let (app, cx) = setup(cx, snapshot(5));
    app.comes_from(&exe, cx);
    build(&exe);
    row_comes(cx, true);
    let failed = |app: &Fixture, cx: &mut VisualTestContext| {
        let shell = app.shell.clone();
        wait(cx, |cx| {
            shell.read_with(cx, |s, _| matches!(s.reload.at, Step::Failed(_)))
        });
        shell.update(cx, |s, _| s.reload.at = Step::Rest);
    };
    // Nobody may run it.
    press(cx, "reload");
    failed(&app, cx);

    fs::remove_file(&exe).unwrap();
    row_comes(cx, false);
    let old = vec![Event::Down(Down::OldWindow)];
    app.store.update(cx, |s, cx| s.receive(old, cx));
    cx.run_until_parked();
    press(cx, "reload");
    failed(&app, cx);
}

#[gpui::test]
fn the_other_window_opens_when_what_was_typed_is_saved(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    app.comes_from(Path::new("/usr/bin/false"), cx);
    let draft = |app: &Fixture| loop {
        if let (id, Call::SaveDraft { .. }) = next_call(&app.sent) {
            break id;
        }
    };
    app.opened(ThreadId(1), Default::default(), cx);
    key(cx, "h i");
    key(cx, RELOAD);
    let at = |app: &Fixture, cx: &VisualTestContext| {
        app.shell
            .read_with(cx, |s, _| matches!(s.reload.at, Step::Saving))
    };
    assert!(at(&app, cx));
    // Nobody answers, and it says so in the composer.
    let late = draft(&app);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(app.rests(cx));
    let why = |cx: &VisualTestContext| app.shell.read_with(cx, |s, cx| s.pane.read(cx).refusal(cx));
    assert!(why(cx).is_some());
    app.reply(late, Reply::Done, cx);
    assert_eq!(why(cx), None);
    assert_eq!(cx.windows().len(), 1);

    key(cx, "space");
    key(cx, RELOAD);
    assert!(at(&app, cx));
    let id = draft(&app);
    app.reply(id, Reply::Done, cx);
    wait(cx, |cx| !at(&app, cx));
    assert!(!app.rests(cx));
}

#[gpui::test]
fn the_next_window_shows_what_this_one_did(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("view");
    let settle = |cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    };
    let first = {
        let (app, cx) = setup(cx, snapshot(2000));
        resize(cx, WIDE);
        app.go_on(&at, cx);
        assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(1))));
        key(cx, "f6 end enter");
        assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(2000))));
        key(cx, "ctrl-b ctrl-shift-d");
        app.shell.update(cx, |s, _| s.panel.width = px(601.));
        settle(cx);
        app.shell
            .read_with(cx, |s, _| (s.panel.tab().unwrap(), s.hidden))
    };
    assert_eq!(first, (Tab::Changes, true));
    let kept = fs::read_to_string(&at).unwrap();

    // As in the real one, the daemon answers after the window opened.
    let store = cx.new(|_| Store::fake_connecting().0);
    let (shell, cx) = mount(cx, store.clone());
    resize(cx, WIDE);
    let (view, path) = (View::read(&at), at.clone());
    cx.update(|w, cx| shell.update(cx, |s, cx| s.go_on(view, path, w, cx)));
    settle(cx);
    assert_eq!(fs::read_to_string(&at).unwrap(), kept);
    let (send, sent) = smol::channel::unbounded();
    store.update(cx, |s, cx| s.receive(vec![Event::Up { send }], cx));
    let (id, _) = next_call(&sent);
    store.update(cx, |s, cx| {
        s.reply(id, Ok(Reply::Shell(snapshot(2000))), cx)
    });
    settle(cx);
    shell.read_with(cx, |s, cx| {
        let showing = s.pane.read(cx).showing();
        assert_eq!(showing, Some(Showing::Thread(ThreadId(2000))));
        assert_eq!((s.panel.tab().unwrap(), s.hidden), first);
        assert!(s.panel.made().is_some());
        assert_eq!(s.panel.width, px(601.));
    });
    focused(cx, context::COMPOSER);
    assert_eq!(fs::read_to_string(&at).unwrap(), kept);
    // Its row is in sight.
    key(cx, "ctrl-b");
    let threads = shell.read_with(cx, |s, _| s.threads.clone());
    let scroll = threads.read_with(cx, |t, _| t.scroll.0.borrow().base_handle.offset().y);
    assert!(scroll < px(-90_000.), "{scroll}");
}

#[gpui::test]
fn the_next_window_lies_where_this_one_did_as_long_as_that_is_on_the_screen(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("view");
    let opens = |place: &str| {
        fs::write(&at, format!(r#"{{"size":[800,600]{place}}}"#)).unwrap();
        let bounds = cx.update(|cx| View::read(&at).bounds(cx)).unwrap();
        bounds.get_bounds()
    };
    let centered = opens("");
    assert_eq!(centered.size, size(px(800.), px(600.)));
    let place = point(px(30.), px(40.));
    let there = gpui::Bounds::new(place, centered.size);
    assert_eq!(opens(r#","place":[30,40]"#), there);
    assert_eq!(opens(r#","place":[30000,40]"#), centered);
}

#[gpui::test]
fn the_next_window_has_all_pictures_in_their_tab_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("view");
    for first in [true, false] {
        let (app, cx) = setup(cx, snapshot(3));
        resize(cx, WIDE);
        app.go_on(&at, cx);
        if first {
            key(cx, "ctrl-shift-g");
        }
        assert_eq!(app.tab(cx), Some(Tab::Pictures));
        app.opened(ONE, many(6, 5), cx);
        let (top, end) = app.scrolled(cx);
        assert!(top == end && end > px(0.));
        assert_eq!(app.tiles(cx).read_with(cx, |g, _| g.count()), (30, 30));
        assert!(!app.serve(cx).is_empty());
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn what_is_gone_or_cannot_be_read_shows_the_first_thread(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("view");
    for (text, shown) in [
        ("", Showing::Thread(ThreadId(1))),
        ("{\"panel\":", Showing::Thread(ThreadId(1))),
        ("{\"thread\":99}", Showing::Thread(ThreadId(1))),
        ("{\"project\":99}", Showing::Thread(ThreadId(1))),
        ("{\"thread\":3,\"other\":1}", Showing::Thread(ThreadId(3))),
        ("{\"project\":3}", Showing::New(ProjectId(3))),
        (
            "{\"panel\":\"none\",\"size\":[1,2]}",
            Showing::Thread(ThreadId(1)),
        ),
    ] {
        fs::write(&at, text).unwrap();
        let (app, cx) = setup(cx, snapshot(5));
        app.go_on(&at, cx);
        assert_eq!(app.showing(cx), Some(shown), "{text}");
        assert_eq!(app.shell.read_with(cx, |s, _| s.panel.tab()), None);
    }
}

#[gpui::test]
fn a_new_thread_comes_back_where_there_is_none_yet(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("view");
    fs::write(&at, "{\"project\":2}").unwrap();
    let (app, cx) = setup(cx, snapshot(0));
    app.go_on(&at, cx);
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(2))));
}

#[gpui::test]
fn a_window_that_nobody_uses_writes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("view");
    let (app, cx) = setup(cx, snapshot(5));
    app.go_on(&at, cx);
    let settle = |cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    };
    settle(cx);
    fs::remove_file(&at).unwrap();
    app.something_happens(cx);
    settle(cx);
    assert!(!at.exists());
    key(cx, "ctrl-2");
    // The next one that asks gets the last of them.
    key(cx, "ctrl-3");
    settle(cx);
    let text = fs::read_to_string(&at).unwrap();
    assert!(text.contains("\"thread\":3"), "{text}");
}
