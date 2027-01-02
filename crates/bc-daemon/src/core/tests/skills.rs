use super::*;
use crate::core::interactive::News;

fn setup(on: bool, always: bool) -> SkillSetup {
    let mut setup = Skill::Yamato.usual();
    let other = Lineup {
        id: 2,
        name: "Night shift".into(),
        ..setup.lineups[0].clone()
    };
    setup.lineups.push(other);
    SkillSetup {
        on,
        always,
        ..setup
    }
}

fn says(n: u128, text: &str) -> Call {
    Call::Send {
        by: None,
        request: req(n),
        thread: T,
        account: A,
        was: Prompt::default(),
        prompt: text.into(),
    }
}

/// What the agent gets of one message.
fn told(c: &mut Core, n: u128, text: &str) -> String {
    let out = c.call_as(n as u64, says(n, text));
    let [Control::Message { prompt, .. }] = commands(&out).as_slice() else {
        panic!("expected one message");
    };
    prompt.text.clone()
}

fn row_of(c: &Core) -> Approach {
    db::thread(&c.db, T).unwrap().unwrap().approach
}

#[test]
fn the_person_switches_a_skill_on_and_only_windows_hear_of_it() {
    let mut c = empty();
    let Reply::Shell(shell) = c.ok(Call::Watch) else {
        panic!()
    };
    assert_eq!(shell.skills, [Skill::Yamato.usual()]);
    let set = setup(true, false);
    let out = c.call_as(9, Call::SetSkill(set.clone()));
    assert!(out.iter().any(|o| matches!(o, Out::Send(_, msg)
        if **msg == ServerMsg::Skills(vec![set.clone()]))));
    assert_eq!(db::skills(&c.db).unwrap(), std::slice::from_ref(&set));

    let mut nobody = set.clone();
    nobody.lineups[0].seats.remove("exec");
    assert_eq!(c.err(Call::SetSkill(nobody)), ErrorCode::Internal);
    assert_eq!(db::skills(&c.db).unwrap(), [set]);

    // Of a newer build, and of one that kept something else.
    c.db.execute(
        r#"UPDATE setup SET skills='[{"skill":"other","on":true},7]'"#,
        [],
    )
    .unwrap();
    assert_eq!(db::skills(&c.db).unwrap(), [Skill::Yamato.usual()]);
}

#[test]
fn a_command_reaches_the_agent_as_a_task_and_the_conversation_keeps_the_words() {
    let mut c = started();
    assert_eq!(told(&mut c, 2, "/yamato fix it"), "/yamato fix it");
    c.ok(Call::SetSkill(setup(true, false)));
    let text = told(&mut c, 3, "/yamato fix it");
    assert!(
        text.contains("agents skill yamato standard and follow"),
        "{text}"
    );
    assert!(text.ends_with("\n\nfix it"), "{text}");
    let text = told(&mut c, 4, "/yamato night shift\nfix it");
    assert!(
        text.contains("agents skill yamato night-shift and"),
        "{text}"
    );
    assert!(text.ends_with("\n\nfix it"), "{text}");
    assert!(told(&mut c, 5, "/yamato").contains("gave no task"));

    let text = told(&mut c, 6, "roda com o Yamato");
    assert!(
        text.starts_with("roda com o Yamato\n\n(Yamato is a skill"),
        "{text}"
    );
    let plain = ["fix it", "/compact", "/other yamato", "yamatos"];
    for (n, plain) in (7..).zip(plain) {
        assert_eq!(told(&mut c, n, plain), plain);
    }

    c.ev(Event::Read(req(3)));
    let t = c.current();
    let last = &t.page.items.last().unwrap().content;
    assert_eq!(*last, Content::User("/yamato fix it".into()));
    let waits: Vec<_> = t.live.pending.iter().map(|p| &*p.prompt.text).collect();
    assert!(waits.contains(&"/yamato night shift\nfix it"));
}

#[test]
fn a_thread_goes_on_with_a_skill_from_the_next_message_until_somebody_ends_it() {
    let mut c = started();
    c.ok(Call::SetSkill(setup(true, false)));
    assert_eq!(told(&mut c, 2, "fix it"), "fix it");
    let with = Approach::With(Skill::Yamato, 2);
    let out = c.call_as(
        20,
        Call::SetApproach {
            thread: T,
            approach: with,
        },
    );
    assert!(commands(&out).is_empty(), "the agent goes on as it is");
    assert_eq!(c.row().approach, with);
    assert_eq!(row_of(&c), with);
    let text = told(&mut c, 3, "fix it");
    assert!(text.starts_with("fix it\n\n(The person wants"), "{text}");
    assert!(text.contains("yamato night-shift"), "{text}");
    assert_eq!(told(&mut c, 4, "/compact"), "/compact");

    // The line-up is gone, and then the skill.
    let mut one = setup(true, false);
    one.lineups.truncate(1);
    c.ok(Call::SetSkill(one));
    assert!(told(&mut c, 5, "fix it").contains("yamato standard"));
    c.ok(Call::SetSkill(setup(false, false)));
    assert_eq!(told(&mut c, 6, "fix it"), "fix it");
    c.ok(Call::SetSkill(setup(true, false)));
    c.ok(Call::SetApproach {
        thread: T,
        approach: Approach::Alone,
    });
    assert_eq!(told(&mut c, 7, "fix it"), "fix it");
}

#[test]
fn new_threads_follow_the_settings_unless_their_person_says_otherwise() {
    let started = |always, chosen| {
        let mut c = empty();
        c.ok(Call::SetSkill(setup(true, always)));
        let mut call = start();
        if let Call::Start { approach, .. } = &mut call {
            *approach = chosen;
        }
        c.ok(call);
        row_of(&c)
    };
    let with = |id| Approach::With(Skill::Yamato, id);
    assert_eq!(started(false, None), Approach::Alone);
    assert_eq!(started(true, None), with(1));
    assert_eq!(started(true, Some(Approach::Alone)), Approach::Alone);
    assert_eq!(started(false, Some(with(2))), with(2));
}

#[test]
fn a_thread_that_an_agent_opened_never_leads_others() {
    let mut c = empty();
    c.ok(Call::SetSkill(setup(true, true)));
    c.ok(start());
    let call = Call::StartFor {
        request: req(2),
        by: T,
        config: config(B),
        prompt: "/yamato fix it".into(),
    };
    let out = c.call_as(2, call);
    let [Control::Message { prompt, .. }] = commands(&out).as_slice() else {
        panic!()
    };
    assert_eq!(prompt.text, "/yamato fix it");
    let Ok(Reply::Thread(id)) = reply(out, 2) else {
        panic!()
    };
    let one = db::thread(&c.db, id).unwrap().unwrap();
    assert_eq!(one.approach, Approach::Alone);

    c.ok(Call::Switch {
        feature: Feature::Agents,
        on: false,
        stop: false,
    });
    assert_eq!(told(&mut c, 3, "/yamato fix it"), "/yamato fix it");
}

#[test]
fn an_agent_in_a_terminal_can_open_threads_too() {
    let mut c = empty();
    let call = Call::StartInteractive {
        request: req(1),
        project: P,
        config: config(A),
        was: Prompt::default(),
        prompt: "fix it".into(),
        worktree: false,
        approach: None,
    };
    let out = c.call_as(1, call);
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Interact(T, _, start) if start.opens))
    );
    let instance = c.active[&T].live.interactive.unwrap().instance;
    c.apply(Input::Interactive(T, instance, News::Ready));
    // The running program stays as it is.
    let with = Approach::With(Skill::Yamato, 1);
    c.ok(Call::SetApproach {
        thread: T,
        approach: with,
    });
    assert_eq!(c.row().approach, with);
    assert_eq!(c.active[&T].live.interactive.unwrap().instance, instance);
}

#[test]
fn what_is_left_of_an_account_comes_with_its_turns() {
    let quota = |c: &Core| db::account(&c.db, A).unwrap().unwrap().quota;
    let used = |percent| {
        Some(Used {
            percent,
            renews: Some(9),
        })
    };
    let mut c = started();
    assert_eq!(quota(&c), None);
    let (short, long) = (used(20), used(50));
    c.ev(Event::Quota(Quota { short, long }));
    c.ev(Event::Quota(Quota {
        short: used(21),
        long: None,
    }));
    let now = Quota {
        short: used(21),
        long,
    };
    assert_eq!(quota(&c), Some(now));
    c.ev(end());
    assert_eq!(quota(&c), Some(now));
    // A scan of the homes knows nothing of it.
    let mut found = account("one");
    found.quota = None;
    c.apply(Input::Accounts(vec![found]));
    assert_eq!(quota(&c), Some(now));

    let mut c = started();
    c.ev(end());
    assert_eq!(quota(&c), Some(Quota::default()), "it ran and said nothing");
}
