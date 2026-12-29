use super::*;

fn texts(c: &mut Core, place: Place) -> Vec<String> {
    let Reply::Sent(sent) = c.ok(Call::Sent { place, after: None }) else {
        panic!()
    };
    assert_eq!(sent.more, None);
    sent.prompts.into_iter().map(|p| p.text).collect()
}

#[test]
fn a_message_can_be_had_again_from_the_moment_it_is_sent() {
    let new = Place::NewIn(P);
    let mut c = empty();
    assert_eq!(texts(&mut c, new), [""; 0]);
    c.ok(start());
    let first = "  \n  /test is a command\nmore";
    assert_eq!(texts(&mut c, new), [first]);
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ok(send(2, A));
    assert_eq!(texts(&mut c, Place::Thread(T)), ["m2", first]);
    c.ev(Event::Read(req(2)));
    assert_eq!(texts(&mut c, Place::Thread(T)), ["m2", first]);
    // Whoever took it back has it.
    c.ok(send(3, A));
    c.call_as(1, take(3));
    c.ev(Event::Unread(req(3)));
    c.ev(end());
    c.ok(close(true));
    assert_eq!(texts(&mut c, new), ["m2", first]);
    for place in [Place::Thread(ThreadId(99)), Place::NewIn(ProjectId(99))] {
        let nobody = Call::Sent { place, after: None };
        assert_eq!(c.err(nobody), ErrorCode::NotFound);
    }
}

fn keep(place: Place, text: &str, pictures: &[u8]) -> Call {
    Call::KeepUnsent {
        place,
        prompt: Prompt {
            text: text.into(),
            pictures: pictures.iter().copied().map(picture).collect(),
        },
    }
}

fn list(c: &mut Core, thread: ThreadId) -> Vec<PromptEntry> {
    let Reply::Prompts(page) = c.ok(Call::Prompts {
        thread,
        before: None,
    }) else {
        panic!()
    };
    assert!(page.more.is_none());
    page.entries
}

#[test]
fn the_first_message_takes_over_the_new_threads_unsent_prompts() {
    let mut c = empty();
    let new = Place::NewIn(P);
    assert_eq!(
        c.err(keep(Place::Thread(T), "test", &[])),
        ErrorCode::NotFound
    );
    assert_eq!(
        c.err(keep(Place::NewIn(ProjectId(90)), "test", &[])),
        ErrorCode::NotFound
    );
    for s in ["   ", "is a command", "other", "other"] {
        assert_eq!(c.ok(keep(new, s, &[])), Reply::Done);
    }
    assert_eq!(texts(&mut c, new), ["other", "is a command"]);
    let Reply::Thread(id) = c.ok(start()) else {
        panic!()
    };
    let rows = list(&mut c, id);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].unsent);
    assert_eq!(rows[0].prompt.text, "other");
    c.ok(keep(new, "newer", &[]));
    assert_eq!(texts(&mut c, new)[0], "newer");
    assert_eq!(list(&mut c, id), rows);
    let mut c = Core::new(c.db, "again".into(), 100).unwrap();
    c.apply(Input::Hello(1, PROTO));
    assert_eq!(list(&mut c, id), rows);
}

#[test]
fn a_repeated_start_takes_the_prompts_kept_since_the_first_one() {
    let mut c = empty();
    let Reply::Thread(id) = c.ok(start()) else {
        panic!()
    };
    c.ok(keep(Place::NewIn(P), "after reconnect", &[]));
    assert_eq!(c.ok(start()), Reply::Thread(id));
    let rows = list(&mut c, id);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].unsent);
    assert_eq!(rows[0].prompt.text, "after reconnect");
}

#[test]
fn project_removal_takes_its_unassigned_prompts() {
    let mut c = empty();
    c.ok(keep(Place::NewIn(P), "test", &[]));
    c.ok(Call::RemoveProject { project: P });
    assert_eq!(
        c.db.query_row("SELECT count(*) FROM unsent", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn a_larger_prompt_replaces_only_whole_words_and_all_the_pictures_in_its_place() {
    let mut c = done();
    let here = Place::Thread(T);
    c.ok(keep(Place::NewIn(P), "m2", &[]));
    c.ok(keep(here, " m2 ", &[1, 2]));
    c.ok(keep(here, "m2", &[1]));
    c.ok(keep(here, "", &[3]));
    c.ok(keep(here, "ém2 m23", &[1, 2]));
    assert_eq!(list(&mut c, T).len(), 5);
    c.ok(keep(here, "m23 (m2)!", &[3, 1]));
    let kept = list(&mut c, T);
    assert_eq!(kept.len(), 4);
    assert_eq!(kept[2].prompt.pictures, [picture(1), picture(2)]);
    c.ok(keep(here, "m2", &[]));
    c.ok(send(2, A));
    assert_eq!(list(&mut c, T), kept);
    assert_eq!(texts(&mut c, Place::NewIn(P))[0], "m2");
    c.ev(begin());
    c.ev(Event::Read(req(2)));
    let rows = list(&mut c, T);
    assert!(!rows[0].unsent);
    assert_eq!(&rows[1..], kept);
}

#[test]
fn windows_get_the_changes_before_done_even_when_the_tab_is_off() {
    let mut c = started();
    c.ok(Call::Switch {
        feature: Feature::Prompts,
        on: false,
        stop: false,
    });
    let here = Place::Thread(T);
    let mut removed = vec![];
    for text in ["one", "one two"] {
        let out = c.call_as(7, keep(here, text, &[]));
        let [Out::Send(to, news), Out::Send(_, reply)] = &out[..] else {
            panic!()
        };
        assert_eq!(to, &[1]);
        assert!(matches!(
            reply.as_ref(),
            ServerMsg::Reply {
                id: 7,
                result: Ok(Reply::Done)
            }
        ));
        let ServerMsg::Unsent(news) = news.as_ref() else {
            panic!()
        };
        assert_eq!(news.thread, T);
        assert_eq!(news.removed, removed);
        let row = news.added.clone().unwrap();
        assert_eq!(row.at, c.now);
        assert_eq!(row.prompt.text, text);
        removed = vec![row.id];
        assert_eq!(list(&mut c, T), [row]);
        assert_eq!(texts(&mut c, here)[1], text);
    }
    let out = c.call_as(
        8,
        Call::DeleteUnsent {
            thread: T,
            id: removed[0],
        },
    );
    let [Out::Send(to, news), Out::Send(_, reply)] = &out[..] else {
        panic!()
    };
    assert_eq!(to, &[1]);
    assert_eq!(
        **news,
        ServerMsg::Unsent(Unsent {
            thread: T,
            added: None,
            removed
        })
    );
    assert!(matches!(
        reply.as_ref(),
        ServerMsg::Reply {
            id: 8,
            result: Ok(Reply::Done)
        }
    ));
    assert!(list(&mut c, T).is_empty());
}
