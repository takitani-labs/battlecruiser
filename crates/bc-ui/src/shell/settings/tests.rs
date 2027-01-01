use super::*;
use crate::shell::tests::{Fixture, focused, hold, key, setup, snapshot};
use crate::shell::view::View;
use bc_proto::{
    AgentHint, CallError, ErrorCode, Model, ServerMsg, Shell as Snapshot, Skill, SkillSetup,
};
use gpui::{Bounds, KeyUpEvent, Modifiers, Pixels, TestAppContext, VisualTestContext, size};
use gpui_component::theme::ThemeMode;
use std::path::Path;
use std::sync::Weak;

#[test]
fn machine_links_suggestions_and_releases_keep_their_groups() {
    let group = |feature| {
        let at = Feature::ALL.iter().position(|f| *f == feature).unwrap();
        FEATURE_GROUPS
            .iter()
            .find(|(_, range)| range.contains(&at))
            .unwrap()
            .0
    };
    assert_eq!(group(Feature::Machines), "Workflow and tools");
    assert_eq!(group(Feature::Links), "Workflow and tools");
    assert_eq!(group(Feature::AutoName), "Threads and suggestions");
    assert_eq!(group(Feature::NextPrompt), "Threads and suggestions");
    assert_eq!(group(Feature::Releases), "Updates");
}

fn first(bare: bool) -> Snapshot {
    let mut data = snapshot(0);
    data.projects.truncate(usize::from(!bare));
    data.search = None;
    data.accounts[0].used = None;
    data
}

fn choose(app: &Fixture, cx: &mut VisualTestContext) {
    focused(cx, context::ACCOUNTS);
    let (id, call) = app.call();
    assert_eq!(call, Call::LookForAccounts);
    app.reply(id, Reply::Done, cx);
    key(cx, "enter");
    let stroke = keys::pressed("ctrl-enter");
    hold(cx, stroke.clone());
    let (id, call) = app.call();
    assert!(matches!(call, Call::Choose { .. }));
    app.push(ServerMsg::Account(snapshot(0).accounts.remove(0)), cx);
    app.push(ServerMsg::Search(false), cx);
    app.reply(id, Reply::Done, cx);
    focused(cx, context::CHOOSE_LAYOUT);
    hold(cx, stroke.clone());
    cx.simulate_event(KeyUpEvent { keystroke: stroke });
    focused(cx, context::CHOOSE_LAYOUT);
    assert!(cx.debug_bounds("section Accounts").is_none());
    assert!(cx.debug_bounds("Group by project false").is_some());
    assert!(cx.debug_bounds("Tabs false").is_some());
}

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn click(cx: &mut VisualTestContext, name: &'static str) {
    let at = bounds(cx, name).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn agent_hint_can_be_edited_disabled_and_restored(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    key(cx, "ctrl-,");
    assert_eq!(app.call().1, Call::LookForAccounts);
    click(cx, "section Agents");
    let (id, call) = app.call();
    assert_eq!(call, Call::AgentHint);
    app.reply(id, Reply::AgentHint(AgentHint::default()), cx);
    bounds(cx, "agent hint true");
    bounds(cx, "save agent hint false");
    click(cx, "agent hint text");
    focused(cx, "Input");
    key(cx, "ctrl-a");
    let mut hint = AgentHint {
        enabled: true,
        text: "Ask first.\nThen use the CLI.".into(),
    };
    cx.simulate_input(&hint.text);
    cx.run_until_parked();
    let save = |hint: &AgentHint, cx: &mut VisualTestContext| {
        click(cx, "save agent hint true");
        let (id, call) = app.call();
        assert_eq!(call, Call::SetAgentHint(hint.clone()));
        app.reply(id, Reply::AgentHint(hint.clone()), cx);
        bounds(cx, "save agent hint false");
    };
    save(&hint, cx);
    click(cx, "agent hint true");
    hint.enabled = false;
    save(&hint, cx);
    click(cx, "restore agent hint");
    bounds(cx, "agent hint false");
    click(cx, "agent hint false");
    save(&AgentHint::default(), cx);
    app.push(ServerMsg::Off([Feature::Agents].into()), cx);
    focused(cx, context::FEATURES);
    assert!(cx.debug_bounds("section Agents").is_none());
}

#[gpui::test]
fn a_skill_is_switched_on_and_gets_a_line_up_of_other_models(cx: &mut TestAppContext) {
    let mut data = snapshot(1);
    data.skills = vec![Skill::Yamato.usual()];
    let model = |id: &str, name: &str, efforts: &[&str]| Model {
        id: id.into(),
        name: name.into(),
        efforts: efforts.iter().map(|e| (*e).into()).collect(),
        efforts_later: false,
        effort: None,
        ultracode: false,
    };
    data.accounts[0].engine = "kimi".into();
    data.accounts[0].models = vec![
        model("k3", "Kimi K3", &["low", "high", "max"]),
        model("fast", "Kimi fast", &[]),
    ];
    let account = data.accounts[0].id;
    let (app, cx) = setup(cx, data);
    cx.simulate_resize(size(px(1200.), px(1400.)));
    key(cx, "ctrl-,");
    assert_eq!(app.call().1, Call::LookForAccounts);
    click(cx, "section Skills");
    let saved = |cx: &mut VisualTestContext| -> SkillSetup {
        let (id, call) = app.call();
        let Call::SetSkill(setup) = call else {
            panic!("expected a skill, got {call:?}");
        };
        app.push(ServerMsg::Skills(vec![setup.clone()]), cx);
        app.reply(id, Reply::Done, cx);
        setup
    };
    click(cx, "skill Yamato false");
    assert!(saved(cx).on);
    bounds(cx, "skill Yamato true");
    click(cx, "In every new thread false");
    assert!(saved(cx).always);

    click(cx, "add line-up");
    let setup = saved(cx);
    assert_eq!((setup.lineups.len(), setup.lineups[1].id), (2, 2));
    assert_eq!(setup.lineups[0].seats, setup.lineups[1].seats);
    // Typing replaces the name that stands there.
    cx.run_until_parked();
    cx.simulate_input("Standard");
    key(cx, "enter");
    assert!(app.sent.is_empty(), "two cannot have one name");
    key(cx, "ctrl-a");
    cx.simulate_input("Night shift");
    key(cx, "enter");
    assert_eq!(saved(cx).lineups[1].name, "Night shift");
    bounds(cx, "line-up Night shift true");

    // The one who plans gets the best of the model, the one who writes the code a step less.
    bounds(
        cx,
        "No account in use has gpt-6.3-astra. Choose another model.",
    );
    click(cx, "spec Model");
    cx.simulate_input("k3");
    key(cx, "enter");
    let seat = |setup: &SkillSetup, stage: &str| setup.lineups[1].seats.get(stage).cloned();
    let spec = seat(&saved(cx), "spec").unwrap();
    assert_eq!((&*spec.engine, spec.model.as_deref()), ("kimi", Some("k3")));
    assert_eq!((spec.effort.as_deref(), spec.account), (Some("max"), None));
    click(cx, "exec Model");
    cx.simulate_input("k3");
    key(cx, "enter");
    let exec = seat(&saved(cx), "exec").unwrap();
    assert_eq!(exec.effort.as_deref(), Some("high"));
    click(cx, "exec Account");
    key(cx, "down");
    key(cx, "enter");
    assert_eq!(seat(&saved(cx), "exec").unwrap().account, Some(account));

    click(cx, "final Model");
    cx.simulate_input("k3");
    key(cx, "enter");
    saved(cx);
    bounds(cx, "This model would review its own code.");
    click(cx, "final Model");
    cx.simulate_input("nobody");
    key(cx, "enter");
    let setup = saved(cx);
    assert_eq!(seat(&setup, "final"), None);
    let other = setup.lineups[0].clone();
    assert_eq!(other, Skill::Yamato.usual().lineups[0]);

    click(cx, "first line-up");
    let setup = saved(cx);
    let order: Vec<_> = setup.lineups.iter().map(|l| l.id).collect();
    assert_eq!(order, [2, 1]);
    click(cx, "delete line-up");
    let (id, call) = app.call();
    assert!(matches!(call, Call::SetSkill(setup) if setup.lineups == [other]));
    let error = CallError {
        code: ErrorCode::Internal,
        message: "The disk is full".into(),
    };
    app.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
    cx.run_until_parked();
    bounds(cx, "The disk is full");
}

#[gpui::test]
fn escape_leaves_the_list_and_the_name_before_it_leaves_the_settings(cx: &mut TestAppContext) {
    let mut data = snapshot(1);
    data.skills = vec![Skill::Yamato.usual()];
    let (app, cx) = setup(cx, data);
    key(cx, "ctrl-,");
    assert_eq!(app.call().1, Call::LookForAccounts);
    click(cx, "section Skills");
    click(cx, "rename line-up");
    bounds(cx, "line-up name");
    key(cx, "escape");
    assert!(cx.debug_bounds("line-up name").is_none());
    click(cx, "review Model");
    assert!(cx.debug_bounds("exec Model").is_none());
    key(cx, "escape");
    bounds(cx, "exec Model");
    assert!(app.sent.is_empty());
    key(cx, "escape");
    assert!(cx.debug_bounds("skills").is_none());
}

#[gpui::test]
fn layout_follows_accounts_and_returns_to_an_existing_project(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, first(false));
    choose(&app, cx);
    key(cx, "enter down space");
    bounds(cx, "Group by project true");
    bounds(cx, "Tabs true");
    click(cx, "Group by project dark preview");
    bounds(cx, "Group by project false");
    click(cx, "continue layout");
    assert!(app.shell.read_with(cx, |s, _| s.layer.is_none()));
    key(cx, "ctrl-n");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(1))));
    focused(cx, context::COMPOSER);
    bounds(cx, "thread tabs");
    assert!(cx.debug_bounds("settings dialog").is_none());
    key(cx, "ctrl-, ctrl-enter");
    assert_eq!(app.call().1, Call::LookForAccounts);
    let (id, call) = app.call();
    assert!(matches!(call, Call::Choose { .. }));
    app.reply(id, Reply::Done, cx);
    focused(cx, context::COMPOSER);
    assert!(cx.debug_bounds("settings dialog").is_none());
}

#[gpui::test]
fn escape_returns_to_an_existing_project(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, first(false));
    choose(&app, cx);
    key(cx, "escape");
    assert!(app.shell.read_with(cx, |s, _| s.layer.is_none()));
    key(cx, "ctrl-n");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(1))));
}

#[gpui::test]
fn escape_keeps_the_layout_and_goes_on_to_add_a_project(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, first(true));
    choose(&app, cx);
    key(cx, "space end enter escape");
    focused(cx, context::ADD_PROJECT);
    assert!(matches!(app.call().1, Call::ListFolder { .. }));
    key(cx, "escape ctrl-, ctrl-, ctrl-,");
    bounds(cx, "Group by project true");
    bounds(cx, "Tabs true");
    assert!(cx.debug_bounds("continue layout").is_none());
}

fn load(app: &Fixture, path: &Path, cx: &mut VisualTestContext) {
    cx.update(|w, cx| {
        app.shell.update(cx, |s, cx| {
            s.go_on(View::read(path), path.to_owned(), w, cx)
        })
    });
    cx.run_until_parked();
}

#[gpui::test]
fn layout_starts_at_the_fonts_after_scrolling_features(cx: &mut TestAppContext) {
    let (_app, cx) = setup(cx, snapshot(2));
    for width in [900., 640.] {
        cx.simulate_resize(size(px(width), px(500.)));
        key(cx, "ctrl-, ctrl-, end ctrl-,");
        let layout = bounds(cx, "layout");
        let font = bounds(cx, "Text font Inter");
        assert!(font.top() >= layout.top() && font.bottom() <= layout.bottom());
        key(cx, "down");
        let tabs = bounds(cx, "Tabs false");
        assert!(tabs.top() >= layout.top() && tabs.top() < layout.bottom());
        key(cx, "escape");
    }
}

#[gpui::test]
fn an_unknown_theme_keeps_the_saved_thread_and_layout(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view");
    std::fs::write(
        &path,
        r#"{"thread":2,"layout":{"tabs":true},"theme":"future"}"#,
    )
    .unwrap();
    let (app, cx) = setup(cx, snapshot(2));
    load(&app, &path, cx);
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(2))));
    bounds(cx, "thread tabs");
    cx.read(|cx| assert_eq!(cx.palette().scheme, Scheme::System));
}

#[gpui::test]
fn a_fixed_theme_survives_desktop_changes_and_system_uses_the_latest_one(cx: &mut TestAppContext) {
    let (_app, cx) = setup(cx, snapshot(2));
    key(cx, "ctrl-,");
    click(cx, "section Themes");
    focused(cx, context::THEMES);
    bounds(cx, "selected theme System");
    key(cx, "down right");
    bounds(cx, "selected theme System");
    key(cx, "enter");
    bounds(cx, "selected theme Monokai");
    let display = cx.read(|cx| cx.palette().display);
    cx.update(|w, cx| {
        crate::theme::apply(ThemeMode::Light, cx);
        w.refresh();
    });
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(cx.palette().display, display);
        assert!(Theme::global(cx).mode.is_dark());
    });
    key(cx, "up left space");
    bounds(cx, "selected theme System");
    cx.read(|cx| assert!(!Theme::global(cx).mode.is_dark()));
    click(cx, "theme Dark");
    cx.read(|cx| assert!(Theme::global(cx).mode.is_dark()));
    click(cx, "theme Light");
    cx.update(|w, cx| {
        crate::theme::apply(ThemeMode::Dark, cx);
        w.refresh();
    });
    cx.run_until_parked();
    cx.read(|cx| assert!(!Theme::global(cx).mode.is_dark()));
    key(cx, "home enter");
    cx.read(|cx| assert!(Theme::global(cx).mode.is_dark()));
}

#[gpui::test]
fn the_theme_is_saved_at_once_and_focus_returns_to_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view");
    {
        let (app, cx) = setup(cx, snapshot(2));
        load(&app, &path, cx);
        key(cx, "ctrl-, ctrl-, ctrl-, ctrl-,");
        click(cx, "theme Dracula");
        cx.update(|window, _| window.remove_window());
    }
    let (app, cx) = setup(cx, snapshot(2));
    cx.update(|w, cx| Scheme::System.select(w, cx));
    load(&app, &path, cx);
    cx.read(|cx| assert_eq!(cx.palette().scheme, Scheme::Dracula));
    cx.simulate_resize(size(px(640.), px(400.)));
    key(cx, "ctrl-, ctrl-, ctrl-, ctrl-,");
    bounds(cx, "selected theme Dracula");
    key(cx, "right enter");
    bounds(cx, "selected theme Monokai");
    key(cx, "end space");
    let list = bounds(cx, "themes");
    let system = bounds(cx, "theme System");
    let nord = bounds(cx, "theme Nord");
    assert!(
        system.top() >= list.top()
            && nord.bottom() <= list.bottom()
            && nord.right() <= list.right(),
        "{system:?} {nord:?} in {list:?}"
    );
    bounds(cx, "selected theme Nord");
    key(cx, "home enter");
    bounds(cx, "selected theme System");
}

#[gpui::test]
fn opening_at_login_is_what_the_file_of_the_desktop_says(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let login = Login::at(dir.path(), Path::new("/usr/bin/battlecruiser"));
    let (app, cx) = setup(cx, snapshot(1));
    key(cx, "ctrl-, ctrl-, ctrl-,");
    assert!(cx.debug_bounds("at login Off true").is_none());
    key(cx, "escape");
    app.shell.update(cx, |s, _| s.login = Some(login.clone()));
    key(cx, "ctrl-, ctrl-, ctrl-,");
    bounds(cx, "at login Off true");
    click(cx, "at login On false");
    bounds(cx, "at login On true");
    assert!(login.is_on());
    key(cx, "escape");
    login.set(false).unwrap();
    key(cx, "ctrl-, ctrl-, ctrl-,");
    click(cx, "at login On false");
    click(cx, "at login Off false");
    assert!(!login.is_on());
    // A folder that nobody can make.
    std::fs::remove_dir_all(dir.path().join("autostart")).unwrap();
    std::fs::write(dir.path().join("autostart"), "").unwrap();
    click(cx, "at login On false");
    bounds(cx, "at login Off true");
}

#[gpui::test]
fn both_layout_switches_survive_closing_the_window_immediately(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view");
    {
        let (app, cx) = setup(cx, snapshot(2));
        load(&app, &path, cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        key(cx, "ctrl-, ctrl-, ctrl-, enter down space");
        cx.update(|window, _| window.remove_window());
    }
    let (app, cx) = setup(cx, snapshot(2));
    load(&app, &path, cx);
    key(cx, "ctrl-, ctrl-, ctrl-,");
    bounds(cx, "Group by project true");
    bounds(cx, "Tabs true");
}

#[gpui::test]
fn closing_during_the_choice_keeps_the_view_and_skips_the_step_next_time(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view");
    {
        let (app, cx) = setup(cx, first(true));
        load(&app, &path, cx);
        choose(&app, cx);
        key(cx, "enter down space");
        focused(cx, context::CHOOSE_LAYOUT);
        cx.update(|window, _| window.remove_window());
    }
    let mut data = snapshot(0);
    data.projects.clear();
    data.search = Some(false);
    let (app, cx) = setup(cx, data);
    load(&app, &path, cx);
    focused(cx, context::ADD_PROJECT);
    key(cx, "escape ctrl-, ctrl-, ctrl-,");
    bounds(cx, "Group by project true");
    bounds(cx, "Tabs true");
    assert!(cx.debug_bounds("continue layout").is_none());
}

fn pictures(app: &Fixture, cx: &VisualTestContext, dark: bool) -> [Weak<RenderImage>; 2] {
    app.shell.read_with(cx, |s, cx| {
        let Dialog::Settings(settings, _) = &s.layer.as_ref().unwrap().content else {
            panic!()
        };
        let examples = settings.read(cx).examples.as_ref().unwrap();
        assert_eq!(examples.dark, dark);
        examples.pictures.each_ref().map(|image| {
            let image = image.as_ref().unwrap();
            let size = image.size(0);
            assert_eq!((size.width.0, size.height.0), (1120, 352));
            let pixel = &image.as_bytes(0).unwrap()[..3];
            assert_eq!(pixel.iter().all(|&channel| channel < 128), dark);
            Arc::downgrade(image)
        })
    })
}

#[gpui::test]
fn only_the_visible_look_and_section_keep_the_pictures(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, first(true));
    choose(&app, cx);
    let dark = pictures(&app, cx, true);
    cx.update(|w, cx| {
        crate::theme::apply(ThemeMode::Light, cx);
        w.refresh();
    });
    cx.run_until_parked();
    let light = pictures(&app, cx, false);
    assert!(dark.iter().all(|p| p.upgrade().is_none()));
    click(cx, "Tabs light preview");
    bounds(cx, "Tabs true");
    key(cx, "ctrl-enter");
    assert!(light.iter().all(|p| p.upgrade().is_none()));
    key(cx, "escape ctrl-, ctrl-, ctrl-,");
    let again = pictures(&app, cx, false);
    click(cx, "section Features");
    assert!(again.iter().all(|p| p.upgrade().is_none()));
    key(cx, "ctrl-,");
    let last = pictures(&app, cx, false);
    key(cx, "escape");
    assert!(last.iter().all(|p| p.upgrade().is_none()));
}

#[gpui::test]
fn the_rows_fit_or_scroll_above_continue(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, first(true));
    cx.simulate_resize(size(px(1078.), px(697.)));
    choose(&app, cx);
    let list = bounds(cx, "layout");
    for name in ["Group by project dark preview", "Tabs dark preview"] {
        let picture = bounds(cx, name);
        assert_eq!(picture.size, size(px(560.), px(176.)));
        assert!(picture.top() >= list.top() && picture.bottom() <= list.bottom());
    }
    assert!(bounds(cx, "continue layout").bottom() <= px(697.));
    cx.simulate_resize(size(px(640.), px(400.)));
    cx.run_until_parked();
    let list = bounds(cx, "layout");
    let button = bounds(cx, "continue layout");
    assert!(
        button.top() >= list.bottom() && button.bottom() <= px(400.) && button.right() <= px(640.)
    );
    assert!(bounds(cx, "layout Tabs").bottom() > list.bottom());
    for (keys, name) in [
        ("end", "Tabs dark preview"),
        ("home", "Group by project dark preview"),
    ] {
        key(cx, keys);
        let picture = bounds(cx, name);
        assert!(
            picture.top() >= list.top() && picture.bottom() <= list.bottom(),
            "{picture:?} {list:?}"
        );
        assert!(picture.size.width < px(560.));
        assert!((picture.size.width * (176. / 560.) - picture.size.height).abs() < px(1.));
        assert_eq!(bounds(cx, "continue layout"), button);
    }
    click(cx, "continue layout");
    focused(cx, context::ADD_PROJECT);
}

#[gpui::test]
fn ctrl_tab_moves_between_settings_sections_without_leaving_capture_or_first_run(
    cx: &mut TestAppContext,
) {
    let section = |app: &Fixture, cx: &VisualTestContext| {
        app.shell.read_with(cx, |s, cx| {
            let Dialog::Settings(settings, _) = &s.layer.as_ref().unwrap().content else {
                panic!("settings dialog not open")
            };
            settings.read(cx).section
        })
    };

    // During first-run setup there is no tab bar, so Ctrl+Tab stays put.
    let (app, cx) = setup(cx, first(false));
    key(cx, "ctrl-tab ctrl-shift-tab");
    assert_eq!(section(&app, cx), Section::Accounts);
    choose(&app, cx);
    assert_eq!(section(&app, cx), Section::Layout);
    key(cx, "ctrl-tab ctrl-shift-tab");
    assert_eq!(section(&app, cx), Section::Layout);

    // Normal Settings cycles forward and backward across visible sections and wraps around.
    let mut data = snapshot(1);
    data.off.insert(Feature::Dictation);
    let (app, cx) = setup(cx, data);
    key(cx, "ctrl-,");
    let expected = [
        Section::Accounts,
        Section::Features,
        Section::Layout,
        Section::Themes,
        Section::Worktrees,
        Section::Translation,
        Section::Agents,
        Section::Skills,
        Section::Links,
        Section::Shortcuts,
    ];
    for &want in &expected {
        assert_eq!(section(&app, cx), want);
        key(cx, "ctrl-tab");
    }
    assert_eq!(section(&app, cx), Section::Accounts);

    for &want in expected.iter().rev() {
        key(cx, "ctrl-shift-tab");
        assert_eq!(section(&app, cx), want);
    }
    assert_eq!(section(&app, cx), Section::Accounts);

    // Capturing a shortcut in Shortcuts receives Ctrl+Tab instead of switching sections.
    key(cx, "ctrl-shift-tab");
    assert_eq!(section(&app, cx), Section::Shortcuts);
    key(cx, "enter");
    focused(cx, context::CAPTURE);
    key(cx, "ctrl-tab");
    assert_eq!(section(&app, cx), Section::Shortcuts);
}

#[gpui::test]
fn the_fonts_and_the_size_change_at_once_and_are_kept(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view");
    let used = || (theme::text_font(), theme::code_font(), theme::code_line());
    {
        let (app, cx) = setup(cx, snapshot(2));
        load(&app, &path, cx);
        assert_eq!(
            used(),
            (theme::UI_FONT.into(), theme::MONO_FONT.into(), 18.)
        );
        key(cx, "ctrl-, ctrl-, ctrl-,");
        click(cx, "Text font Inter");
        // Escape only leaves the list.
        key(cx, "escape");
        click(cx, "Text font Inter");
        cx.simulate_input("cantarell");
        key(cx, "enter");
        bounds(cx, "Text font Cantarell");
        click(cx, "Code font JetBrains Mono NL");
        cx.simulate_input("ubuntu");
        key(cx, "enter");
        bounds(cx, "Code font Ubuntu");
        bounds(cx, "text size 15");
        for _ in 0..10 {
            click(cx, "text size +");
        }
        bounds(cx, "text size 22");
        assert_eq!(used(), ("Cantarell".into(), "Ubuntu".into(), 26.));
        cx.update(|window, _| window.remove_window());
    }
    let (app, cx) = setup(cx, snapshot(2));
    load(&app, &path, cx);
    assert_eq!(used(), ("Cantarell".into(), "Ubuntu".into(), 26.));
    // A font can be gone, and an older window wrote none.
    for view in [
        r#"{"layout":{"fonts":{"text":"Gone","code":"Gone"}}}"#,
        r#"{"layout":{"tabs":true}}"#,
    ] {
        std::fs::write(&path, view).unwrap();
        load(&app, &path, cx);
        assert_eq!(
            used(),
            (theme::UI_FONT.into(), theme::MONO_FONT.into(), 18.)
        );
        key(cx, "ctrl-, ctrl-, ctrl-,");
        bounds(cx, "Text font Inter");
        bounds(cx, "Code font JetBrains Mono NL");
        key(cx, "escape");
    }
}

#[gpui::test]
fn the_width_and_the_messages_change_at_once_and_are_kept(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view");
    {
        let (app, cx) = setup(cx, snapshot(2));
        load(&app, &path, cx);
        cx.simulate_resize(size(gpui::px(2400.), gpui::px(900.)));
        key(cx, "ctrl-j");
        let width = |cx: &mut VisualTestContext| f32::from(bounds(cx, "composer").size.width);
        assert_eq!(width(cx), 760.);
        key(cx, "ctrl-, ctrl-, ctrl-,");
        bounds(cx, "width Standard true");
        click(cx, "width Wide false");
        bounds(cx, "width Wide true");
        assert_eq!(width(cx), 1100.);
        click(cx, "width Full false");
        assert!(width(cx) > 1900.);
        click(cx, "messages Full width false");
        bounds(cx, "messages Full width true");
        cx.update(|window, _| window.remove_window());
    }
    let (app, cx) = setup(cx, snapshot(2));
    load(&app, &path, cx);
    key(cx, "ctrl-, ctrl-, ctrl-,");
    bounds(cx, "width Full true");
    bounds(cx, "messages Full width true");
    // An older window wrote none.
    std::fs::write(&path, r#"{"layout":{"tabs":true}}"#).unwrap();
    load(&app, &path, cx);
    bounds(cx, "width Standard true");
    bounds(cx, "messages Bubble true");
    bounds(cx, "Tabs true");
}

#[test]
fn feature_groups_cover_every_feature_contiguously() {
    let mut next = 0;
    for (_, range) in FEATURE_GROUPS {
        assert_eq!(range.start, next);
        assert!(range.end > range.start);
        next = range.end;
    }
    assert_eq!(next, Feature::ALL.len());
}

#[gpui::test]
fn settings_uses_a_sidebar_when_wide_and_groups_features_and_shortcuts(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, snapshot(1));
    cx.simulate_resize(size(px(1200.), px(900.)));
    key(cx, "ctrl-, ctrl-tab");

    let sidebar = bounds(cx, "settings sidebar");
    let features = bounds(cx, "features");
    assert!(sidebar.right() <= features.left());
    for group in [
        "feature group Thread panel",
        "feature group Workflow and tools",
        "feature group Threads and suggestions",
        "feature group Updates",
    ] {
        bounds(cx, group);
    }
    // Sub-features are indented relative to their parent feature.
    assert!(bounds(cx, "feature HTML in the browser").left() > bounds(cx, "feature File").left());

    // Shortcuts are grouped cleanly too.
    click(cx, "section Shortcuts");
    for group in [
        "shortcut group Threads",
        "shortcut group Composer",
        "shortcut group Window",
        "shortcut group Panel",
    ] {
        bounds(cx, group);
    }

    for (width, height) in [(1100., 445.), (640., 510.)] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("settings sidebar").is_none());
        bounds(cx, "section Agents");
        bounds(cx, "section Shortcuts");
    }
}

#[gpui::test]
fn tab_switch_syncs_between_shortcuts_and_layout_updates_keys_and_is_kept(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view");
    {
        let (app, cx) = setup(cx, snapshot(2));
        load(&app, &path, cx);
        cx.simulate_resize(size(px(1200.), px(900.)));

        key(cx, "ctrl-,");
        click(cx, "section Shortcuts");
        bounds(cx, "shortcuts tab switch");
        bounds(cx, "tab switch Next true");
        bounds(cx, "tab switch Needs attention false");
        bounds(cx, "tab switch Ready for action false");

        click(cx, "tab switch Needs attention false");
        bounds(cx, "tab switch Needs attention true");

        // Ctrl+Tab inside Settings still switches sections regardless of TabSwitch mode.
        key(cx, "ctrl-tab");
        bounds(cx, "section Accounts");
        click(cx, "section Layout");
        bounds(cx, "tab switch Needs attention true");

        click(cx, "tab switch Ready for action false");
        bounds(cx, "tab switch Ready for action true");

        // Keys sheet reflects the chosen mode.
        key(cx, "escape ctrl-/");
        bounds(cx, "key label Next thread ready for action");
        bounds(cx, "key label Previous thread ready for action");
        key(cx, "escape");

        cx.update(|window, _| window.remove_window());
    }

    let (app, cx) = setup(cx, snapshot(2));
    load(&app, &path, cx);
    key(cx, "ctrl-,");
    click(cx, "section Shortcuts");
    bounds(cx, "tab switch Ready for action true");
    key(cx, "escape");

    // Older views and unknown modes fall back to Next without losing the rest of layout.
    for view in [
        r#"{"layout":{"tabs":true}}"#,
        r#"{"layout":{"tabs":true,"tab_switch":"future"}}"#,
    ] {
        std::fs::write(&path, view).unwrap();
        load(&app, &path, cx);
        key(cx, "ctrl-,");
        click(cx, "section Layout");
        bounds(cx, "tab switch Next true");
        bounds(cx, "Tabs true");
        key(cx, "escape");
    }
}
