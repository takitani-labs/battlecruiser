use super::*;
use Feature::*;

fn switch(feature: Feature, on: bool) -> Call {
    Call::Switch {
        feature,
        on,
        stop: false,
    }
}

#[test]
fn every_window_hears_the_whole_set_once_before_done() {
    let mut c = fresh();
    c.ok(Call::Watch);
    c.apply(Input::Call(Token(2, 1), Call::Watch));
    c.apply(Input::Hello(3, PROTO));
    for (call, off) in [
        (switch(Pictures, false), vec![Pictures]),
        (switch(Phone, false), vec![Pictures, Phone]),
        (switch(Pictures, true), vec![Phone]),
        (switch(Phone, true), vec![]),
    ] {
        let out = c.call_as(7, call.clone());
        let [Out::Send(to, news), Out::Send(who, done)] = &out[..] else {
            panic!()
        };
        assert_eq!(to.len(), 2);
        assert!(to.contains(&1) && to.contains(&2));
        assert_eq!(**news, ServerMsg::Off(off.into_iter().collect()));
        assert_eq!(who, &[1]);
        assert_eq!(
            **done,
            ServerMsg::Reply {
                id: 7,
                result: Ok(Reply::Done)
            }
        );
        let same = c.call_as(7, call);
        assert!(matches!(&same[..], [Out::Send(to, msg)] if to == who && msg == done));
    }
}

#[test]
fn a_restart_keeps_the_choices_even_for_a_feature_this_build_does_not_know() {
    let mut c = fresh();
    c.db.execute("INSERT INTO off VALUES(?)", [r#""later""#])
        .unwrap();
    c.ok(switch(Phone, false));
    c.ok(switch(Pictures, false));
    c.ok(switch(Phone, true));
    let mut c = Core::new(c.db, "next".into(), c.now).unwrap();
    c.apply(Input::Hello(1, PROTO));
    let Reply::Shell(shell) = c.ok(Call::Watch) else {
        panic!()
    };
    assert_eq!(shell.off, BTreeSet::from([Pictures]));
    c.ok(switch(Pictures, true));
    let names =
        c.db.prepare("SELECT name FROM off")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Sql<Vec<String>>>()
            .unwrap();
    assert_eq!(names, [r#""later""#]);
}

#[test]
fn without_the_tabs_nobody_asks_chrome() {
    let mut c = fresh();
    let calls = [Call::Tabs, Call::KeepTab { id: "tab".into() }];
    for on in [true, false, true] {
        for call in calls.clone() {
            let out = c.call_as(1, call.clone());
            if on {
                assert!(matches!(&out[..], [Out::Browser(Token(1, 1), _)]));
            } else {
                assert_eq!(reply(out, 1).unwrap_err().code, ErrorCode::Denied);
            }
        }
        let out = c.call_as(1, switch(BrowserTabs, !on));
        let leaves = out.iter().filter(|o| matches!(o, Out::LeaveBrowser));
        assert_eq!(leaves.count(), usize::from(on));
    }
}

#[test]
fn private_tabs_are_hidden_until_the_person_shows_them() {
    let mut c = fresh();
    for shown in [false, true, false] {
        let out = c.call_as(1, Call::Tabs);
        let [Out::Browser(_, Wish::Tabs { private })] = &out[..] else {
            panic!()
        };
        assert_eq!(*private, shown);
        c.ok(switch(HidePrivateTabs, shown));
    }
}

#[test]
fn ending_open_shells_needs_a_second_press() {
    let mut c = fresh();
    c.ok(Call::Watch);
    let off = switch(Terminal, false);
    for (n, why) in [
        (
            1,
            "1 thread has an open shell, which would end with all that runs in it.",
        ),
        (
            3,
            "3 threads have open shells, which would end with all that runs in them.",
        ),
    ] {
        c.open_shells = n;
        let out = c.call_as(7, off.clone());
        assert_eq!(out.len(), 1);
        let error = reply(out, 7).unwrap_err();
        assert_eq!(error.code, ErrorCode::Busy);
        assert_eq!(error.message, why);
        assert!(db::off(&c.db).unwrap().is_empty());
    }
    let out = c.call_as(
        7,
        Call::Switch {
            feature: Terminal,
            on: false,
            stop: true,
        },
    );
    assert!(matches!(
        out[..],
        [Out::Terminal(false), Out::Send(..), Out::Send(..)]
    ));
    assert_eq!(reply(out, 7), Ok(Reply::Done));
    let out = c.call_as(7, off);
    assert_eq!(out.len(), 1);
    assert_eq!(reply(out, 7), Ok(Reply::Done));
    assert_eq!(db::off(&c.db).unwrap(), BTreeSet::from([Terminal]));

    let mut c = Core::take_over(c.db, "next".into(), c.now, Kept::default()).unwrap();
    let out = c.apply(Input::Hello(1, PROTO));
    assert!(matches!(out.first(), Some(Out::Terminal(false))));
    assert_eq!(
        super::shells::folder(&mut c, T).unwrap().unwrap_err().code,
        ErrorCode::Gone
    );
    let out = c.call_as(8, switch(Terminal, true));
    assert!(matches!(out.first(), Some(Out::Terminal(true))));
    assert_eq!(reply(out, 8), Ok(Reply::Done));
    let out = c.call_as(9, switch(Terminal, false));
    assert!(matches!(out.first(), Some(Out::Terminal(false))));
    assert_eq!(reply(out, 9), Ok(Reply::Done));
}

#[test]
fn without_dictation_the_microphone_is_off_and_no_words_are_written_down() {
    let mut c = fresh();
    let calls = [
        Call::Listen,
        Call::Hear,
        Call::StopListening { keep: true },
        Call::WriteDown {
            samples: String::new(),
        },
        Call::Dictation,
    ];
    for on in [true, false, true] {
        for call in calls.clone() {
            let out = c.call_as(1, call.clone());
            if on {
                assert!(matches!(&out[..], [Out::Dictate(Token(1, 1), _)]));
            } else {
                assert_eq!(reply(out, 1).unwrap_err().code, ErrorCode::Denied);
            }
        }
        let out = c.call_as(1, switch(Dictation, !on));
        let leaves = out.iter().filter(|o| matches!(o, Out::LeaveMicrophone));
        assert_eq!(leaves.count(), usize::from(on));
    }
}

#[test]
fn the_chosen_program_is_kept_and_an_unknown_one_is_no_choice() {
    use bc_proto::{Dictation, Scribe};
    let chosen = |c: &mut Core| {
        let out = c.call_as(1, Call::Dictation);
        let Some(Out::Dictate(_, dictation::Wish::Found(chosen))) = out.into_iter().next() else {
            panic!()
        };
        chosen
    };
    let mut c = fresh();
    assert_eq!(chosen(&mut c), Dictation::default());
    let mine = Dictation {
        scribe: Some(Scribe::Command),
        command: "whisper $AUDIO".into(),
    };
    c.ok(Call::DictateWith(mine.clone()));
    let mut c = Core::new(c.db, "next".into(), c.now).unwrap();
    c.apply(Input::Hello(1, PROTO));
    assert_eq!(chosen(&mut c), mine);
    let out = c.call_as(1, Call::Listen);
    assert!(matches!(&out[..], [Out::Dictate(_, dictation::Wish::Listen(d))] if *d == mine));
    c.db.execute(r#"UPDATE setup SET scribe='"later"'"#, [])
        .unwrap();
    let scribe = None;
    assert_eq!(chosen(&mut c), Dictation { scribe, ..mine });
}

#[test]
fn translation_settings_persist_and_dictation_hooks_when_enabled() {
    use bc_proto::{Translation, Translator};
    let mut c = fresh();
    c.ok(Call::Watch);
    let calls = [Call::Translate { text: "oi".into() }, Call::Translation];
    for on in [true, false, true] {
        for call in calls.clone() {
            let out = c.call_as(1, call);
            if on {
                assert!(matches!(&out[..], [Out::Translate(Token(1, 1), _)]));
            } else {
                assert_eq!(reply(out, 1).unwrap_err().code, ErrorCode::Denied);
            }
        }
        c.ok(switch(Translate, !on));
    }
    c.ok(switch(Translate, true));
    let cfg = Translation {
        translator: Some(Translator::Ollama),
        ollama_url: "http://127.0.0.1:11434".into(),
        model: "gemma4:e4b".into(),
        command: "en".into(),
        target: "English".into(),
        on_dictation: true,
        on_send: true,
        keep_alive: false,
    };
    let out = c.call_as(1, Call::TranslateWith(cfg.clone()));
    assert!(out.iter().any(|o| matches!(
        o,
        Out::Send(_, msg) if matches!(**msg, ServerMsg::TranslationFlags(f) if f == cfg.flags())
    )));
    // Dictation Hear and WriteDown translate when on_dictation and Feature::Translate are on.
    assert!(matches!(
        &c.call_as(1, Call::Hear)[..],
        [Out::DictateAndTranslate(_, dictation::Wish::Hear, t)] if *t == cfg
    ));
    assert!(matches!(
        &c.call_as(1, Call::WriteDown { samples: String::new() })[..],
        [Out::DictateAndTranslate(_, dictation::Wish::WriteDown(_, _), t)] if *t == cfg
    ));
    // Turning off Feature::Translate lets dictation pass through without translating.
    c.ok(switch(Translate, false));
    assert!(matches!(
        &c.call_as(1, Call::Hear)[..],
        [Out::Dictate(_, dictation::Wish::Hear)]
    ));
    // Persists across daemon restart.
    let mut c = Core::new(c.db, "next".into(), c.now).unwrap();
    c.apply(Input::Hello(1, PROTO));
    c.ok(switch(Translate, true));
    let out = c.call_as(1, Call::Translation);
    assert!(matches!(
        &out[..],
        [Out::Translate(_, translation::Wish::Inspect(saved))] if *saved == cfg
    ));
}

#[test]
fn start_and_send_learn_once_per_request_and_respect_reply_choices() {
    let mut c = empty();
    c.ok(Call::Watch);
    let list = Call::QuickReplies { project: Some(P) };
    let changed = |out: &[Out]| {
        out.iter()
            .any(|o| matches!(o,Out::Send(_, m) if **m == ServerMsg::QuickRepliesChanged))
    };
    let change = |action| Call::QuickReply {
        norm: "go".into(),
        action,
    };
    let start = Call::Start {
        request: req(1),
        project: P,
        config: config(A),
        was: Prompt::default(),
        prompt: "Go".into(),
        worktree: false,
        approach: None,
    };
    assert!(changed(&c.call_as(1, start.clone())));
    assert!(!changed(&c.call_as(2, start)));
    assert_eq!(c.ok(list.clone()), Reply::QuickReplies(vec![]));
    let say = |n| Call::Send {
        by: None,
        request: req(n),
        thread: T,
        account: A,
        was: Prompt::default(),
        prompt: "GO!".into(),
    };
    assert!(changed(&c.call_as(3, say(2))));
    assert!(!changed(&c.call_as(4, say(2))));
    let shown = |pinned| {
        Reply::QuickReplies(vec![bc_proto::QuickReply {
            norm: "go".into(),
            text: "GO!".into(),
            pinned,
        }])
    };
    assert_eq!(c.ok(list.clone()), shown(false));
    let out = c.call_as(5, change(QuickReplyAction::Pin));
    assert!(changed(&out));
    assert_eq!(reply(out, 5), Ok(Reply::Done));
    c.ok(switch(Feature::QuickReplies, false));
    assert!(!changed(&c.call_as(6, say(3))));
    let out = c.call_as(7, change(QuickReplyAction::Unpin));
    assert!(!changed(&out));
    assert_eq!(reply(out, 7), Ok(Reply::Done));
    assert_eq!(c.ok(list.clone()), Reply::QuickReplies(vec![]));
    c.ok(switch(Feature::QuickReplies, true));
    assert_eq!(c.ok(list.clone()), shown(false));
    c.ok(change(QuickReplyAction::Pin));
    assert_eq!(c.ok(list.clone()), shown(true));
    c.ok(change(QuickReplyAction::Unpin));
    assert_eq!(c.ok(list.clone()), shown(false));
    c.ok(change(QuickReplyAction::Hide));
    c.ok(say(4));
    assert_eq!(c.ok(list), Reply::QuickReplies(vec![]));
    let count =
        c.db.query_row(
            "SELECT count FROM quick_replies WHERE norm='go' AND project=0",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap();
    assert_eq!(count, 4);
}

#[test]
fn checking_for_releases_follows_the_switch_also_at_startup() {
    let mut c = Core::new(fresh().db, "one".into(), 1).unwrap();
    let starts = |out: &[Out]| out.iter().any(|o| matches!(o, Out::Releases(true)));
    assert!(starts(&c.apply(Input::Hello(1, PROTO))));
    let off = c.call_as(1, switch(Releases, false));
    assert!(off.iter().any(|o| matches!(o, Out::Releases(false))));
    let mut c = Core::new(c.db, "two".into(), 2).unwrap();
    assert!(!starts(&c.apply(Input::Hello(1, PROTO))));
    assert!(starts(&c.call_as(1, switch(Releases, true))));
}
