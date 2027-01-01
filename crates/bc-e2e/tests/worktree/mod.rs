use crate::support::*;
use crate::terminal::{Terminal, with_shells};
use bc_proto::terminal::Call as Do;
use bc_proto::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;

const TITLE: &str = "Arruma o login, já";

/// As the person has it.
pub fn git(home: &Home, at: &str, args: &[&str]) -> String {
    let mut git = home.program("git".as_ref());
    let out = git.args(args).current_dir(home.path(at)).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", home.read("log"));
    String::from_utf8(out.stdout).unwrap()
}

/// Its project is a repository that ignores what the test agent leaves behind.
fn repository(script: &str) -> Home {
    let home = Home::new(script);
    commit(&home);
    home
}

/// The first commit of its project.
pub fn commit(home: &Home) {
    home.write(".gitconfig", "[user]\nname=Me\nemail=me@example.com\n");
    home.write("project/.gitignore", "order\npid-*\n");
    git(
        home,
        "project",
        &["init", "--quiet", "--initial-branch=master"],
    );
    git(home, "project", &["add", "--all"]);
    git(home, "project", &["commit", "--quiet", "-m", "first"]);
}

fn start(n: u128, project: ProjectId) -> Call {
    Call::Start {
        request: RequestId::from_u128(n),
        project,
        config: config(1),
        was: TITLE.into(),
        prompt: TITLE.into(),
        worktree: true,
        approach: None,
    }
}

fn shell(w: &mut Window) -> Shell {
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    shell
}

/// Where it is, seen from the home, and what is in it.
fn file(
    w: &mut Window,
    home: &Home,
    path: &str,
    beside: Option<&str>,
) -> Result<(String, String), String> {
    let call = Call::File {
        thread: T,
        path: path.into(),
        beside: beside.map(|name| home.path(name).display().to_string()),
    };
    match w.result(call) {
        Ok(Reply::File { path, text }) => {
            let top = home.path("").canonicalize().unwrap();
            let path = std::path::Path::new(&path).strip_prefix(top).unwrap();
            Ok((path.display().to_string(), text))
        }
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err(error.message),
    }
}

#[test]
fn a_file_that_the_conversation_names_can_be_read() {
    let mut home = repository(&format!("in {TITLE}\nout begin\nout read\nout done\neof"));
    fs::create_dir_all(home.path("project/docs/deep")).unwrap();
    home.write("project/docs/plan.md", "a plan");
    home.write("project/docs/deep/later.md", "later");
    home.write("notes.md", "in the home");
    let mut w = home.start();
    let project = w.project(&home);
    let worktree = false;
    let Call::Start {
        request,
        config,
        was,
        prompt,
        ..
    } = start(1, project)
    else {
        panic!()
    };
    let call = Call::Start {
        request,
        project,
        config,
        was,
        prompt,
        worktree,
        approach: None,
    };
    assert_eq!(w.call(call), Reply::Thread(T));
    w.ended();
    let found = |path: &str, text: &str| Ok((path.to_owned(), text.to_owned()));
    let plan = found("project/docs/plan.md", "a plan");
    assert_eq!(file(&mut w, &home, "docs/plan.md", None), plan);
    // Nobody said which folder.
    assert_eq!(file(&mut w, &home, "plan.md", None), plan);
    let later = found("project/docs/deep/later.md", "later");
    let beside = Some("project/docs/plan.md");
    assert_eq!(file(&mut w, &home, "deep/later.md", beside), later);
    let notes = found("notes.md", "in the home");
    assert_eq!(file(&mut w, &home, "~/notes.md", None), notes);
    let error = file(&mut w, &home, "none.md", None).unwrap_err();
    assert!(error.starts_with("There is no none.md in "), "{error}");
    home.stop(true);
}

/// What happened to each file, and all lines added.
fn changes(w: &mut Window) -> (Vec<(String, ChangeKind)>, u32) {
    let Reply::Changes(Some(changes)) = w.call(Call::Changes { thread: T }) else {
        panic!()
    };
    let files = changes.files.iter().map(|f| (f.path.to_string(), f.kind));
    (files.collect(), changes.lines.added)
}

#[test]
fn a_thread_works_in_a_worktree_that_goes_and_comes_back() {
    let first = format!(
        "in {TITLE}\nout begin\nout read\nrun echo hello > part; mv part written\ngate written\nout done\neof"
    );
    let mut home = repository(&first);
    let mut w = home.start();
    let project = w.project(&home);
    assert_eq!(w.call(start(1, project)), Reply::Thread(T));
    w.ended();
    let folder = "project--worktrees/arruma-o-login-ja";
    let mut worktree = Worktree {
        branch: Some("arruma-o-login-ja".into()),
        base: Some("master".into()),
        folder: home.path(folder).display().to_string(),
        removed: false,
    };
    assert_eq!(shell(&mut w).threads[0].worktree, Some(worktree.clone()));
    assert_eq!(home.read(&format!("{folder}/written")), "hello\n");
    assert!(!home.path("project/written").exists());

    let written = (vec![("written".into(), ChangeKind::Added)], 1);
    assert_eq!(changes(&mut w), written);
    let diff = Call::Diff {
        thread: T,
        path: FilePath::Text("written".into()),
        from: None,
    };
    let hunk = "@@ -0,0 +1 @@\n+hello\n";
    let expected = Reply::Diff {
        part: Part {
            format: Format::Diff,
            before: 0,
            bytes: hunk.len() as u64,
            total: hunk.len() as u64,
            file: None,
            picture: None,
        },
        text: hunk.into(),
    };
    assert_eq!(w.call(diff.clone()), expected);

    // The agent still waits for a message, and has to leave first.
    let agent = home.read(&format!("{folder}/pid-a")).parse().unwrap();
    assert!(!gone(agent));
    let error = w.result(Call::RemoveWorktree { thread: T }).unwrap_err();
    assert_eq!(error.code, ErrorCode::Busy);
    assert_eq!(error.message, "Some of it is not committed: written.");
    assert!(gone(agent));
    git(&home, folder, &["add", "--all"]);
    git(&home, folder, &["commit", "--quiet", "-m", "work"]);
    assert_eq!(w.call(Call::RemoveWorktree { thread: T }), Reply::Done);
    worktree.removed = true;
    assert_eq!(shell(&mut w).threads[0].worktree, Some(worktree.clone()));
    assert!(!home.path(folder).exists());
    let branches = ["branch", "--format=%(refname:short)"];
    assert_eq!(
        git(&home, "project", &branches),
        "arruma-o-login-ja\nmaster\n"
    );
    assert_eq!(changes(&mut w), written);
    assert_eq!(w.call(diff), expected);

    home.write("a/script", "in m2\nout begin\nout read\nout done\neof");
    assert_eq!(w.call(send(2, 1)), Reply::Done);
    let t = w.ended();
    assert_eq!(
        t.page.turns[1].end.as_ref().unwrap().outcome,
        Outcome::Completed
    );
    worktree.removed = false;
    assert_eq!(shell(&mut w).threads[0].worktree, Some(worktree));
    assert_eq!(home.read(&format!("{folder}/written")), "hello\n");
    assert_eq!(home.read(&format!("{folder}/order")), "start a\ninput\n");

    // Somebody deletes its branch. That shows with the next look, and its last commit comes back.
    w.call(Call::RemoveWorktree { thread: T });
    git(&home, "project", &["branch", "-D", "arruma-o-login-ja"]);
    git(&home, "project", &["gc", "--quiet", "--prune=now"]);
    assert_eq!(changes(&mut w), written);
    shows(&mut w, None, true);
    home.write("a/script", "in m3\nout begin\nout read\nout done\neof");
    w.call(send(3, 1));
    let t = w.ended();
    let end = t.page.turns[2].end.as_ref().unwrap();
    assert_eq!(end.outcome, Outcome::Completed);
    assert_eq!(home.read(&format!("{folder}/written")), "hello\n");
    shows(&mut w, None, false);

    // By hand it gets another one, which shows too.
    git(&home, folder, &["switch", "--quiet", "-c", "other"]);
    assert_eq!(changes(&mut w), written);
    shows(&mut w, "other", false);

    // Without all of it there is nothing to come back from, and the message is not lost.
    assert_eq!(w.call(Call::RemoveWorktree { thread: T }), Reply::Done);
    git(&home, "project", &["branch", "-D", "other"]);
    let held = "refs/battlecruiser/arruma-o-login-ja";
    git(&home, "project", &["update-ref", "-d", held]);
    w.call(send(4, 1));
    let t = w.ended();
    let Some(End {
        outcome: Outcome::Failed(Failure::Exited { error, .. }),
        ..
    }) = &t.page.turns[3].end
    else {
        panic!("{:?}", t.page.turns[3])
    };
    let gone = "The worktree of this thread is gone, and so is its branch other.";
    assert_eq!(error, gone);
    assert_eq!(t.live.pending[0].state, PendingState::NotSent);
    home.stop(true);
}

#[test]
fn a_shell_in_a_worktree_keeps_it_while_it_runs_something_and_ends_with_it_otherwise() {
    let mut home = repository(&format!("in {TITLE}\nout begin\nout read\nout done\neof"));
    let mut w = home.spawn(with_shells(&home));
    let project = w.project(&home);
    w.call(start(1, project));
    w.ended();
    let folder = home.path("project--worktrees/arruma-o-login-ja");
    let mut t = Terminal::open(&home);
    let old = t.number("shell", "echo shell=$$");
    let works_in = |shell: i32| bc_engine::system::cwd(shell).unwrap();
    assert_eq!(works_in(old), folder);

    // An agent that waits for a message leaves, but a program does not.
    t.number("front", "sh -c 'echo front=1; read line'");
    let error = w.result(Call::RemoveWorktree { thread: T }).unwrap_err();
    let why = "A program still runs in a terminal of this worktree, perhaps in the background.";
    assert_eq!((error.code, &*error.message), (ErrorCode::Busy, why));
    assert!(folder.join("order").exists());
    t.run("");
    t.number("back", "echo back=1");
    assert_eq!(w.call(Call::RemoveWorktree { thread: T }), Reply::Done);
    assert!(gone(old) && !folder.exists());
    t.ended();

    let open = Call::Terminal {
        thread: T,
        call: Do::Open(crate::terminal::SIZE),
    };
    let error = w.result(open).unwrap_err();
    let why = "The worktree is removed. The next message brings it back.";
    assert_eq!((error.code, &*error.message), (ErrorCode::Busy, why));
    home.write("a/script", "in m2\nout begin\nout read\nout done\neof");
    w.call(send(2, 1));
    w.ended();
    let new = Terminal::open(&home).number("shell", "echo shell=$$");
    assert_ne!(new, old);
    assert_eq!(works_in(new), folder);
    home.stop(true);
}

#[test]
fn only_a_project_in_a_repository_can_have_worktrees() {
    let mut home = repository("eof");
    for folder in ["project/deep", "plain"] {
        fs::create_dir_all(home.path(folder)).unwrap();
    }
    let mut w = home.start();
    // Nothing of the second is committed, so a worktree would not have it.
    for (folder, is) in [("project", true), ("project/deep", false), ("plain", false)] {
        let path = home.path(folder).display().to_string();
        let Reply::Project(project) = w.call(Call::AddProject { path }) else {
            panic!()
        };
        let asked = w.call(Call::InRepository { project });
        assert_eq!(asked, Reply::InRepository(is), "{folder}");
    }
    home.stop(true);
}

#[test]
fn many_that_start_at_once_get_one_worktree_each() {
    let mut home = repository(&format!("in {TITLE}\nout begin\nout read\nout done\neof"));
    let mut w = home.start();
    let project = w.project(&home);
    // Two windows that do not wait, and each asks for the same two threads.
    let mut other = home.window();
    for window in [&mut w, &mut other] {
        window.request(start(1, project));
        window.request(start(2, project));
    }
    let mut threads = [&mut w, &mut other].map(|window| {
        let mut threads = vec![];
        while threads.len() < 2 {
            if let ServerMsg::Reply { result, .. } = window.message() {
                let Reply::Thread(thread) = result.unwrap() else {
                    panic!()
                };
                threads.push(thread);
            }
        }
        threads.sort();
        threads
    });
    assert_eq!(threads[0], threads[1]);
    threads[0].dedup();
    assert_eq!(threads[0].len(), 2);
    let mut branches: Vec<_> = shell(&mut w)
        .threads
        .into_iter()
        .map(|t| t.worktree.unwrap().branch.unwrap())
        .collect();
    branches.sort();
    assert_eq!(branches, ["arruma-o-login-ja", "arruma-o-login-ja-2"]);
    assert_eq!(
        fs::read_dir(home.path("project--worktrees"))
            .unwrap()
            .count(),
        2
    );
    for thread in &threads[0] {
        let mut t = w.open(*thread);
        w.fold(&mut t, |t| t.page.turns.last().unwrap().end.is_some());
    }
    home.stop(true);
}

#[test]
fn a_start_that_fails_leaves_the_draft_and_nothing_else() {
    let mut home = Home::new("");
    let mut w = home.start();
    let project = w.project(&home);
    let place = Place::NewIn(project);
    w.call(Call::SaveDraft {
        place,
        was: Prompt::default(),
        prompt: TITLE.into(),
    });
    let error = w.result(start(1, project)).unwrap_err();
    let folder = home.path("project").display().to_string();
    let none = format!("{folder} is in no git repository, so it can't have a worktree.");
    assert_eq!(error.message, none);
    git(&home, "project", &["init", "--quiet"]);
    let error = w.result(start(1, project)).unwrap_err();
    assert!(
        error
            .message
            .starts_with("This repository has no commit yet"),
        "{error:?}"
    );
    assert_eq!(shell(&mut w).threads, []);
    assert_eq!(w.call(Call::Draft { place }), Reply::Draft(TITLE.into()));
    assert!(!home.path("project--worktrees").exists());
    home.stop(true);
}

#[test]
fn nobody_waits_for_a_git_that_hangs() {
    let mut home = Home::new("in m1\nout begin\nout read\nout done\neof");
    fs::create_dir(home.path("bin")).unwrap();
    home.write(
        "bin/git",
        "#!/bin/sh\necho $$ >> \"$HOME/git\"\nexec /bin/sleep 1000\n",
    );
    fs::set_permissions(home.path("bin/git"), fs::Permissions::from_mode(0o755)).unwrap();
    let mut daemon = home.command();
    daemon.env("PATH", home.path("bin"));
    let mut w = home.spawn(daemon);
    w.start(&home);
    w.ended();
    w.request(Call::Changes { thread: T });
    let hangs = until(WAIT, || {
        let pid = fs::read_to_string(home.path("git")).ok()?;
        pid.lines().next()?.parse().ok()
    });
    // The next call is answered, and the daemon goes when it is told to.
    assert_eq!(shell(&mut w).threads.len(), 1);
    assert!(!gone(hangs));
    home.stop(true);
    // A Mac leaves it.
    if cfg!(target_os = "macos") {
        unsafe { libc::kill(hangs, libc::SIGKILL) };
    }
    until(WAIT, || gone(hangs).then_some(()));
}

/// Until the thread says what is expected of its worktree.
fn shows(w: &mut Window, branch: impl Into<Option<&'static str>>, removed: bool) {
    let expected = (branch.into(), removed);
    until(WAIT, || {
        let shown = shell(w).threads[0].worktree.clone().unwrap();
        ((shown.branch.as_deref(), shown.removed) == expected).then_some(())
    });
}

#[test]
fn a_thread_is_on_the_branch_that_its_agent_chose_also_when_somebody_else_removes_the_folder() {
    let work = "git checkout --quiet -b feat/login; echo work > work; git add work; git -c user.name=Me -c user.email=me@example.com commit --quiet -m work; touch done";
    let script = format!("in {TITLE}\nout begin\nout read\nrun {work}\ngate done\nout done\neof");
    let mut home = repository(&script);
    home.write("project/.gitignore", "order\npid-*\ndone\n");
    git(
        &home,
        "project",
        &["commit", "--quiet", "--all", "-m", "ignore"],
    );
    let mut w = home.start();
    let project = w.project(&home);
    w.call(start(1, project));
    w.ended();
    shows(&mut w, "feat/login", false);

    let folder = "project--worktrees/arruma-o-login-ja";
    let path = home.path(folder).display().to_string();
    let agent = home.read(&format!("{folder}/pid-a")).parse().unwrap();
    w.call(Call::Configure {
        thread: T,
        config: config(2),
    });
    until(WAIT, || gone(agent).then_some(()));
    git(&home, "project", &["worktree", "remove", "--force", &path]);
    home.write("b/script", "in m2\nout begin\nout read\nout done\neof");
    w.call(send(2, 2));
    let t = w.ended();
    let end = t.page.turns[1].end.as_ref().unwrap();
    assert_eq!(end.outcome, Outcome::Completed);
    assert_eq!(home.read(&format!("{folder}/work")), "work\n");
    shows(&mut w, "feat/login", false);

    // It comes back for an agent that ends before it says anything, too.
    assert_eq!(w.call(Call::RemoveWorktree { thread: T }), Reply::Done);
    shows(&mut w, "feat/login", true);
    home.write("b/script", "");
    w.call(send(3, 2));
    w.ended();
    assert!(home.path(folder).join("work").exists());
    shows(&mut w, "feat/login", false);
    home.stop(true);
}

/// Git writes the files of a large repository, and the daemon is gone meanwhile.
#[test]
#[cfg(target_os = "linux")]
fn a_daemon_that_dies_during_a_start_leaves_nothing() {
    let mut home = repository(&format!("in {TITLE}\nout begin\nout read\nout done\neof"));
    home.write("project/.gitattributes", "big filter=slow\n");
    home.write("project/big", "x\n");
    git(&home, "project", &["add", "--all"]);
    git(&home, "project", &["commit", "--quiet", "-m", "big"]);
    let slow = format!(
        "echo $$ > {}; exec sleep 1000",
        home.path("writes").display()
    );
    git(&home, "project", &["config", "filter.slow.smudge", &slow]);
    let mut w = home.start();
    let project = w.project(&home);
    w.request(start(1, project));
    let writes: i32 = until(WAIT, || {
        home.path("writes")
            .exists()
            .then(|| home.read("writes").trim().parse().ok())?
    });
    home.kill();
    let place = home.path("project--worktrees");
    until(WAIT, || {
        (fs::read_dir(&place).unwrap().count() == 0).then_some(())
    });
    // Nothing goes on and writes there.
    until(WAIT, || gone(writes).then_some(()));
    let branches = ["branch", "--format=%(refname:short)"];
    assert_eq!(git(&home, "project", &branches), "master\n");
    git(&home, "project", &["config", "filter.slow.smudge", "cat"]);

    // The window is back, and sends the same request.
    let mut w = home.start();
    assert_eq!(shell(&mut w).threads, []);
    assert_eq!(w.call(start(1, project)), Reply::Thread(T));
    w.ended();
    shows(&mut w, "arruma-o-login-ja", false);
    home.stop(true);
}

#[test]
fn a_folder_that_somebody_put_back_is_not_removed() {
    let mut home = repository(&format!("in {TITLE}\nout begin\nout read\nout done\neof"));
    let mut w = home.start();
    let project = w.project(&home);
    w.call(start(1, project));
    w.ended();
    w.call(Call::RemoveWorktree { thread: T });
    shows(&mut w, "arruma-o-login-ja", true);
    let path = home.path("project--worktrees/arruma-o-login-ja");
    let held = ["for-each-ref", "refs/battlecruiser"];
    assert_ne!(git(&home, "project", &held), "");
    let add = ["worktree", "add", "--quiet", path.to_str().unwrap()];
    git(&home, "project", &add);
    home.write("a/script", "in m2\nout begin\nout read\nout done");
    w.call(send(2, 1));
    w.ended();
    shows(&mut w, "arruma-o-login-ja", false);
    assert_eq!(git(&home, "project", &held), "");
    home.stop(true);
}

/// "Merge it and delete the branch."
#[test]
fn a_thread_without_a_branch_goes_and_comes_back_without_one() {
    let work = "git checkout --quiet --detach; git branch --quiet -D arruma-o-login-ja; touch done";
    let script = format!("in {TITLE}\nout begin\nout read\nrun {work}\ngate done\nout done\neof");
    let mut home = repository(&script);
    home.write("project/.gitignore", "order\npid-*\ndone\n");
    git(
        &home,
        "project",
        &["commit", "--quiet", "--all", "-m", "ignore"],
    );
    let mut w = home.start();
    let project = w.project(&home);
    w.call(start(1, project));
    w.ended();
    shows(&mut w, None, false);
    assert_eq!(w.call(Call::RemoveWorktree { thread: T }), Reply::Done);
    shows(&mut w, None, true);
    home.write("a/script", "in m2\nout begin\nout read\nout done\neof");
    w.call(send(2, 1));
    let t = w.ended();
    let end = t.page.turns[1].end.as_ref().unwrap();
    assert_eq!(end.outcome, Outcome::Completed);
    shows(&mut w, None, false);
    let branches = ["for-each-ref", "--format=%(refname)", "refs/heads"];
    assert_eq!(git(&home, "project", &branches), "refs/heads/master\n");
    home.stop(true);
}

/// The names of new files are in it.
#[test]
fn what_git_notes_while_it_looks_is_private_and_goes_with_the_daemon() {
    let mut home = repository(&format!("in {TITLE}\nout begin\nout read\nout done\neof"));
    home.write("project/.gitattributes", "*.slow filter=slow\n");
    home.write("holds", "");
    let holds = home.path("holds").display().to_string();
    let slow = format!("while [ -e '{holds}' ]; do sleep 0.05; done; cat");
    git(&home, "project", &["config", "filter.slow.clean", &slow]);
    git(&home, "project", &["add", "--all"]);
    git(&home, "project", &["commit", "--quiet", "-m", "slow"]);
    let mut w = home.start();
    let project = w.project(&home);
    w.call(start(1, project));
    w.ended();
    home.write("project--worktrees/arruma-o-login-ja/new.slow", "x\n");
    let scratch = home.path("state/scratch");
    let looks = |home: &Home| {
        let mut w = home.window();
        w.request(Call::Changes { thread: T });
        until(WAIT, || {
            let mut inside = fs::read_dir(&scratch).unwrap();
            inside
                .next()?
                .unwrap()
                .path()
                .join("index")
                .exists()
                .then_some(())
        });
        let mode = fs::metadata(&scratch).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    };
    looks(&home);
    home.kill();
    assert_eq!(fs::read_dir(&scratch).unwrap().count(), 1);
    home.start();
    assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
    looks(&home);
    home.stop(false);
    assert!(!scratch.exists());
}

#[test]
fn a_worktree_that_an_agent_makes_by_itself_is_shown_until_it_is_gone() {
    const MADE: &str = "project--worktrees/custom-shortcuts";
    let mut home = repository("");
    let made = home.path(MADE).display().to_string();
    let add = format!("git worktree add --quiet -b custom-shortcuts {made}; touch {made}/ready");
    home.write(
        "a/script",
        &format!(
            "in {TITLE}\nout begin\nout read\nrun {add}\ngate {made}/ready\nout edit 1|keys.rs|{made}\nout done\nin m2\nout begin\nout read\nout done\neof"
        ),
    );
    let mut w = home.start();
    let project = w.project(&home);
    let Call::Start {
        request,
        config,
        was,
        prompt,
        ..
    } = start(1, project)
    else {
        panic!()
    };
    let call = Call::Start {
        request,
        project,
        config,
        was,
        prompt,
        worktree: false,
        approach: None,
    };
    assert_eq!(w.call(call), Reply::Thread(T));
    w.ended();
    let elsewhere = |w: &mut Window| shell(w).threads[0].elsewhere.clone();
    let tree = until(WAIT, || elsewhere(&mut w));
    assert_eq!(tree.branch.as_deref(), Some("custom-shortcuts"));
    let place = home.path(MADE).canonicalize().unwrap();
    assert_eq!(std::path::Path::new(&tree.folder), place);
    assert_eq!(shell(&mut w).threads[0].worktree, None);

    let Reply::Worktrees(Some(trees)) = w.call(Call::Worktrees { thread: T }) else {
        panic!()
    };
    let branches: Vec<_> = trees.iter().map(|tree| tree.branch.as_deref()).collect();
    assert_eq!(branches, [Some("master"), Some("custom-shortcuts")]);
    assert_eq!(trees[1], tree);

    git(&home, "project", &["worktree", "remove", "--force", &made]);
    w.call(send(2, 1));
    until(WAIT, || elsewhere(&mut w).is_none().then_some(()));
    home.stop(true);
}
