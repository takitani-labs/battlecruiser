use super::grid::place;
use super::panel::press;
use super::*;
use bc_proto::{ItemId, Release, Version};
use gpui::ClipboardItem;

fn releases() -> Vec<Release> {
    let Version(a, b, c) = Version::OURS;
    let older = match (a, b, c) {
        (_, _, 1..) => Version(a, b, c - 1),
        (_, 1.., _) => Version(a, b - 1, 0),
        _ => Version(a - 1, 0, 0),
    };
    vec![
        Release {
            version: Version(a, b + 2, 0),
            notes: "First".into(),
        },
        Release {
            version: Version(a, b + 1, 0),
            notes: "Second\n\n".repeat(60),
        },
        Release {
            version: Version::OURS,
            notes: "Here".into(),
        },
        Release {
            version: older,
            notes: "Before".into(),
        },
    ]
}

#[gpui::test]
fn the_newest_version_shows_unless_a_new_build_is_ready_or_reloading(cx: &mut TestAppContext) {
    let mut data = snapshot(1);
    let list = releases();
    data.releases = list[2..].to_vec();
    let (app, cx) = setup(cx, data);
    assert!(cx.debug_bounds("what's new").is_none());
    assert!(app.store.read_with(cx, |s, _| s.releases().is_empty()));
    app.push(ServerMsg::Releases(list.clone()), cx);
    app.store
        .read_with(cx, |s, _| assert_eq!(s.releases(), &list[..2]));
    let frames = FRAMES.get();
    app.push(ServerMsg::Releases(list.clone()), cx);
    assert_eq!(FRAMES.get(), frames);
    let label = format!("Version {}", list[0].version);
    assert!(place(cx, &label).is_some());
    for (newer, at) in [(true, Step::Rest), (false, Step::Saving)] {
        app.shell.update(cx, |s, cx| {
            s.reload.newer = newer;
            s.reload.at = at;
            cx.notify();
        });
        assert!(place(cx, "reload row").is_some());
        assert!(cx.debug_bounds("what's new").is_none());
    }
    app.shell.update(cx, |s, cx| {
        s.reload.at = Step::Rest;
        cx.notify();
    });
    assert!(place(cx, label).is_some());
    app.push(ServerMsg::Off([Feature::Releases].into()), cx);
    assert!(app.store.read_with(cx, |s, _| s.releases().is_empty()));
    assert!(cx.debug_bounds("what's new").is_none());
    app.push(ServerMsg::Off(Default::default()), cx);
    assert!(cx.debug_bounds("what's new").is_some());
}

#[gpui::test]
fn notes_scroll_in_a_small_window_and_the_commands_stay_in_sight(cx: &mut TestAppContext) {
    let mut data = snapshot(1);
    data.releases = releases();
    let version = data.releases[0].version;
    let previous = data.releases[1].version;
    let (app, cx) = setup(cx, data);
    focused(cx, context::COMPOSER);
    press(cx, "what's new");
    focused(cx, context::TRANSCRIPT);
    let view = app.shell.read_with(cx, |s, _| {
        let Dialog::Releases(notice) = &s.layer.as_ref().unwrap().content else {
            panic!()
        };
        notice.view.clone()
    });
    key(cx, "home ctrl-c");
    let text = cx.read_from_clipboard().unwrap().text().unwrap();
    assert!(text.starts_with(&format!("# {version}\n\nFirst\n\n# {previous}\n\nSecond")));
    assert!(!text.contains("Here") && !text.contains("Before"));
    let point = |i| view.read_with(cx, |v, _| v.place(ItemId(1), i));
    let (from, to) = (point(0), point(version.to_string().len()));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    key(cx, "ctrl-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        version.to_string()
    );

    app.push(ServerMsg::Releases(vec![]), cx);
    cx.simulate_resize(size(px(640.), px(400.)));
    let title = place(cx, format!("Battlecruiser {version}")).unwrap();
    let notes = cx.debug_bounds("release notes").unwrap();
    let commands = cx.debug_bounds("commands").unwrap();
    let github = cx.debug_bounds("all versions").unwrap();
    let copy = cx.debug_bounds("Copy commands").unwrap();
    for bounds in [title, notes, commands, github, copy] {
        assert!(
            bounds.left() >= px(0.)
                && bounds.right() <= px(640.)
                && bounds.top() >= px(0.)
                && bounds.bottom() <= px(400.),
            "{bounds:?}"
        );
    }
    assert!(title.bottom() <= notes.top() && notes.size.height > px(40.));
    assert!(notes.bottom() <= commands.top() && commands.bottom() <= copy.top());
    key(cx, "end");
    assert!(view.read_with(cx, |v, _| v.at().0 > 40));
    assert_eq!(cx.debug_bounds("commands"), Some(commands));
    key(cx, "tab enter");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://github.com/takitani-labs/battlecruiser/releases")
    );
    key(cx, "tab enter");
    let copied = cx.read_from_clipboard().unwrap().text().unwrap();
    assert!(copied.contains("install") && !copied.contains("Second"));
    key(cx, "tab");
    focused(cx, context::TRANSCRIPT);
    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    press(cx, "Copied");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), copied);
    key(cx, "escape");
    assert!(!app.dialog(cx));
    focused(cx, context::COMPOSER);

    cx.simulate_resize(size(px(1200.), px(780.)));
    app.push(ServerMsg::Releases(releases()), cx);
    press(cx, "what's new");
    assert!(cx.debug_bounds("Copy commands").is_some());
    app.push(ServerMsg::Off([Feature::Releases].into()), cx);
    assert!(!app.dialog(cx));
    focused(cx, context::COMPOSER);
}
