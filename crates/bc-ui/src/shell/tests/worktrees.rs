use super::panel::{WIDE, press, resize};
use super::shortcuts::{ONE, TWO};
use super::*;
use crate::panel::Tab;
use crate::panel::worktrees::Worktrees;
use crate::place::{Apart, folder};
use bc_proto::{Tree, Worktree};

const KEY: &str = "ctrl-shift-j";
const HOME: &str = "/work/zebra";

fn tree(folder: &str, branch: &str) -> Tree {
    Tree {
        folder: folder.into(),
        branch: Some(branch.into()),
        gone: false,
    }
}

fn beside(name: &str) -> String {
    format!("{HOME}--worktrees/{name}")
}

/// The one of the agent is inside another one.
fn trees() -> Vec<Tree> {
    let own = beside("own");
    vec![
        tree(HOME, "master"),
        tree(&beside("empty"), "spike"),
        tree(&own, "own"),
        tree(&format!("{own}/.claude/worktrees/inner"), "inner"),
    ]
}

/// Threads 1, 3 and 5 are of this repository.
fn data() -> Snapshot {
    let mut data = snapshot(5);
    data.threads[2].worktree = Some(Worktree {
        branch: Some("own".into()),
        base: None,
        folder: format!("{}/app", beside("own")),
        removed: false,
    });
    data.threads[4].elsewhere = Some(trees().remove(3));
    data
}

fn answer(app: &Fixture, trees: Option<Vec<Tree>>, cx: &mut VisualTestContext) {
    let (id, call) = app.call();
    assert!(matches!(call, Call::Worktrees { .. }), "{call:?}");
    app.reply(id, Reply::Worktrees(trees), cx);
}

fn open(cx: &mut TestAppContext) -> (Fixture, &mut VisualTestContext) {
    let (app, cx) = setup(cx, data());
    resize(cx, WIDE);
    app.opened(ONE, Default::default(), cx);
    key(cx, KEY);
    assert_eq!(app.tab(cx), Some(Tab::Worktrees));
    answer(&app, Some(trees()), cx);
    // The key asks a second time while the first look is on its way.
    answer(&app, Some(trees()), cx);
    (app, cx)
}

fn rows(app: &Fixture, cx: &mut VisualTestContext) -> Vec<(String, Vec<i64>)> {
    let made = app
        .shell
        .read_with(cx, |s, _| s.panel.made().unwrap().view());
    let view: Entity<Worktrees> = made.downcast().unwrap();
    view.read_with(cx, |view, cx| view.list().read(cx).rows())
}

fn row(name: &str, threads: &[i64]) -> (String, Vec<i64>) {
    (name.into(), threads.to_vec())
}

#[gpui::test]
fn each_worktree_has_the_threads_that_work_in_it(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    let all = [
        row("zebra", &[1]),
        row("empty", &[]),
        row("own", &[3]),
        row("inner", &[5]),
    ];
    assert_eq!(rows(&app, cx), all);
    // Its agent goes to a worktree that it has just made, and the list is read again.
    let made = tree(&beside("made"), "made");
    let mut moved = data().threads.remove(0);
    moved.elsewhere = Some(made.clone());
    app.push(ServerMsg::Thread(moved.clone()), cx);
    answer(&app, Some([trees(), vec![made]].concat()), cx);
    assert_eq!(rows(&app, cx)[0], row("zebra", &[]));
    assert_eq!(rows(&app, cx)[4], row("made", &[1]));
    // What else happens to a thread is no reason to ask git.
    moved.returned = 9;
    app.push(ServerMsg::Thread(moved.clone()), cx);
    assert!(app.sent.is_empty());
    moved.closed = Some(10);
    app.push(ServerMsg::Thread(moved), cx);
    assert_eq!(rows(&app, cx)[4], row("made", &[]));
}

#[gpui::test]
fn enter_and_a_click_open_the_thread_and_a_copy_takes_the_folder(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    // The marked worktree has one, and the next has none.
    key(cx, "down down enter");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ONE)));
    key(cx, "down down ctrl-c");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(beside("own")));
    key(cx, "enter");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(3))));
}

#[gpui::test]
fn a_word_finds_a_worktree_a_branch_or_a_thread(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    for (query, left) in [
        ("spike", vec![row("empty", &[])]),
        ("own", vec![row("own", &[3])]),
        ("number 5", vec![row("inner", &[5])]),
        ("nothing", vec![]),
    ] {
        for letter in query.chars() {
            let name = if letter == ' ' {
                "space".into()
            } else {
                letter.to_string()
            };
            cx.simulate_keystrokes(&name);
        }
        assert_eq!(rows(&app, cx), left, "{query}");
        let none = cx.debug_bounds("No worktree matches \"nothing\".");
        assert_eq!(none.is_some(), left.is_empty(), "{query}");
        key(cx, "escape");
        assert_eq!(rows(&app, cx).len(), 4);
    }
    assert_eq!(app.tab(cx), Some(Tab::Worktrees));
}

#[gpui::test]
fn there_can_be_thousands(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, data());
    resize(cx, WIDE);
    app.opened(ONE, Default::default(), cx);
    key(cx, KEY);
    let many = (0..5000).map(|i| tree(&beside(&format!("t{i}")), "x"));
    let many: Vec<_> = [tree(HOME, "master")].into_iter().chain(many).collect();
    answer(&app, Some(many.clone()), cx);
    answer(&app, Some(many), cx);
    assert_eq!(rows(&app, cx).len(), 5001);
    assert!(cx.debug_bounds("tree zebra").is_some());
    assert!(cx.debug_bounds("tree t4999").is_none());
    key(cx, "end");
    assert!(cx.debug_bounds("tree t4999").is_some());
}

#[gpui::test]
fn it_says_why_there_is_no_list(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, data());
    resize(cx, WIDE);
    app.opened(ONE, Default::default(), cx);
    key(cx, KEY);
    answer(&app, None, cx);
    let none = "The folder of this thread is in no git repository.";
    assert!(cx.debug_bounds(none).is_some());
}

#[gpui::test]
fn the_name_beside_the_settings_opens_the_list(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, data());
    resize(cx, WIDE);
    app.opened(ONE, Default::default(), cx);
    assert!(cx.debug_bounds("works in").is_none());
    app.shell.update_in(cx, |s, w, cx| {
        s.open(Showing::Thread(ThreadId(5)), w, cx);
    });
    cx.run_until_parked();
    // The header has its branch too.
    assert!(cx.debug_bounds("branch").is_some());
    press(cx, "works in");
    assert_eq!(app.tab(cx), Some(Tab::Worktrees));
}

#[gpui::test]
fn the_settings_say_where_new_threads_start(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, data());
    app.opened(TWO.min(ONE), Default::default(), cx);
    key(cx, "ctrl-, ctrl-, ctrl-, ctrl-, ctrl-,");
    assert_eq!(app.call().1, Call::LookForAccounts);
    let on = |cx: &mut VisualTestContext| {
        let there = |name| cx.debug_bounds(name).is_some();
        [
            "In the folder of the project true",
            "In a new worktree true",
        ]
        .map(there)
    };
    assert_eq!(on(cx), [true, false]);
    key(cx, "down space");
    let (id, call) = app.call();
    let all = Call::StartInWorktree {
        project: None,
        worktree: Some(true),
    };
    assert_eq!(call, all);
    app.push(ServerMsg::InWorktrees(true), cx);
    app.reply(id, Reply::Done, cx);
    assert_eq!(on(cx), [false, true]);
    // Without worktrees there is nothing to say.
    app.push(ServerMsg::Off([Feature::Worktree].into()), cx);
    assert!(cx.debug_bounds("starts").is_none());
    focused(cx, context::FEATURES);
}

#[test]
fn the_last_place_of_the_agent_counts_before_the_one_it_began_in() {
    let project = project(1, "studio");
    let mut thread = thread(1);
    assert_eq!(Apart::of(&thread), None);
    assert_eq!(folder(&thread, Some(&project)), Some("/work/studio"));

    // The project is a folder inside its repository.
    let own = Worktree {
        branch: Some("fix-it".into()),
        base: None,
        folder: "/work/studio--worktrees/fix-it/app".into(),
        removed: false,
    };
    thread.worktree = Some(own.clone());
    assert_eq!(Apart::of(&thread).unwrap().name(), "fix-it");
    assert_eq!(folder(&thread, Some(&project)), Some(&*own.folder));
    thread.worktree = Some(Worktree {
        removed: true,
        ..own
    });
    assert_eq!(Apart::of(&thread), None);
    assert_eq!(folder(&thread, Some(&project)), None);

    thread.elsewhere = Some(Tree {
        folder: "/work/studio--worktrees/other".into(),
        branch: None,
        gone: false,
    });
    let apart = Apart::of(&thread).unwrap();
    assert_eq!(apart.name(), "other");
    assert_eq!(apart.whole(), "/work/studio--worktrees/other, on no branch");
    assert_eq!(folder(&thread, Some(&project)), Some(apart.folder));
}
