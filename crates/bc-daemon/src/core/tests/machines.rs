use super::*;
use std::fs;
use std::path::Path;
use std::process::Command;

fn checkout() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("project");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("file"), "base").unwrap();
    fs::write(root.join("gone"), "remove").unwrap();
    for args in [
        &["init", "-q", "-b", "master"][..],
        &["add", "."],
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.org",
            "commit",
            "-qm",
            "base",
        ],
    ] {
        assert!(
            Command::new("git")
                .env_clear()
                .env("HOME", dir.path())
                .env("PATH", "/usr/bin:/bin")
                .current_dir(&root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    fs::write(root.join("file"), "edited").unwrap();
    fs::remove_file(root.join("gone")).unwrap();
    fs::write(root.join("untracked"), "added").unwrap();
    (dir, root)
}

fn source(path: &Path) -> Core {
    let mut c = started();
    c.ev(Event::Session("private-session-id".into()));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(text(1, "The last answer.", Status::Done));
    c.ev(end());
    c.db.execute("UPDATE threads SET cwd=?", [path.to_str().unwrap()])
        .unwrap();
    c
}

fn run_job(c: &mut Core, call: Call) -> Input {
    let out = c.call_as(7, call);
    let (token, job) = out
        .into_iter()
        .find_map(|o| match o {
            Out::Machine(t, j) => Some((t, j)),
            _ => None,
        })
        .unwrap();
    job.run(token)
}

fn export(c: &mut Core) -> Box<bc_proto::machines::Transfer> {
    let input = run_job(c, Call::ExportThread { thread: T });
    let Reply::Transfer(data) = reply(c.apply(input), 7).unwrap() else {
        panic!()
    };
    data
}

fn target(root: &Path) -> Core {
    let c = empty();
    c.db.execute("UPDATE projects SET path=?", [root.to_str().unwrap()])
        .unwrap();
    c
}

#[test]
fn an_agent_reporting_a_stricter_mode_prevents_continuation() {
    let (_dir, root) = checkout();
    let mut c = source(&root);
    let mut found = account("one");
    found.mode = Some(Mode {
        name: "full".into(),
        full: true,
    });
    found.modes.push(ModeChoice {
        id: "ask".into(),
        name: "ask".into(),
        does: "asks".into(),
    });
    c.apply(Input::Accounts(vec![found, account("two")]));
    let call = Call::ExportThread { thread: T };
    let exported = run_job(&mut c, call.clone());
    c.ev(Event::Mode(Mode {
        name: "ask".into(),
        full: false,
    }));
    assert!(reply(c.apply(exported), 7).is_err());
    assert_eq!(c.err(call), ErrorCode::Denied);
}

#[test]
fn a_staged_deletion_excludes_an_ignored_replacement() {
    let (_dir, root) = checkout();
    let mut c = source(&root);
    let git = crate::worktree::Git::new();
    git.get(&root, &[&"rm", &"--cached", &"file"]).unwrap();
    fs::write(root.join(".gitignore"), "file\n").unwrap();
    fs::write(root.join("file"), "private replacement").unwrap();
    assert!(export(&mut c).changes["file"].is_none());
    fs::remove_file(root.join(".gitignore")).unwrap();
    assert!(export(&mut c).changes["file"].is_some());
}

#[test]
fn a_hidden_tracked_edit_cannot_be_lost_on_continuation() {
    let (_dir, root) = checkout();
    let mut c = source(&root);
    crate::worktree::Git::new()
        .get(&root, &[&"update-index", &"--assume-unchanged", &"file"])
        .unwrap();
    let input = run_job(&mut c, Call::ExportThread { thread: T });
    let error = reply(c.apply(input), 7).unwrap_err();
    assert!(error.message.contains("assume-unchanged"), "{error:?}");
}

#[test]
fn continuation_is_durable_independent_and_gives_the_next_prompt_history() {
    let (_dir, root) = checkout();
    let mut original = source(&root);
    let data = export(&mut original);
    assert!(
        !serde_json::to_string(&data)
            .unwrap()
            .contains("private-session-id")
    );
    let mut c = target(&root);
    let input = run_job(
        &mut c,
        Call::ImportThread {
            project: P,
            account: B,
            transfer: data,
        },
    );
    let mut out = c.apply(input);
    for result in &mut out {
        if let Out::Adopt(p) = result {
            p.committed = true;
        }
    }
    assert_eq!(reply(out, 7), Ok(Reply::Thread(T)));
    let mut c = Core::new(c.db, "again".into(), 100).unwrap();
    c.apply(Input::Hello(1, PROTO));
    let row = c.row();
    assert_eq!(row.config.account, B);
    let tree = PathBuf::from(row.worktree.unwrap().folder);
    assert_ne!(tree, root);
    for folder in [&tree, &root] {
        assert_eq!(fs::read(folder.join("file")).unwrap(), b"edited");
        assert_eq!(fs::read(folder.join("untracked")).unwrap(), b"added");
        assert!(!folder.join("gone").exists());
    }
    assert_eq!(c.current().page.items.len(), 2);
    assert!(db::sessions(&c.db, T).unwrap().is_empty());
    let out = c.call_as(8, send(3, B));
    let [
        Control::Message {
            history: Some(history),
            ..
        },
    ] = commands(&out)[..]
    else {
        panic!()
    };
    assert!(history.contains("The last answer.") && history.contains("/test is a command"));
    assert!(original.row().is_open());
}

#[test]
fn no_new_checkout_after_rejection_missing_base_or_unsafe_path() {
    let (dir, root) = checkout();
    let mut c = target(&root);
    let data = export(&mut source(&root));
    for reason in ["missing", "unsafe", "disabled"] {
        let mut transfer = data.clone();
        match reason {
            "missing" => transfer.base = "f".repeat(40),
            "unsafe" => {
                transfer.changes.insert("../file".into(), None);
            }
            _ => {}
        }
        let input = run_job(
            &mut c,
            Call::ImportThread {
                project: P,
                account: B,
                transfer,
            },
        );
        if reason == "disabled" {
            assert!(matches!(input, Input::Prepared(..)));
            c.ok(Call::Switch {
                feature: Feature::Machines,
                on: false,
                stop: false,
            });
        }
        let e = reply(c.apply(input), 7).unwrap_err();
        if reason == "missing" {
            assert!(e.message.contains("Missing base"), "{e:?}");
        }
        assert!(db::threads(&c.db).unwrap().is_empty());
        let place = dir.path().join("project--worktrees");
        assert!(!place.exists() || fs::read_dir(place).unwrap().next().is_none());
        assert_eq!(fs::read(root.join("file")).unwrap(), b"edited");
    }
}

#[test]
fn switch_phones_and_intervening_work_guard_machine_actions() {
    let (_dir, root) = checkout();
    let mut c = source(&root);
    let export = Call::ExportThread { thread: T };
    let input = run_job(&mut c, export.clone());
    c.ok(send(2, A));
    assert!(reply(c.apply(input), 7).is_err());
    assert_eq!(c.err(export.clone()), ErrorCode::Busy);
    c.ok(Call::Switch {
        feature: Feature::Machines,
        on: false,
        stop: false,
    });
    for call in [
        Call::MachineLoad,
        Call::CheckOn {
            thread: T,
            machine: "lab".into(),
        },
        export,
    ] {
        assert!(c.goes_inside(&call).unwrap());
        assert_eq!(c.err(call), ErrorCode::Denied);
    }
}

#[test]
fn the_window_sees_checks_until_the_last_caller_leaves() {
    let mut c = done();
    c.ok(Call::Watch);
    let on = |name: &str| Call::CheckOn {
        thread: T,
        machine: name.into(),
    };
    let notice = |out: Vec<Out>, client, names: &[&str]| {
        let (to, checks) = out
            .iter()
            .find_map(|o| {
                if let Out::Send(to, message) = o
                    && let ServerMsg::RemoteChecks(checks) = message.as_ref()
                {
                    Some((to, checks))
                } else {
                    None
                }
            })
            .unwrap();
        assert!(to.contains(&client));
        let expected = if names.is_empty() {
            RemoteCheck::Last("lab".into())
        } else {
            RemoteCheck::Running(names.iter().map(|name| name.to_string()).collect())
        };
        assert_eq!(checks.get(&T), Some(&expected));
        let message = ServerMsg::RemoteChecks(checks.clone());
        assert_eq!(
            serde_json::from_slice::<ServerMsg>(&encode(&message)).unwrap(),
            message
        );
    };
    assert_eq!(c.err(on("auto")), ErrorCode::Denied);
    assert_eq!(c.err(on("bad name")), ErrorCode::Denied);
    for id in 3..=5 {
        c.apply(Input::Hello(id, PROTO));
    }
    notice(
        c.apply(Input::Call(Token(2, 1), on("build"))),
        1,
        &["build"],
    );
    notice(
        c.apply(Input::Call(Token(3, 1), on("lab"))),
        1,
        &["build", "lab"],
    );
    c.apply(Input::Call(Token(4, 1), on("lab")));
    notice(
        c.apply(Input::Call(Token(5, 1), Call::Watch)),
        5,
        &["build", "lab"],
    );
    c.apply(Input::Gone(3));
    notice(c.apply(Input::Gone(2)), 5, &["lab"]);
    notice(c.apply(Input::Gone(4)), 1, &[]);
    c.apply(Input::Hello(6, PROTO));
    notice(c.apply(Input::Call(Token(6, 1), Call::Watch)), 6, &[]);
    notice(
        c.apply(Input::Call(Token(5, 2), on("build"))),
        1,
        &["build"],
    );
}

#[test]
fn teleport_belongs_only_to_one_native_codex_thread() {
    let mut c = empty();
    let mut call = start();
    let Call::Start { config: chosen, .. } = &mut call else {
        unreachable!()
    };
    chosen.teleport = Some(Box::new(bc_proto::machines::Teleport {
        machine: "worker".into(),
        ssh: "test-host".into(),
        project: "/remote/repo".into(),
        workspace: req(123),
    }));
    let chosen = chosen.clone();
    assert_eq!(c.err(call.clone()), ErrorCode::Denied);
    let mut account = db::account(&c.db, A).unwrap().unwrap();
    account.engine = "codex".into();
    db::store_account(&c.db, &account).unwrap();
    let mut local_checkout = call.clone();
    if let Call::Start { worktree, .. } = &mut local_checkout {
        *worktree = true;
    }
    assert_eq!(c.err(local_checkout), ErrorCode::Denied);
    assert_eq!(
        c.err(Call::StartInteractive {
            request: req(2),
            config: chosen.clone(),
            project: P,
            worktree: false,
            was: Prompt::default(),
            prompt: "interactive".into(),
            approach: None,
        }),
        ErrorCode::Denied
    );
    assert_eq!(c.ok(call), Reply::Thread(T));
    assert_eq!(db::thread(&c.db, T).unwrap().unwrap().config, chosen);
    let project = db::projects(&c.db, Some(P)).unwrap().pop().unwrap();
    assert_eq!(project.config, Some(config(A)));
    assert_eq!(
        c.err(Call::Interact {
            place: Place::Thread(T),
            config: config(A),
            worktree: false
        }),
        ErrorCode::Denied
    );
    assert_eq!(
        c.err(Call::Configure {
            thread: T,
            config: config(A)
        }),
        ErrorCode::Denied
    );
    assert_eq!(
        c.err(Call::Configure {
            thread: T,
            config: Config {
                account: B,
                ..chosen
            }
        }),
        ErrorCode::Denied
    );
    c.ok(Call::Switch {
        feature: Feature::Machines,
        on: false,
        stop: false,
    });
    assert_eq!(c.err(send(3, A)), ErrorCode::Denied);
}
