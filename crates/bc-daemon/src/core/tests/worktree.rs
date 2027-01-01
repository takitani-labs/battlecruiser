use super::shells::folder;
use super::*;

const NEW: Place = Place::NewIn(P);

fn start_in_worktree(n: u128) -> Call {
    Call::Start {
        request: req(n),
        project: P,
        config: config(A),
        was: "fix it".into(),
        prompt: "fix it".into(),
        worktree: true,
        approach: None,
    }
}

fn worktree() -> Worktree {
    Worktree {
        repository: "/r".into(),
        path: "/r--worktrees/fix-it".into(),
        head: Head::Branch("fix-it".into()),
        base: "abc".into(),
        base_branch: Some("master".into()),
        removed: false,
    }
}

fn shown(branch: &str, removed: bool) -> Option<bc_proto::Worktree> {
    Some(bc_proto::Worktree {
        branch: Some(branch.into()),
        base: Some("master".into()),
        folder: "/r--worktrees/fix-it/app".into(),
        removed,
    })
}

fn made(n: u128) -> Input {
    let folder = "/r--worktrees/fix-it/app".into();
    Input::Made(req(n), Ok((folder, worktree())))
}

fn works() -> Result<Reply, CallError> {
    Err(CallError {
        code: ErrorCode::Busy,
        message: "An agent still works in this worktree.".into(),
    })
}

fn no() -> CallError {
    CallError {
        code: ErrorCode::Internal,
        message: "This is not a git repository.".into(),
    }
}

fn jobs(out: &[Out]) -> Vec<&Job> {
    let mut jobs = vec![];
    for out in out {
        if let Out::Git(job) = out {
            jobs.push(job);
        }
    }
    jobs
}

fn answers(out: &[Out]) -> Vec<(Client, u64, Result<Reply, CallError>)> {
    let mut answers = vec![];
    for out in out {
        if let Out::Send(to, message) = out
            && let ServerMsg::Reply { id, result } = &**message
        {
            answers.push((to[0], *id, result.clone()));
        }
    }
    answers
}

/// It waits for its worktree. The first request in every test here.
fn waiting() -> Core {
    let mut c = empty();
    c.ok(Call::SaveDraft {
        place: NEW,
        was: Prompt::default(),
        prompt: "fix it".into(),
    });
    let out = c.call_as(1, start_in_worktree(1));
    let make = Job::Make {
        request: req(1),
        project: "/p".into(),
        title: "fix it".into(),
        taken: vec![],
    };
    assert_eq!((jobs(&out), out.len()), (vec![&make], 1));
    c
}

/// Its turn is over and its agent is still there.
fn rested() -> Core {
    let mut c = waiting();
    c.apply(made(1));
    c.ok(Call::Open { thread: T });
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(end());
    c
}

fn remove() -> Call {
    Call::RemoveWorktree { thread: T }
}

fn branch(name: &str) -> Input {
    Input::Head(T, Head::Branch(name.into()), true)
}

fn removed(branch: &str) -> Input {
    Input::Removed(T, Some(Head::Branch(branch.into())), Ok(Reply::Done))
}

#[test]
fn there_is_no_thread_before_its_worktree() {
    let mut c = waiting();
    assert_eq!(db::threads(&c.db).unwrap(), []);
    assert_eq!(
        c.ok(Call::Draft { place: NEW }),
        Reply::Draft("fix it".into())
    );
    assert_eq!(c.err(Call::RemoveProject { project: P }), ErrorCode::Busy);

    let out = c.apply(made(1));
    let start = launches(&out)[0];
    assert_eq!(start.cwd, "/r--worktrees/fix-it/app");
    assert_eq!(start.worktree, Some(worktree()));
    assert_eq!(commands(&out).len(), 1);
    assert_eq!(answers(&out), [(1, 1, Ok(Reply::Thread(T)))]);
    assert_eq!(c.row().worktree, shown("fix-it", false));
    assert_eq!(c.row().title, "fix it");
    assert_eq!(
        c.ok(Call::Draft { place: NEW }),
        Reply::Draft(Draft::default())
    );

    // The folder of a worktree that was removed belongs to its thread too.
    let out = c.call_as(2, start_in_worktree(2));
    let [Job::Make { taken, .. }] = jobs(&out)[..] else {
        panic!()
    };
    assert_eq!(taken, &["/r--worktrees/fix-it"]);
}

#[test]
fn without_a_worktree_there_is_no_thread_and_the_draft_stays() {
    let mut c = waiting();
    let out = c.apply(Input::Made(req(1), Err(no())));
    assert_eq!(answers(&out), [(1, 1, Err(no()))]);
    assert!(launches(&out).is_empty());
    assert_eq!(db::threads(&c.db).unwrap(), []);
    assert_eq!(
        c.ok(Call::Draft { place: NEW }),
        Reply::Draft("fix it".into())
    );
    // The same request is a new try.
    assert_eq!(jobs(&c.call_as(2, start_in_worktree(1))).len(), 1);
    assert_eq!(c.err(Call::RemoveProject { project: P }), ErrorCode::Busy);
    c.apply(Input::Made(req(1), Err(no())));
    c.ok(Call::RemoveProject { project: P });
}

#[test]
fn a_request_that_comes_again_gets_the_same_thread() {
    let mut c = waiting();
    // The connection broke, and the window is back with another one.
    c.apply(Input::Gone(1));
    c.apply(Input::Hello(3, PROTO));
    for n in 7..=8 {
        let out = c.apply(Input::Call(Token(3, n), start_in_worktree(1)));
        assert!(out.is_empty());
    }
    let out = c.apply(made(1));
    let thread = || Ok(Reply::Thread(T));
    let mut seen = answers(&out);
    seen.retain(|(client, ..)| *client == 3);
    assert_eq!(seen, [(3, 7, thread()), (3, 8, thread())]);
    let out = c.apply(Input::Call(Token(3, 9), start_in_worktree(1)));
    assert_eq!(answers(&out), [(3, 9, thread())]);
    assert_eq!(jobs(&out), [] as [&Job; 0]);
    assert_eq!(db::threads(&c.db).unwrap().len(), 1);
}

#[test]
fn a_daemon_that_goes_down_waits_for_the_worktree() {
    let mut c = waiting();
    let out = c.apply(Input::Stop(Some(2), true));
    let refused = |o: &Out| matches!(o, Out::Send(_, m) if matches!(**m, ServerMsg::Refused { running: 1, .. }));
    assert!(out.iter().any(refused));
    c.apply(Input::Stop(None, false));
    assert!(!c.finished());
    let out = c.apply(made(1));
    assert_eq!(
        commands(&out).last(),
        Some(&&Control::Retire { interrupt: true })
    );
    assert!(!c.finished());
    c.exit();
    assert!(c.finished());
    assert_eq!(c.outcome(), Outcome::Failed(Failure::DaemonStopped));
    assert_eq!(c.current().live.pending[0].state, PendingState::NotSent);
    assert_eq!(c.row().worktree, shown("fix-it", false));

    let mut c = waiting();
    c.apply(Input::Stop(None, false));
    c.apply(Input::Made(req(1), Err(no())));
    assert!(c.finished());
}

#[test]
fn a_worktree_goes_when_its_agent_has_left() {
    let mut c = rested();
    let out = c.call_as(9, remove());
    assert_eq!(commands(&out), [&Control::Retire { interrupt: false }]);
    assert_eq!((jobs(&out).len(), answers(&out).len()), (0, 0));
    let twice = Err(CallError {
        code: ErrorCode::Busy,
        message: "This worktree is already being removed.".into(),
    });
    assert_eq!(reply(c.call_as(1, remove()), 1), twice);
    let out = c.exit();
    let job = Job::Remove {
        thread: T,
        worktree: worktree(),
        inside: vec![T],
    };
    assert_eq!(jobs(&out), [&job]);
    assert_eq!(reply(c.call_as(1, remove()), 1), twice);
    assert_eq!(c.row().worktree, shown("fix-it", false));
    // The agent changed to another branch.
    let out = c.apply(removed("other"));
    assert_eq!(answers(&out), [(1, 9, Ok(Reply::Done))]);
    assert_eq!(c.row().worktree, shown("other", true));
    assert!(c.active.is_empty());

    // It stays so in the next daemon, until there is another message.
    let mut c = Core::new(c.db, "again".into(), 3000).unwrap();
    c.apply(Input::Hello(1, PROTO));
    assert_eq!(c.row().worktree, shown("other", true));
    let out = c.call_as(1, send(2, A));
    let gone = Worktree {
        head: Head::Branch("other".into()),
        removed: true,
        ..worktree()
    };
    assert_eq!(launches(&out)[0].worktree, Some(gone));
    // It is back when somebody says so, whether an agent ever runs there or not.
    assert_eq!(c.row().worktree, shown("other", true));
    c.apply(branch("other"));
    assert_eq!(c.row().worktree, shown("other", false));
    c.exit();
    assert_eq!(c.row().worktree, shown("other", false));
}

#[test]
fn a_worktree_that_does_not_come_back_stays_removed() {
    let mut c = rested();
    c.exit();
    c.call_as(1, remove());
    c.apply(removed("fix-it"));
    c.call_as(1, send(2, A));
    c.exit();
    assert_eq!(c.row().state, State::Failed);
    assert_eq!(c.row().worktree, shown("fix-it", true));
}

#[test]
fn the_branch_is_the_one_that_the_agent_left_behind() {
    let mut c = waiting();
    c.apply(made(1));
    c.ev(begin());
    let out = c.ev(end());
    let look = Job::Head {
        thread: T,
        look: 1,
        worktree: worktree(),
    };
    assert_eq!(jobs(&out), [&look]);
    c.ok(Call::Watch);
    let out = c.apply(branch("feat/login"));
    let told = |o: &&Out| matches!(o, Out::Send(_, m) if matches!(**m, ServerMsg::Thread(_)));
    assert_eq!(out.iter().filter(told).count(), 1);
    assert_eq!(c.row().worktree, shown("feat/login", false));
    // It is the same one after the next turn, and nobody hears of it.
    assert!(c.apply(branch("feat/login")).is_empty());

    // The agent ended the turn with itself, and the thread rests in the database.
    c.exit();
    c.apply(branch("better"));
    let kept = db::worktree(&c.db, T).unwrap().1.unwrap().head;
    assert_eq!(kept, Head::Branch("better".into()));
    // What somebody saw before the removal does not bring it back.
    c.call_as(1, remove());
    c.apply(removed("better"));
    c.apply(branch("feat/login"));
    assert_eq!(c.row().worktree, shown("better", true));

    // Without a worktree there is nothing to look at.
    let mut c = done();
    c.call_as(1, send(2, A));
    c.ev(begin());
    assert_eq!(jobs(&c.ev(end())), [] as [&Job; 0]);
}

#[test]
fn an_older_look_does_not_replace_a_newer_one() {
    let mut c = rested();
    let mut look = || {
        let out = c.call_as(1, Call::Changes { thread: T });
        match jobs(&out)[..] {
            [Job::Head { look, .. }, _] => *look,
            ref other => panic!("{other:?}"),
        }
    };
    let (first, second, third) = (look(), look(), look());
    let saw = |look, name: &str| Input::Looked(T, look, Head::Branch(name.into()), true);
    c.apply(saw(second, "newer"));
    assert!(c.apply(saw(first, "older")).is_empty());
    assert_eq!(c.row().worktree, shown("newer", false));
    c.apply(saw(third, "newest"));
    assert_eq!(c.row().worktree, shown("newest", false));
}

/// It would take a thread in a worktree for one in the project itself.
#[test]
fn who_knows_nothing_of_worktrees_is_refused() {
    let mut c = empty();
    let out = c.apply(Input::Hello(3, 4));
    let refused = |o: &Out| matches!(o, Out::Send(to, m) if to[..] == [3] && matches!(**m, ServerMsg::Refused { .. }));
    assert!(out.iter().any(refused));
}

#[test]
fn a_message_that_comes_while_it_goes_brings_it_back() {
    for refused in [false, true] {
        let mut c = rested();
        c.exit();
        assert_eq!(jobs(&c.call_as(9, remove())).len(), 1);
        let out = c.call_as(1, send(2, A));
        assert!(launches(&out).is_empty() && commands(&out).is_empty());
        assert_eq!(c.row().state, State::Working);
        let input = match refused {
            true => Input::Removed(T, None, Err(no())),
            false => removed("fix-it"),
        };
        let out = c.apply(input);
        let expected = Worktree {
            removed: !refused,
            ..worktree()
        };
        assert_eq!(launches(&out)[0].worktree, Some(expected));
        assert_eq!(commands(&out).len(), 1);
        let answer = if refused { Err(no()) } else { Ok(Reply::Done) };
        assert_eq!(answers(&out), [(1, 9, answer)]);
        c.apply(branch("fix-it"));
        assert_eq!(c.row().worktree, shown("fix-it", false));
    }
}

#[test]
fn a_worktree_stays_while_somebody_works_in_it() {
    let mut c = waiting();
    c.apply(made(1));
    assert_eq!(c.err(remove()), ErrorCode::Busy);
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(Event::Background(vec!["a server".into()]));
    c.ev(end());
    assert_eq!(c.err(remove()), ErrorCode::Busy);
    c.ev(Event::Background(vec![]));

    // Its folder can be a project of its own, with other threads. One starts while the agent is on its way out.
    let mut other = Reply::Done;
    for (n, path, busy) in [
        (2, "/r--worktrees/fix-it-2", false),
        (3, "/r--worktrees/fix-it", true),
    ] {
        let project = Input::Project(Token(1, 1), Ok((path.into(), "p".into())));
        let Ok(Reply::Project(project)) = reply(c.apply(project), 1) else {
            panic!()
        };
        assert_eq!(answers(&c.call_as(9, remove())), []);
        other = c.ok(Call::Start {
            request: req(n),
            project,
            config: config(A),
            was: Prompt::default(),
            prompt: "other".into(),
            worktree: false,
            approach: None,
        });
        let out = c.exit();
        let refused = busy.then(|| (1, 9, works()));
        assert_eq!(answers(&out), Vec::from_iter(refused), "{path}");
        assert_eq!(jobs(&out).len(), usize::from(!busy));
        if !busy {
            c.apply(Input::Removed(T, None, Err(no())));
            c.call_as(1, send(9, A));
            c.ev(begin());
            c.ev(Event::Read(req(9)));
            c.ev(end());
        }
    }
    assert_eq!(c.active.len(), 2);

    // The shells of both can be there.
    let Reply::Thread(other) = other else {
        panic!()
    };
    c.apply(Input::Exit(other, crashed()));
    let out = c.call_as(9, remove());
    let [Job::Remove { inside, .. }] = jobs(&out)[..] else {
        panic!()
    };
    assert_eq!(inside.len(), 2);
    assert!(inside.contains(&T) && inside.contains(&other));
}

#[test]
fn no_shell_starts_in_a_worktree_that_goes_or_is_gone() {
    let said = |c: &mut Core| folder(c, T).unwrap().map_err(|error| error.message);
    let there = Ok("/r--worktrees/fix-it/app".into());
    let mut c = waiting();
    let unknown = folder(&mut c, T).unwrap().unwrap_err();
    assert_eq!(unknown.code, ErrorCode::NotFound);
    c = rested();
    assert_eq!(said(&mut c), there);
    c.call_as(9, remove());
    let goes = "This worktree is already being removed.";
    assert_eq!(said(&mut c), Err(goes.into()));
    c.exit();
    assert_eq!(said(&mut c), Err(goes.into()));
    c.apply(removed("fix-it"));
    let gone = "The worktree is removed. The next message brings it back.";
    assert_eq!(said(&mut c), Err(gone.into()));
    c.call_as(1, send(2, A));
    c.apply(branch("fix-it"));
    assert_eq!(said(&mut c), there);
}

#[test]
fn what_could_not_be_deleted_is_said_and_the_worktree_is_gone_all_the_same() {
    let mut c = rested();
    c.exit();
    c.call_as(9, remove());
    let out = c.apply(Input::Removed(
        T,
        Some(Head::Branch("fix-it".into())),
        Err(no()),
    ));
    assert_eq!(answers(&out), [(1, 9, Err(no()))]);
    assert_eq!(c.row().worktree, shown("fix-it", true));
}

#[test]
fn only_a_thread_with_a_worktree_can_lose_it() {
    let mut c = done();
    let error = reply(c.call_as(1, remove()), 1).unwrap_err();
    assert_eq!(error.message, "This thread has no worktree of its own.");
    assert_eq!(commands(&c.call_as(2, stop(false))), [] as [&Control; 0]);
    let gone = ThreadId(99);
    assert_eq!(
        c.err(Call::RemoveWorktree { thread: gone }),
        ErrorCode::NotFound
    );
    assert_eq!(c.err(Call::Changes { thread: gone }), ErrorCode::NotFound);
}

#[test]
fn changes_are_looked_up_where_the_thread_works() {
    let path = FilePath::Text("new".into());
    let from = Some(FilePath::Text("old".into()));
    let token = Token(1, 1);
    for (mut c, folder, worktree) in [
        (done(), "/p", None),
        (rested(), "/r--worktrees/fix-it/app", Some(worktree())),
    ] {
        let out = c.call_as(1, Call::Changes { thread: T });
        let changes = Job::Look {
            token,
            folder: folder.into(),
            worktree: worktree.clone(),
            file: None,
        };
        // With all of it, what is checked out is looked at too.
        let head = worktree.clone().map(|worktree| Job::Head {
            thread: T,
            look: c.looks,
            worktree,
        });
        assert_eq!(jobs(&out), Vec::from_iter(head.iter().chain([&changes])));
        let out = c.call_as(
            1,
            Call::Diff {
                thread: T,
                path: path.clone(),
                from: from.clone(),
            },
        );
        let diff = Job::Look {
            token,
            folder: folder.into(),
            worktree,
            file: Some((path.clone(), from.clone())),
        };
        assert_eq!(jobs(&out), [&diff]);
    }
}

#[test]
fn what_somebody_does_by_hand_shows_with_the_next_look() {
    let mut c = rested();
    c.exit();
    c.apply(branch("by-hand"));
    assert_eq!(c.row().worktree, shown("by-hand", false));
    c.call_as(1, remove());
    c.apply(removed("by-hand"));
    // Its branch is deleted, and it stays removed.
    let gone = |there| Input::Head(T, Head::Commit("abc".into()), there);
    let none = bc_proto::Worktree {
        branch: None,
        ..shown("", true).unwrap()
    };
    c.apply(gone(true));
    assert_eq!(c.row().worktree, shown("by-hand", true));
    c.apply(gone(false));
    assert_eq!(c.row().worktree, Some(none));
    let kept = db::worktree(&c.db, T).unwrap().1.unwrap().head;
    assert_eq!(kept, Head::Commit("abc".into()));
    // An agent brings it back meanwhile, so what was seen before counts no more.
    c.call_as(1, send(2, A));
    c.apply(branch("other"));
    c.apply(gone(false));
    assert_eq!(c.row().worktree, shown("other", false));
}

#[test]
fn whether_a_project_can_have_worktrees_is_looked_up_in_its_folder() {
    let mut c = done();
    let out = c.call_as(1, Call::InRepository { project: P });
    let find = Job::Find {
        token: Token(1, 1),
        folder: "/p".into(),
    };
    assert_eq!(jobs(&out), [&find]);
    let gone = ProjectId(99);
    assert_eq!(
        c.err(Call::InRepository { project: gone }),
        ErrorCode::NotFound
    );
}

#[test]
fn commands_are_looked_up_where_the_message_goes() {
    let mut c = done();
    let account = AccountId(1);
    let ask = |place| Call::Commands { account, place };
    let folder = c.row().worktree.is_some();
    for place in [Place::NewIn(P), Place::Thread(T)] {
        let out = c.call_as(1, ask(place));
        let asked = out.iter().find_map(|out| match out {
            Out::Commands(token, account, folder) => Some((*token, account.id, folder.clone())),
            _ => None,
        });
        let (token, id, at) = asked.unwrap();
        assert_eq!((token, id), (Token(1, 1), account));
        assert_eq!(at == "/p", place == Place::NewIn(P) || !folder, "{at}");
    }
    let gone = Place::NewIn(ProjectId(99));
    assert_eq!(c.err(ask(gone)), ErrorCode::NotFound);
    let account = AccountId(99);
    let place = Place::NewIn(P);
    assert_eq!(
        c.err(Call::Commands { account, place }),
        ErrorCode::NotFound
    );
}

fn told(out: &[Out]) -> impl Iterator<Item = &ServerMsg> {
    out.iter().filter_map(|out| match out {
        Out::Send(_, message) => Some(&**message),
        _ => None,
    })
}

fn edit(key: u64, parent: Option<u64>, status: Status, label: &str, detail: &str) -> Event {
    Event::Item {
        key: Key(key),
        parent: parent.map(Key),
        status,
        content: Content::Tool(Tool {
            name: "edit".into(),
            kind: ToolKind::Edit,
            label: label.into(),
            detail: detail.into(),
            note: String::new(),
            changed: None,
            outside: None,
        }),
        parts: None,
    }
}

fn place(c: &Core, edited: Edited) -> Job {
    Job::Place {
        thread: T,
        look: c.looks,
        folder: "/p".into(),
        edited,
    }
}

fn tree(name: &str) -> Option<Tree> {
    Some(Tree {
        folder: format!("/p--worktrees/{name}"),
        branch: Some(name.into()),
        gone: false,
    })
}

#[test]
fn an_edit_in_another_folder_says_where_the_agent_works() {
    let mut c = started();
    c.ev(begin());
    let now = |folder: &str| Edited::Now(folder.into());
    for (key, label, detail, folder) in [
        (1, "Edit a.rs", "~/x/src", Some("~/x/src")),
        // One look is enough for all that is in the same folder.
        (2, "Edit b.rs", "~/x/src", None),
        (3, "Edit c.rs", "", Some("")),
        (4, "Edit 2 files", "src/a.rs, /w/src/b.rs", Some("/w/src")),
        (5, "Edit 2 files", "a.rs, b.rs", Some("")),
        // This agent does not say which.
        (6, "Edit 3 files", "", None),
    ] {
        let running = c.ev(edit(key, None, Status::Running, label, detail));
        assert_eq!(jobs(&running), [] as [&Job; 0], "{label}");
        let out = c.ev(edit(key, None, Status::Done, label, detail));
        let wanted = folder.map(|folder| place(&c, now(folder)));
        assert_eq!(jobs(&out), Vec::from_iter(&wanted), "{label}");
    }
    let failed = c.ev(edit(7, None, Status::Failed, "Edit d.rs", "/z"));
    assert_eq!(jobs(&failed), [] as [&Job; 0]);
    // Of a subagent it says nothing about its thread.
    let inside = c.ev(edit(8, Some(1), Status::Done, "Edit d.rs", "/z"));
    assert_eq!(jobs(&inside), [] as [&Job; 0]);
}

#[test]
fn a_thread_shows_the_worktree_that_its_agent_went_to() {
    let mut c = started();
    c.ok(Call::Watch);
    c.ev(begin());
    let out = c.apply(Input::Placed(T, 2, tree("two")));
    assert!(told(&out).any(|m| matches!(m, ServerMsg::Thread(t) if t.elsewhere == tree("two"))));
    // An older look that took longer.
    c.apply(Input::Placed(T, 1, tree("one")));
    assert_eq!(c.row().elsewhere, tree("two"));
    c.looks = 2;
    let out = c.ev(end());
    let again = Edited::Before("/p--worktrees/two".into());
    assert_eq!(jobs(&out), [&place(&c, again)]);
    c.exit();
    let kept = db::thread(&c.db, T).unwrap().unwrap();
    assert_eq!(kept.elsewhere, tree("two"));
    c.apply(Input::Placed(T, 3, None));
    assert_eq!(c.row().elsewhere, None);
    assert_eq!(db::thread(&c.db, T).unwrap().unwrap().elsewhere, None);
}

#[test]
fn new_threads_start_where_the_person_says() {
    let mut c = done();
    c.ok(Call::Watch);
    let set = |project, worktree| Call::StartInWorktree { project, worktree };
    let here = |c: &Core| {
        let project = db::projects(&c.db, Some(P)).unwrap().pop().unwrap();
        (db::in_worktrees(&c.db).unwrap(), project.in_worktree)
    };
    assert_eq!(here(&c), (true, None));
    let out = c.call_as(1, set(None, Some(false)));
    assert!(told(&out).any(|m| *m == ServerMsg::InWorktrees(false)));
    let out = c.call_as(1, set(Some(P), Some(true)));
    assert!(told(&out).any(|m| matches!(m, ServerMsg::Project(p) if p.in_worktree == Some(true))));
    assert_eq!(here(&c), (false, Some(true)));
    c.ok(set(Some(P), None));
    c.ok(set(None, None));
    assert_eq!(here(&c), (true, None));
    let gone = Some(ProjectId(99));
    assert_eq!(c.err(set(gone, Some(true))), ErrorCode::NotFound);
}

#[test]
fn the_worktrees_are_listed_from_a_folder_that_is_there() {
    // The own one of the second can be removed.
    for (mut c, folder) in [(done(), "/p"), (rested(), "/r")] {
        let out = c.call_as(1, Call::Worktrees { thread: T });
        let list = Job::List {
            token: Token(1, 1),
            folder: folder.into(),
        };
        assert_eq!(jobs(&out), [&list]);
    }
    let mut c = done();
    let gone = ThreadId(99);
    assert_eq!(c.err(Call::Worktrees { thread: gone }), ErrorCode::NotFound);
}

#[test]
fn commands_of_a_live_agent_follow_updates_and_stay_with_its_account() {
    let mut c = done();
    let list = vec![SlashCommand {
        name: "/list".into(),
        description: "All files".into(),
        aliases: vec![],
    }];
    let ask = |account| Call::Commands {
        account,
        place: Place::Thread(T),
    };
    c.ev(Event::Commands(list.clone()));
    assert_eq!(c.ok(ask(A)), Reply::Commands(list));
    let out = c.call_as(1, ask(B));
    assert!(
        out.iter()
            .any(|o| matches!(o,Out::Commands(_,account,_) if account.id == B))
    );
    c.ev(Event::Commands(vec![]));
    assert_eq!(c.ok(ask(A)), Reply::Commands(vec![]));
}

#[test]
fn interactive_handoff_cannot_race_removal_from_another_thread() {
    let mut c = rested();
    c.db.execute(
        "UPDATE accounts SET engine='claude',data=json_set(data,'$.engine','claude') WHERE id=2",
        [],
    )
    .unwrap();
    let Reply::Thread(child) = c.ok(Call::StartFor {
        by: T,
        request: req(2),
        config: config(B),
        prompt: "check".into(),
    }) else {
        panic!()
    };
    for event in [
        begin(),
        Event::Read(req(2)),
        Event::Session(req(12).to_string()),
        end(),
    ] {
        c.apply(Input::Agent(child, event));
    }
    let call = Call::Interact {
        place: Place::Thread(child),
        config: config(B),
        worktree: false,
    };
    c.call_as(9, remove());
    assert_eq!(c.err(call.clone()), ErrorCode::Busy);
    assert!(matches!(jobs(&c.exit())[..], [Job::Remove { .. }]));
    assert_eq!(c.err(call.clone()), ErrorCode::Busy);
    c.apply(Input::Removed(T, None, Err(no())));
    assert_eq!(c.ok(call), Reply::Thread(child));
    assert_eq!(c.err(remove()), ErrorCode::Busy);
}
