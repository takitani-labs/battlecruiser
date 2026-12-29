use super::subagents::{agent, markdown};
use super::*;
use crate::handover::Fd;

const FILE: &str = "/tmp/tasks/b1.output";

fn output(text: &str, file: Option<&str>) -> NewPart {
    NewPart {
        format: Format::Output,
        text: text.into(),
        total: None,
        file: file.map(str::to_owned),
        picture: None,
    }
}

/// A call of a command, with what its engine says of its output.
fn command(key: u64, parent: Option<u64>, status: Status, output: Option<NewPart>) -> Event {
    let typed = NewPart {
        format: Format::Command,
        ..self::output("make all", None)
    };
    Event::Item {
        key: Key(key),
        parent: parent.map(Key),
        status,
        content: Content::Tool(Tool {
            name: "test".into(),
            kind: ToolKind::Command,
            label: format!("Build {key}"),
            detail: "make all".into(),
            note: match status {
                Status::Running => "background",
                Status::Failed => "exit 3",
                _ => "",
            }
            .into(),
            changed: None,
            outside: None,
        }),
        parts: Some([typed].into_iter().chain(output).collect()),
    }
}

fn in_file(key: u64) -> Event {
    command(key, None, Status::Running, Some(output("", Some(FILE))))
}

fn left(key: u64) -> Event {
    Event::LeftRunning {
        key: Key(key),
        sort: Sort::Command,
    }
}

fn over(key: u64, status: Status) -> Event {
    let Event::Item {
        key,
        parent,
        content,
        ..
    } = command(key, None, status, None)
    else {
        unreachable!()
    };
    Event::Item {
        key,
        parent,
        status,
        content,
        parts: None,
    }
}

/// A turn whose agent left a command (1) running.
fn one() -> Core {
    let mut c = started();
    c.ev(begin());
    c.ev(in_file(1));
    c.ev(left(1));
    c
}

fn restarted(c: Core) -> Core {
    let mut c = Core::new(c.db, "again".into(), c.now + 1).unwrap();
    c.apply(Input::Hello(1, PROTO));
    c.ok(Call::Open { thread: T });
    c
}

fn call(c: &Core) -> Item {
    let mut items = c.current().page.items.into_iter();
    items
        .find(|i| matches!(i.content, Content::Tool(_)))
        .unwrap()
}

fn entry(c: &Core) -> Subagent {
    c.current().subagents.remove(0)
}

fn reads(out: &[Out]) -> Vec<(ItemId, &str)> {
    out.iter()
        .filter_map(|o| match o {
            Out::Read(item, path) => Some((*item, &**path)),
            _ => None,
        })
        .collect()
}

fn follows(out: &[Out]) -> Vec<(Client, Follow, Option<&str>)> {
    out.iter()
        .filter_map(|o| match o {
            Out::Follow(client, of, path) => Some((*client, *of, Some(&**path))),
            Out::Unfollow(client, of) => Some((*client, *of, None)),
            _ => None,
        })
        .collect()
}

fn printed(out: &[Out]) -> Vec<(&[Client], &Printed)> {
    out.iter()
        .filter_map(|o| match o {
            Out::Send(to, msg) => match &**msg {
                ServerMsg::Printed(news) => Some((&**to, news)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn tail(before: u64, text: &str) -> Option<Tail> {
    let text = text.into();
    Some(Tail {
        before,
        text,
        gone: false,
    })
}

fn whole(item: ItemId) -> Follow {
    Follow { item, whole: true }
}

fn news(of: Follow, text: &str) -> Printed {
    Printed {
        of,
        before: 0,
        keep: 0,
        text: text.into(),
        gone: false,
    }
}

fn said(c: &mut Core, item: ItemId, part: u32) -> String {
    let body = Call::Body { item, part };
    match reply(c.call_as(1, body), 1) {
        Ok(Reply::Body(text)) => text,
        Err(error) => error.message,
        other => panic!("{other:?}"),
    }
}

#[test]
fn it_is_an_entry_from_the_moment_it_runs_on_and_stays_one() {
    let mut c = started();
    c.ev(begin());
    c.ev(agent(2, None, "outer"));
    c.ev(in_file(1));
    assert_eq!(c.current().subagents.len(), 1, "the agent waits for it");
    c.ev(left(1));
    c.ev(command(3, Some(2), Status::Running, None));
    c.ev(Event::LeftRunning {
        key: Key(3),
        sort: Sort::Other("dream".into()),
    });
    c.ev(agent(4, None, "later"));
    let all = c.current().subagents;
    let titles: Vec<_> = all.iter().map(|s| &*s.title).collect();
    assert_eq!(titles, ["outer", "Build 1", "Build 3", "later"]);
    let expected = Subagent {
        id: all[1].id,
        work: Some(Work {
            sort: Sort::Command,
            command: "make all".into(),
            note: String::new(),
        }),
        parent: None,
        account: Some(A),
        engine: None,
        opened: None,
        title: "Build 1".into(),
        sort: "Command".into(),
        status: Status::Running,
        at: all[1].at,
        ended: None,
        calls: 0,
        line: String::new(),
    };
    assert_eq!(all[1], expected);
    assert_eq!((all[2].parent, &*all[2].sort), (Some(all[0].id), "dream"));

    c.ev(over(1, Status::Failed));
    c.apply(Input::Read(all[1].id, tail(0, "one\n  two\n\n")));
    let failed = c.current().subagents.remove(1);
    assert_eq!(failed.status, Status::Failed);
    assert_eq!(failed.work.as_ref().unwrap().note, "exit 3");
    assert_eq!(failed.line, "two");
    assert!(failed.ended.is_some());

    let c = restarted(c);
    let after = c.current().subagents;
    assert_eq!(after.len(), 4);
    assert_eq!(after[1], failed);
    assert_eq!(after[2].status, Status::Stopped);
}

#[test]
fn what_it_printed_is_kept_when_it_ends() {
    for status in [Status::Done, Status::Failed, Status::Stopped] {
        let mut c = one();
        let id = call(&c).id;
        assert_eq!(said(&mut c, id, 0), "make all");
        assert_eq!(
            said(&mut c, id, 1),
            format!("The output is still only in {FILE}")
        );
        let out = c.ev(over(1, status));
        assert_eq!(reads(&out), [(id, FILE)]);
        // Another word about it does not read it again.
        assert_eq!(reads(&c.ev(over(1, status))), []);
        assert_eq!(
            said(&mut c, id, 1),
            format!("The output is still only in {FILE}")
        );
        let out = c.apply(Input::Read(id, tail(1000, "the end")));
        let part = Part {
            format: Format::Output,
            before: 1000,
            bytes: 7,
            total: 1007,
            file: Some(FILE.into()),
            picture: None,
        };
        assert_eq!(change(&out).items[0].parts[1], part);
        assert_eq!(said(&mut c, id, 1), "the end");
        // Not a second time, and nobody can take it away.
        assert_eq!(reads(&c.ev(over(1, status))), []);
        c.apply(Input::Read(id, None));
        c.apply(Input::Read(id, tail(0, "other")));
        let mut c = restarted(c);
        assert_eq!(reads(&c.apply(Input::Tick)), []);
        assert_eq!(call(&c).parts[1], part);
        assert_eq!(
            (call(&c).status, &*said(&mut c, id, 1)),
            (status, "the end")
        );
    }
}

#[test]
fn output_that_was_gone_or_never_there_says_so() {
    let mut c = one();
    let id = call(&c).id;
    c.ev(over(1, Status::Done));
    c.apply(Input::Read(id, None));
    let lost = format!("The output is lost. It was in {FILE}");
    assert_eq!(said(&mut c, id, 1), lost);
    assert_eq!(call(&c).parts.len(), 2);
    let mut c = restarted(c);
    assert_eq!(reads(&c.apply(Input::Tick)), []);
    assert_eq!(said(&mut c, id, 1), lost);

    // Some agents name no file. They give the output with the end, or not at all.
    for (given, words) in [
        (None, "The agent gave no output."),
        (Some(output("one\ntwo", None)), "one\ntwo"),
    ] {
        let mut c = started();
        c.ev(begin());
        c.ev(command(1, None, Status::Running, None));
        c.ev(left(1));
        let id = call(&c).id;
        assert_eq!(
            said(&mut c, id, 1),
            "The agent gives no output while this runs."
        );
        let is_given = given.is_some();
        assert_eq!(reads(&c.ev(command(1, None, Status::Done, given))), []);
        assert_eq!(said(&mut c, id, 1), words);
        assert_eq!(entry(&c).line, if is_given { "two" } else { "" });
    }
    let nobody = Call::Body {
        item: ItemId(9999),
        part: 0,
    };
    assert_eq!(c.err(nobody), ErrorCode::NotFound);
    assert_eq!(said(&mut c, id, 2), "Not found.");
}

#[test]
fn a_command_that_the_agent_waits_for_is_followed_and_then_has_its_result() {
    let mut c = started();
    c.ev(begin());
    c.ev(in_file(1));
    let id = call(&c).id;
    assert_eq!(c.current().subagents, []);
    let out = c.call_as(1, Call::Follow(whole(id)));
    assert_eq!(follows(&out), [(1, whole(id), Some(FILE))]);
    let out = c.ev(command(1, None, Status::Done, Some(output("ok", None))));
    assert_eq!(follows(&out), [(1, whole(id), None)]);
    assert_eq!(reads(&out), [(id, FILE)]);
    c.apply(Input::Read(id, tail(0, "ok\n")));
    assert_eq!(said(&mut c, id, 1), "ok");
    assert_eq!(db::unkept(&c.db, None).unwrap(), []);
    // When its process is gone, nobody gives its result.
    c.ev(in_file(2));
    assert_eq!(reads(&c.exit()).len(), 1);
}

fn holds(out: &[Out]) -> Vec<(ItemId, Option<&str>)> {
    out.iter()
        .filter_map(|o| match o {
            Out::Hold(item, path) => Some((*item, Some(&**path))),
            Out::LetGo(item) => Some((*item, None)),
            _ => None,
        })
        .collect()
}

#[test]
fn what_the_agent_leaves_out_of_an_output_comes_from_the_file() {
    let whole = |text: &str| {
        let bytes = text.len() as u64;
        (text.to_owned(), 0, bytes, bytes)
    };
    let cut = NewPart {
        total: Some(9000),
        ..output("one\ntwo", None)
    };
    let elsewhere = NewPart {
        file: Some("/kept/b1.txt".into()),
        ..cut.clone()
    };
    let all = "one\ntwo\nthe last error\n";
    use Status::{Done, Failed, Stopped};
    for (status, given, found, kept, file) in [
        (
            Failed,
            output("one\ntwo", None),
            tail(0, all),
            whole(all),
            None,
        ),
        (Stopped, output("", None), tail(0, all), whole(all), None),
        (Stopped, output("", None), tail(0, ""), whole(""), None),
        (
            Done,
            cut.clone(),
            tail(900, "end"),
            ("end".into(), 900, 3, 903),
            None,
        ),
        (
            Done,
            elsewhere.clone(),
            tail(0, all),
            whole(all),
            Some("/kept/b1.txt"),
        ),
        // What the agent gives stands as long as the file has no more.
        (
            Done,
            output("one\ntwo", None),
            tail(0, "one\ntwo\n"),
            whole("one\ntwo"),
            None,
        ),
        (
            Failed,
            output("Timed out\none", None),
            tail(0, "one\n"),
            whole("Timed out\none"),
            None,
        ),
        (Failed, output("one", None), None, whole("one"), None),
        (Done, cut, None, ("one\ntwo".into(), 0, 7, 9000), None),
        (
            Done,
            elsewhere,
            None,
            ("one\ntwo".into(), 0, 7, 9000),
            Some("/kept/b1.txt"),
        ),
    ] {
        let mut c = started();
        c.ev(begin());
        c.ev(in_file(1));
        let id = call(&c).id;
        let out = c.ev(command(1, None, status, Some(given.clone())));
        assert_eq!(reads(&out), [(id, file.unwrap_or(FILE))]);
        c.apply(Input::Read(id, found));
        let part = call(&c).parts.remove(1);
        let now = (said(&mut c, id, 1), part.before, part.bytes, part.total);
        assert_eq!((now, part.file.as_deref()), (kept, file), "{given:?}");
        assert_eq!(reads(&c.ev(over(1, status))), []);
    }
    // Then nobody knows.
    let mut c = started();
    c.ev(begin());
    c.ev(in_file(1));
    let id = call(&c).id;
    c.ev(command(1, None, Stopped, Some(output("", None))));
    c.apply(Input::Read(id, None));
    assert_eq!(said(&mut c, id, 1), "The agent gave no output.");
}

#[test]
fn a_file_that_is_gone_is_not_named_when_its_end_was_kept() {
    let mut c = one();
    let id = call(&c).id;
    c.ev(over(1, Status::Done));
    let found = tail(1000, "the end").map(|tail| Tail { gone: true, ..tail });
    c.apply(Input::Read(id, found));
    let part = call(&c).parts.remove(1);
    assert_eq!((part.before, part.file), (1000, None));
}

#[test]
fn a_file_is_held_from_when_it_is_named_until_its_end_is_kept() {
    let mut c = started();
    c.ev(begin());
    let named = c.ev(in_file(1));
    let id = call(&c).id;
    assert_eq!(holds(&named), [(id, Some(FILE))]);
    assert_eq!(holds(&c.ev(in_file(1))), [], "once");
    let other = output("", Some("/tmp/tasks/other"));
    let moved = c.ev(command(1, None, Status::Running, Some(other)));
    assert_eq!(holds(&moved), [(id, Some("/tmp/tasks/other"))]);
    let ended = c.ev(command(1, None, Status::Done, Some(output("ok", None))));
    assert_eq!(holds(&ended), []);
    assert_eq!(reads(&ended), [(id, "/tmp/tasks/other")]);
    assert_eq!(holds(&c.apply(Input::Read(id, None))), [(id, None)]);
    assert_eq!(holds(&c.apply(Input::Read(id, None))), []);

    // One that is taken back is let go of too.
    c.ev(in_file(2));
    let id = c.current().page.items.last().unwrap().id;
    assert_eq!(holds(&c.ev(Event::Removed(Key(2)))), [(id, None)]);
}

#[test]
fn only_what_runs_is_followed_and_only_by_who_asked() {
    let mut c = one();
    let id = call(&c).id;
    let last = Follow {
        item: id,
        whole: false,
    };
    assert_eq!(follows(&c.ev(in_file(1))), [], "nobody looks");
    for (client, of) in [(1, whole(id)), (1, last), (2, whole(id))] {
        let out = c.apply(Input::Call(Token(client, 5), Call::Follow(of)));
        assert_eq!(follows(&out), [(client, of, Some(FILE))]);
        assert_eq!(reply(out, 5), Ok(Reply::Done));
    }
    // Asking again brings all of it again.
    let out = c.call_as(1, Call::Follow(last));
    assert_eq!(follows(&out), [(1, last, Some(FILE))]);
    assert_eq!(follows(&c.ev(in_file(1))), [], "the same file");
    let out = c.apply(Input::Printed(2, news(whole(id), "one")));
    assert_eq!(printed(&out), [(&[2][..], &news(whole(id), "one"))]);
    assert_eq!(printed(&c.apply(Input::Printed(2, news(last, "one")))), []);

    let out = c.call_as(1, Call::Unfollow(last));
    assert_eq!(follows(&out), [(1, last, None)]);
    assert_eq!(follows(&c.call_as(1, Call::Unfollow(last))), []);
    assert_eq!(printed(&c.apply(Input::Printed(1, news(last, "late")))), []);
    c.apply(Input::Gone(2));
    assert_eq!(
        printed(&c.apply(Input::Printed(2, news(whole(id), "late")))),
        []
    );

    // Another file.
    let moved = Some(output("", Some("/tmp/other")));
    let out = c.ev(command(1, None, Status::Running, moved));
    assert_eq!(follows(&out), [(1, whole(id), Some("/tmp/other"))]);
    let out = c.ev(over(1, Status::Done));
    assert_eq!(follows(&out), [(1, whole(id), None)]);
    assert_eq!(reads(&out), [(id, "/tmp/other")]);
    assert_eq!(
        printed(&c.apply(Input::Printed(1, news(whole(id), "late")))),
        []
    );
    // It is over, or no call at all, or in nobody's file.
    let text = c.ev(text(5, "words", Status::Done));
    let text = change(&text).items[0].id;
    for item in [id, text, ItemId(9999)] {
        let out = c.call_as(1, Call::Follow(whole(item)));
        assert_eq!(follows(&out), []);
        assert_eq!(reply(out, 1), Ok(Reply::Done));
    }
}

#[test]
fn the_file_can_become_known_later_and_the_call_can_go() {
    let mut c = started();
    c.ev(begin());
    c.ev(command(1, None, Status::Running, None));
    let id = call(&c).id;
    assert_eq!(follows(&c.call_as(1, Call::Follow(whole(id)))), []);
    assert_eq!(follows(&c.ev(in_file(1))), [(1, whole(id), Some(FILE))]);
    let out = c.ev(Event::Removed(Key(1)));
    assert_eq!(follows(&out), [(1, whole(id), None)]);
    assert_eq!(db::unkept(&c.db, None).unwrap(), []);
}

#[test]
fn a_file_that_is_named_while_another_is_read_is_the_one_that_is_kept() {
    let mut c = one();
    let id = call(&c).id;
    assert_eq!(reads(&c.ev(over(1, Status::Stopped))), [(id, FILE)]);
    let other = output("", Some("/tmp/tasks/other"));
    let end = command(1, None, Status::Done, Some(other));
    assert_eq!(reads(&c.ev(end)), []);
    let out = c.apply(Input::Read(id, tail(0, "wrong")));
    assert_eq!(reads(&out), [(id, "/tmp/tasks/other")]);
    c.apply(Input::Read(id, tail(0, "right")));
    assert_eq!(said(&mut c, id, 1), "right");
}

#[test]
fn an_opened_entry_is_only_the_call() {
    let mut c = one();
    let id = call(&c).id;
    let thread = entry(&c).thread();
    let Reply::Opened(mut t) = c.ok(Call::Open { thread }) else {
        panic!()
    };
    let alone = Item {
        turn: None,
        ..call(&c)
    };
    assert_eq!(t.page.items, [alone]);
    assert!(t.page.turns.is_empty() && t.page.more.is_none());
    assert_eq!(t.live.activity, Activity::Working);
    let mut sent = c.ev(over(1, Status::Done));
    sent.extend(c.apply(Input::Read(id, tail(0, "ok\n"))));
    for out in sent {
        if let Out::Send(_, msg) = out
            && let ServerMsg::Change(change) = *msg
            && change.thread == thread
        {
            t.apply(change);
        }
    }
    assert_eq!(t.page.items[0].status, Status::Done);
    assert_eq!(t.page.items[0].parts[1].bytes, 3);
    assert_eq!(c.ok(Call::Open { thread }), Reply::Opened(t));
    let older = c.ok(Call::Older {
        thread,
        before: id.0,
    });
    assert_eq!(older, Reply::Older(Page::default()));
}

#[test]
fn a_call_with_something_in_it_is_a_subagent_after_all() {
    let mut c = one();
    assert!(entry(&c).work.is_some());
    c.ev(command(2, Some(1), Status::Running, None));
    let entry = entry(&c);
    assert_eq!(
        (entry.work, entry.calls, &*entry.line),
        (None, 1, "Build 2")
    );
}

#[test]
fn work_that_the_agent_names_is_counted_once() {
    let mut c = started();
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(agent(1, None, "outer"));
    for key in 2..5 {
        c.ev(command(key, Some(1), Status::Running, None));
        c.ev(left(key));
    }
    // Claude names them in its own words.
    let names: Vec<String> = ["outer", "a", "b", "c"].map(Into::into).into();
    c.ev(Event::Background(names.clone()));
    c.ev(end());
    assert_eq!(c.current().live.background, names);
    assert_eq!(c.current().subagents.len(), 4);
}

#[test]
fn a_restart_keeps_what_the_files_still_have() {
    let mut c = started();
    c.ev(begin());
    for key in 0..3000 {
        let file = format!("/tmp/{key}.output");
        let part = Some(output("", Some(&file)));
        c.ev(command(key, None, Status::Running, part));
        if key % 2 == 0 {
            c.ev(left(key));
        }
    }
    let mut c = Core::new(c.db, "again".into(), 9).unwrap();
    let out = c.apply(Input::Hello(1, PROTO));
    let asked = reads(&out);
    assert_eq!(asked.len(), 3000);
    let mut answers: Vec<_> = (asked.into_iter())
        .map(|(id, file)| Input::Read(id, tail(0, file)))
        .collect();
    let late = answers.split_off(2990);
    c.batch(c.now, answers).unwrap();
    // The daemon can end again before the rest is read.
    let mut c = restarted(c);
    c.batch(c.now, late).unwrap();
    let all = c.current().subagents;
    assert_eq!(all.len(), 1500);
    for (n, entry) in all.iter().enumerate() {
        assert_eq!(entry.status, Status::Stopped);
        assert_eq!(entry.line, format!("/tmp/{}.output", n * 2));
    }
    assert_eq!(db::unkept(&c.db, None).unwrap(), []);
}

#[test]
fn the_next_daemon_reads_what_is_over_and_leaves_alone_what_runs() {
    let mut c = one();
    c.ev(in_file(2));
    // It is over, and the agent names its file no more.
    c.ev(in_file(3));
    let stopped = command(3, None, Status::Stopped, Some(output("", None)));
    let over_now = c.ev(stopped);
    let [(ended, _)] = reads(&over_now)[..] else {
        panic!()
    };
    let before = c.current();
    let [first, second, _] = &before.page.items[before.page.items.len() - 3..] else {
        panic!()
    };
    c.apply(Input::HandOver(9, "/next".into()));
    c.apply(Input::Left(T, super::simulation::left()));
    assert!(c.finished(), "it does not wait for the answer");
    let (_, mut kept) = c.kept().unwrap();
    // What it had open. The second one was not yet.
    kept.files = [first.id, ended]
        .map(|item| output::Left {
            item,
            path: FILE.into(),
            file: Fd::leave(std::fs::File::open("/dev/null").unwrap()),
        })
        .into();
    let kept = serde_json::from_slice(&serde_json::to_vec(&kept).unwrap()).unwrap();
    let mut c = Core::take_over(c.db, "/next".into(), c.now, kept).unwrap();
    let out = c.apply(Input::Hello(1, PROTO));
    assert_eq!(reads(&out), [(ended, FILE)]);
    assert_eq!(holds(&out), [(second.id, Some(FILE))]);
    let taken = out.iter().filter(|o| matches!(o, Out::TakeFile(_)));
    assert_eq!(taken.count(), 2);
    assert_eq!(c.current(), before);

    // It has not forgotten that the agent does not wait for this one.
    c.ev(command(1, None, Status::Running, None));
    let id = call(&c).id;
    let nothing = "The agent gives no output while this runs.";
    assert_eq!(said(&mut c, id, 1), nothing);
    c.ev(in_file(1));
    assert_eq!(reads(&c.ev(over(1, Status::Done))), [(id, FILE)]);
    c.apply(Input::Read(id, tail(0, "ok\n")));
    assert_eq!(entry(&c).line, "ok");
}

#[test]
fn a_new_build_waits_for_the_output_of_what_is_over() {
    let mut c = one();
    let id = call(&c).id;
    c.ev(Event::Read(req(1)));
    assert_eq!(reads(&c.ev(over(1, Status::Done))), [(id, FILE)]);
    c.ev(end());
    let newer = || Input::Newer("/next".into());
    c.batch(c.now, vec![Input::Gone(1), Input::Gone(2), newer()])
        .unwrap();
    assert!(!c.stopping);
    c.batch(c.now, vec![Input::Read(id, tail(0, "ok")), newer()])
        .unwrap();
    assert!(c.stopping);
}

#[test]
fn a_stop_waits_for_the_output_but_not_for_ever() {
    for hangs in [false, true] {
        let mut c = one();
        let id = call(&c).id;
        // Its program can still print until the agent is gone.
        assert_eq!(reads(&c.apply(Input::Stop(None, false))), []);
        assert_eq!(reads(&c.exit()), [(id, FILE)]);
        assert!(!c.finished());
        c.apply(match hangs {
            true => Input::Deadline,
            false => Input::Read(id, tail(0, "ok")),
        });
        assert!(c.finished());
        let mut c = restarted(c);
        let expected = if hangs {
            "The output is still only in /tmp/tasks/b1.output"
        } else {
            "ok"
        };
        assert_eq!(said(&mut c, id, 1), expected);
    }
}

#[test]
fn a_call_that_cannot_be_read_does_not_keep_the_daemon_from_starting() {
    for table in [
        "items SET content='{\"new_kind\":1}'",
        "threads SET outcome_state='\"new\"'",
    ] {
        let mut c = one();
        c.ev(in_file(2));
        let id = call(&c).id;
        c.db.execute(&format!("UPDATE {table}"), []).unwrap();
        let mut c = Core::new(c.db, "again".into(), 9).unwrap();
        for id in [id, ItemId(9999)] {
            c.apply(Input::Read(id, tail(0, "ok")));
        }
    }
}

#[test]
fn a_report_is_no_output() {
    let mut c = started();
    c.ev(begin());
    c.ev(agent(1, None, "outer"));
    let done = super::subagents::ended(1, Status::Done, vec![markdown("look"), markdown("ok")]);
    assert_eq!(reads(&c.ev(done)), []);
    assert_eq!(entry(&c).line, "ok");
}
