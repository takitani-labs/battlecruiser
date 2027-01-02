use super::*;
use rusqlite::Connection;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../bc-engine-codex/tests");
const ID: &str = "01a2b9c2-13df-76b2-8f88-1ebcf860b8af";
const OLD: &str = "01a2b9c2-2806-7503-98fd-55faab9b4bd9";

fn sessions(w: &mut Window) -> Vec<Session> {
    let Reply::Sessions(list) = w.call(Call::Sessions) else {
        panic!()
    };
    assert_eq!(list.failed, []);
    list.sessions
}

fn go_on(w: &mut Window, id: &str) -> ThreadId {
    let pick = Call::Continue {
        engine: "codex".into(),
        session: id.into(),
        folder: None,
        title: None,
    };
    let Reply::Thread(thread) = w.call(pick) else {
        panic!()
    };
    thread
}

#[test]
fn a_session_goes_on_in_a_copy() {
    copy_session(false);
}

#[test]
fn a_shared_session_is_copied_in_the_selected_account_even_with_a_foreign_index_path() {
    copy_session(true);
}

fn copy_session(linked: bool) {
    let (mut home, mut w) = launch("../told/parts");
    fs::create_dir(home.path("demo")).unwrap();
    let demo = home.path("demo").display().to_string();
    let sample = |file: &str| {
        let text = fs::read_to_string(format!("{ROOT}/stores/{file}")).unwrap();
        text.replace("/home/me/demo", &demo)
    };
    // Both accounts have the files, but only one of them knows what is in them.
    for account in [PERSONAL, CLIENT] {
        let day = format!("{account}/sessions/2026/12/27");
        fs::create_dir_all(home.path(&day)).unwrap();
        for (id, file) in [(ID, "parts.jsonl"), (OLD, "whole.jsonl")] {
            let path = format!("{day}/rollout-2026-12-27T20-07-13-{id}.jsonl");
            home.write(&path, &sample(file));
        }
    }
    let index = Connection::open(home.path(PERSONAL).join("state_5.sqlite")).unwrap();
    index.execute_batch(&sample("index.sql")).unwrap();
    let file = format!("sessions/2026/12/27/rollout-2026-12-27T20-07-13-{ID}.jsonl");
    let local = home.path(PERSONAL).join(&file);
    if linked {
        let other = home.path(CLIENT).join(&file);
        fs::remove_file(&local).unwrap();
        fs::hard_link(&other, &local).unwrap();
        index
            .execute(
                "UPDATE threads SET rollout_path=?1 WHERE id=?2",
                [other.to_str().unwrap(), ID],
            )
            .unwrap();
    }
    drop(index);
    let listed = sessions(&mut w);
    let ids: Vec<_> = listed.iter().map(|s| &*s.id).collect();
    assert_eq!(ids, [OLD, ID]);
    let one = &listed[1];
    assert_eq!((&*one.agent, &*one.title), ("Codex", "Count the lines"));
    assert_eq!((&one.folder, one.last), (&demo, 1_798_412_834_141));
    assert!(one.copies && one.person && one.blocked.is_none());

    let thread = go_on(&mut w, ID);
    let mut t = w.open(thread);
    let turns = t.page.turns.iter().map(|turn| turn.end.is_some());
    assert_eq!(turns.collect::<Vec<_>>(), [true; 4]);
    assert_eq!(
        said(&t)[..2],
        ["Count the lines", "I count the lines first."]
    );
    assert_eq!(t.page.turns[0].at, 1_798_412_833_000);
    let asked = |method: &str| told(&home, PERSONAL, method);
    assert_eq!(asked("thread/items/list").len(), 4);
    assert!(!home.path(CLIENT).join("told.ndjson").exists());

    home.write(&format!("{PERSONAL}/fixture"), "continue");
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    let row = shell.threads.iter().find(|t| t.id == thread).unwrap();
    assert_eq!(row.title, "Count the lines");
    let account = row.config.account;
    for (n, answer) in [(1, "Hello there."), (2, "And again.")] {
        w.call(Call::Send {
            by: None,
            thread,
            account,
            request: RequestId::new_v4(),
            was: Prompt::default(),
            prompt: "hello".into(),
        });
        w.fold(&mut t, |t| {
            t.page.turns.len() == 4 + n && t.page.turns.last().unwrap().end.is_some()
        });
        assert_eq!(outcome(&t), &Outcome::Completed);
        assert_eq!(said(&t).last(), Some(&answer));
    }
    let copied = asked("thread/fork");
    assert_eq!(copied.len(), 1);
    assert_eq!(copied[0]["threadId"], ID);
    assert_eq!(copied[0]["cwd"], demo);
    if linked {
        assert_eq!(copied[0]["path"], json!(local));
        let launch: Value =
            serde_json::from_str(&home.read(&format!("{PERSONAL}/launch.json"))).unwrap();
        let index = home.path(&format!("state/codex-index/{}", account.0));
        assert_eq!(launch["args"][3], "-c");
        assert_eq!(launch["args"][4], format!("sqlite_home={}", json!(index)));
        assert_eq!(fs::read_to_string(&local).unwrap(), sample("parts.jsonl"));
        assert!(!home.path(CLIENT).join("told.ndjson").exists());
    } else {
        assert!(copied[0]["path"].is_null());
    }

    home.write(&format!("{PERSONAL}/fixture"), "../told/whole");
    let old = go_on(&mut w, OLD);
    let old = w.open(old);
    assert_eq!(old.page.turns.len(), 2);
    assert_eq!(said(&old)[0], "What does it say?");
    // The first has its copy. The second is still what its thread goes on with.
    let after = sessions(&mut w).into_iter().map(|s| s.id);
    assert_eq!(after.collect::<Vec<_>>(), [ID]);
    home.stop(true);
}

#[test]
fn a_renamed_folder_is_recovered_automatically_and_forked_in_the_new_place() {
    let (mut home, mut w) = launch("../told/parts");
    let repos = home.path("repos");
    let old = repos.join("harbor");
    fs::create_dir_all(&old).unwrap();
    let git = |dir: &std::path::Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@e")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@e")
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out.stderr);
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    git(&old, &["init", "-b", "master"]);
    git(
        &old,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acmecorp-legacy/harbor.git",
        ],
    );
    fs::write(old.join("app.py"), "print('hi')\n").unwrap();
    git(&old, &["add", "."]);
    git(&old, &["commit", "-m", "initial"]);
    let sha = git(&old, &["rev-parse", "HEAD"]);

    let old_text = old.display().to_string();
    let sample = |file: &str| {
        let text = fs::read_to_string(format!("{ROOT}/stores/{file}")).unwrap();
        text.replace("/home/me/demo", &old_text)
    };
    let day = format!("{PERSONAL}/sessions/2026/12/27");
    fs::create_dir_all(home.path(&day)).unwrap();
    home.write(
        &format!("{day}/rollout-2026-12-27T20-07-13-{ID}.jsonl"),
        &sample("parts.jsonl"),
    );
    let index = Connection::open(home.path(PERSONAL).join("state_5.sqlite")).unwrap();
    index.execute_batch(&sample("index.sql")).unwrap();
    index
        .execute(
            "UPDATE threads SET git_sha=?1, git_origin_url='https://github.com/acmecorp-legacy/harbor.git' WHERE id=?2",
            [&sha, ID],
        )
        .unwrap();
    drop(index);

    // Rename both the folder and its git remote URL.
    let new = repos.join("lighthouse");
    fs::rename(&old, &new).unwrap();
    git(
        &new,
        &[
            "remote",
            "set-url",
            "origin",
            "git@acme.github.com:acmecorp/lighthouse.git",
        ],
    );
    let new_real = fs::canonicalize(&new).unwrap().display().to_string();

    let listed = sessions(&mut w);
    let one = listed.iter().find(|s| s.id == ID).unwrap();
    assert_eq!(one.blocked, None);
    assert_eq!(one.folder, new_real);
    assert_eq!(one.moved_from.as_deref(), Some(old_text.as_str()));

    let Reply::Thread(thread) = w.call(Call::Continue {
        engine: "codex".into(),
        session: ID.into(),
        folder: Some(one.folder.clone()),
        title: None,
    }) else {
        panic!()
    };
    let mut t = w.open(thread);
    assert_eq!(t.page.turns.len(), 4);

    home.write(&format!("{PERSONAL}/fixture"), "continue");
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    let project = shell
        .projects
        .iter()
        .find(|p| p.path == new_real)
        .expect("project created at renamed folder");
    let row = shell.threads.iter().find(|t| t.id == thread).unwrap();
    assert_eq!(row.project, project.id);

    w.call(Call::Send {
        by: None,
        thread,
        account: row.config.account,
        request: RequestId::new_v4(),
        was: Prompt::default(),
        prompt: "hello".into(),
    });
    w.fold(&mut t, |t| {
        t.page.turns.len() == 5 && t.page.turns.last().unwrap().end.is_some()
    });
    assert_eq!(outcome(&t), &Outcome::Completed);
    let copied = told(&home, PERSONAL, "thread/fork");
    assert_eq!(copied.len(), 1);
    assert_eq!(copied[0]["threadId"], ID);
    assert_eq!(copied[0]["cwd"], new_real);
    home.stop(true);
}
