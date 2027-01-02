use super::subagents::{agent, ended, markdown};
use super::*;
use bc_engine::NewPicture;

fn look(n: u8) -> Look {
    Look {
        file: Some(format!("/tmp/m{n}.png")),
        ..picture(n).into()
    }
}

/// A call that read these pictures, as the agent loop hands it over.
fn read(key: u64, parent: Option<u64>, status: Status, looks: &[Look]) -> Event {
    let parts = looks.iter().map(|look| NewPart {
        picture: Some(NewPicture::Kept(look.clone())),
        ..markdown("")
    });
    let parts = parts.chain([markdown("words beside it")]).collect();
    Event::Item {
        key: Key(key),
        parent: parent.map(Key),
        status,
        content: Content::Tool(Tool {
            name: "Read".into(),
            kind: ToolKind::Read,
            label: "Read m.png".into(),
            detail: "/tmp".into(),
            note: "image".into(),
            changed: None,
            outside: None,
        }),
        parts: Some(parts),
    }
}

/// The news about pictures in `out`, and who gets them.
fn news(out: &[Out]) -> Vec<(Vec<Client>, Albums)> {
    let all = out.iter().filter_map(|out| match out {
        Out::Send(to, message) => match message.as_ref() {
            ServerMsg::Albums(news) => Some((to.clone(), news.clone())),
            _ => None,
        },
        _ => None,
    });
    all.collect()
}

fn follow(all: &mut Vec<Album>, out: &[Out]) {
    for (_, news) in news(out) {
        news.apply(all);
    }
}

fn open(c: &mut Core, thread: ThreadId) -> Transcript {
    let Reply::Opened(t) = c.ok(Call::Open { thread }) else {
        panic!()
    };
    t
}

#[test]
fn the_viewer_still_gets_the_pictures_with_the_tab_off() {
    let mut c = started();
    let switch = |on| Call::Switch {
        stop: false,
        feature: Feature::Pictures,
        on,
    };
    c.ok(switch(false));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let mut all = vec![];
    follow(
        &mut all,
        &c.ev(read(1, None, Status::Done, &[look(1), look(2)])),
    );
    assert_eq!(all[0].looks, [look(1), look(2)]);
    c.ok(switch(true));
    assert_eq!(open(&mut c, T).albums, all);
}

#[test]
fn the_pictures_of_a_result_belong_to_its_row_and_to_the_list() {
    let mut c = started();
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let mut all = c.current().albums;
    assert_eq!(all, []);
    assert!(news(&c.ev(read(1, None, Status::Running, &[]))).is_empty());
    let out = c.ev(read(1, None, Status::Done, &[look(1), look(2)]));
    follow(&mut all, &out);
    let item = &change(&out).items[0];
    let looks: Vec<_> = item.parts.iter().map(|p| p.picture.clone()).collect();
    assert_eq!(looks, [Some(look(1)), Some(look(2)), None]);
    let Reply::Body(words) = c.ok(Call::Body {
        item: item.id,
        part: 2,
    }) else {
        panic!()
    };
    assert_eq!(words, "words beside it");
    let turn = c.current().page.turns[0].clone();
    let expected = Album {
        item: item.id,
        subagent: None,
        at: item.at,
        call: Some("Read m.png".into()),
        tool: Some("Read".into()),
        turn: Some(Heading {
            id: turn.id,
            at: turn.at,
            title: Some("/test is a command".into()),
        }),
        looks: vec![look(1), look(2)],
    };
    assert_eq!(all, [expected]);
    // The same again is no news.
    assert!(news(&c.ev(read(1, None, Status::Done, &[look(1), look(2)]))).is_empty());
    follow(&mut all, &c.ev(read(1, None, Status::Done, &[look(3)])));
    assert_eq!(all[0].looks, [look(3)]);
    assert_eq!(open(&mut c, T).albums, all);
    follow(&mut all, &c.ev(Event::Removed(Key(1))));
    assert_eq!((all, c.current().albums), (vec![], vec![]));
}

#[test]
fn what_a_person_sends_is_in_the_list_once_the_agent_read_it() {
    let mut c = done();
    let mut all = vec![];
    let prompt = Prompt {
        text: "[Image #1] [Image #2]".into(),
        pictures: vec![picture(1), picture(2)],
    };
    let message = |n, prompt: Prompt| Call::Send {
        by: None,
        thread: T,
        account: A,
        request: req(n),
        was: Prompt::default(),
        prompt,
    };
    assert!(news(&c.call_as(1, message(2, prompt.clone()))).is_empty());
    c.ev(begin());
    follow(&mut all, &c.ev(Event::Read(req(2))));
    c.ok(message(3, "and this one?".into()));
    follow(&mut all, &c.ev(Event::Read(req(3))));
    follow(&mut all, &c.ev(read(1, None, Status::Done, &[look(3)])));
    c.ev(end());
    // The agent goes on by itself.
    c.ev(Event::TurnStarted { by_agent: true });
    follow(&mut all, &c.ev(read(2, None, Status::Done, &[look(4)])));
    let calls: Vec<_> = all.iter().map(|a| a.call.as_deref()).collect();
    assert_eq!(calls, [None, Some("Read m.png"), Some("Read m.png")]);
    let titles: Vec<_> = all
        .iter()
        .map(|a| a.turn.as_ref().unwrap().title.as_deref())
        .collect();
    // The message that began the second turn had only pictures.
    assert_eq!(titles, [Some(""), Some(""), None]);
    assert_eq!(all[0].looks, [picture(1).into(), picture(2).into()]);
    assert_eq!(c.current().albums, all);
}

#[test]
fn the_pictures_of_a_subagent_are_in_its_transcript_and_in_the_list_of_the_thread() {
    look_with_subagents(Core::ev);
}

/// Nothing of it is only in the memory of a daemon.
#[test]
fn a_new_daemon_for_every_event_makes_no_difference() {
    look_with_subagents(|c, event| {
        let before = c.current();
        c.apply(Input::HandOver(9, "/next".into()));
        c.apply(left());
        let kept = serde_json::to_vec(&c.kept().unwrap().1).unwrap();
        let kept = serde_json::from_slice(&kept).unwrap();
        let db = std::mem::replace(&mut c.db, Connection::open_in_memory().unwrap());
        *c = Core::take_over(db, "/next".into(), c.now, kept).unwrap();
        c.apply(Input::Hello(1, PROTO));
        assert_eq!(open(c, T), before);
        c.ev(event)
    });
}

fn look_with_subagents(ev: fn(&mut Core, Event) -> Vec<Out>) {
    let mut c = started();
    ev(&mut c, begin());
    ev(&mut c, Event::Read(req(1)));
    ev(&mut c, agent(1, None, "outer"));
    ev(&mut c, agent(2, Some(1), "inner"));
    let looked = |key: u8, parent| read(key.into(), Some(parent), Status::Done, &[look(key)]);
    let mut all = vec![];
    follow(&mut all, &ev(&mut c, looked(3, 2)));
    // It goes on when the turn is over, and in another one.
    ev(&mut c, Event::Background(vec!["outer".into()]));
    ev(&mut c, end());
    follow(&mut all, &ev(&mut c, looked(4, 1)));
    c.ok(send(2, A));
    ev(&mut c, begin());
    ev(&mut c, Event::Read(req(2)));
    follow(&mut all, &ev(&mut c, looked(5, 1)));
    let [outer, inner] = [0, 1].map(|n| c.current().subagents[n].id);
    let entries: Vec<_> = all
        .iter()
        .map(|a| (a.subagent, a.turn.as_ref().unwrap().title.as_deref()))
        .collect();
    let first = Some("/test is a command");
    assert_eq!(
        entries,
        [
            (Some(inner), first),
            (Some(outer), first),
            (Some(outer), Some("m2"))
        ]
    );
    assert_eq!(c.current().albums, all);
    let inside = open(&mut c, ThreadId(inner.0));
    assert_eq!(inside.albums, []);
    assert_eq!(
        inside.page.items.last().unwrap().parts[0].picture,
        Some(look(3))
    );
    // With the agent goes all that it looked at.
    let out = ev(&mut c, Event::Removed(Key(1)));
    let [(_, gone)] = &news(&out)[..] else {
        panic!()
    };
    assert_eq!(gone.removed.len(), 3);
    assert_eq!(c.current().albums, []);
}

#[test]
fn only_windows_that_have_the_thread_open_hear_of_its_pictures() {
    let mut c = done();
    let heard = |out: Vec<Out>| news(&out).into_iter().flat_map(|(to, _)| to).collect();
    let look = |c: &mut Core, key| -> Vec<Client> {
        heard(c.ev(read(key, None, Status::Done, &[look(1)])))
    };
    c.ok(send(2, A));
    c.ev(begin());
    assert_eq!(look(&mut c, 1), [1]);
    c.apply(Input::Call(Token(2, 1), Call::Open { thread: T }));
    let mut both = look(&mut c, 2);
    both.sort();
    assert_eq!(both, [1, 2]);
    c.ok(Call::Close { thread: T });
    assert_eq!(look(&mut c, 3), [2]);
    c.apply(Input::Gone(2));
    assert_eq!(look(&mut c, 4), [0; 0]);
    assert_eq!(c.current().albums.len(), 4);
}

#[test]
fn what_ends_a_call_without_its_result_keeps_the_pictures_it_had() {
    let mut c = started();
    c.ev(begin());
    c.ev(read(1, None, Status::Running, &[look(1)]));
    let before = c.current().albums;
    assert_eq!(before.len(), 1);
    c.exit();
    assert_eq!(c.current().albums, before);
    let Core { db, now, .. } = c;
    let c = Core::new(db, "test".into(), now).unwrap();
    assert_eq!(c.current().albums, before);
}

#[test]
fn a_report_after_pictures_is_still_the_report() {
    let mut c = started();
    c.ev(begin());
    c.ev(agent(1, None, "outer"));
    let shown = NewPart {
        picture: Some(NewPicture::Kept(look(1))),
        ..markdown("")
    };
    let parts = vec![markdown("look"), shown, markdown("report")];
    c.ev(ended(1, Status::Done, parts));
    let call = c.current().subagents[0].id;
    let inside = open(&mut c, ThreadId(call.0));
    let last = &inside.page.items.last().unwrap().content;
    assert_eq!(last, &Content::Text("report".into()));
}
