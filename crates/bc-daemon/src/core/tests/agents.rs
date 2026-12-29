use super::*;

fn beside(n: u128, by: ThreadId, account: AccountId) -> Call {
    Call::StartFor {
        request: req(n),
        by,
        config: config(account),
        prompt: "look here".into(),
    }
}

fn opens(out: &[Out]) -> Option<(&str, &str, Option<&str>, bool)> {
    out.iter().find_map(|o| match o {
        Out::Start(_, s) => Some((&*s.home, &*s.cwd, s.config.mode.as_deref(), s.opens)),
        _ => None,
    })
}

#[test]
fn one_works_beside_the_other_and_opens_none_itself() {
    let mut c = empty();
    let draft = Prompt::from("for my next thread");
    c.ok(Call::SaveDraft {
        place: Place::NewIn(P),
        was: Prompt::default(),
        prompt: draft.clone().into(),
    });
    let out = c.call_as(1, start());
    assert_eq!(opens(&out), Some(("/one", "/p", None, true)));
    let out = c.call_as(1, beside(2, T, B));
    assert_eq!(opens(&out), Some(("/two", "/p", None, false)));
    let Ok(Reply::Thread(other)) = reply(out, 1) else {
        panic!()
    };
    assert_ne!(other, T);
    // The next thread of the person is as if there had been none.
    let project = db::projects(&c.db, Some(P)).unwrap().remove(0);
    assert_eq!(project.config, Some(config(A)));
    let kept = c.ok(Call::Draft {
        place: Place::NewIn(P),
    });
    assert_eq!(kept, Reply::Draft(draft.into()));
    let refused = reply(c.call_as(1, beside(3, other, B)), 1).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Denied);
    let nobody = reply(c.call_as(1, beside(3, ThreadId(999), B)), 1).unwrap_err();
    assert_eq!(nobody.code, ErrorCode::NotFound);
}

#[test]
fn no_agent_opens_one_when_the_person_turned_it_off() {
    let mut c = empty();
    c.ok(Call::Switch {
        feature: Feature::Agents,
        on: false,
        stop: false,
    });
    let out = c.call_as(1, start());
    assert_eq!(opens(&out), Some(("/one", "/p", None, false)));
    let refused = reply(c.call_as(1, beside(2, T, B)), 1).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Denied);
}

#[test]
fn another_agent_is_no_way_around_the_mode() {
    let mut c = empty();
    c.ok(start());
    c.db.execute("UPDATE threads SET mode='plan'", []).unwrap();
    let out = c.call_as(1, beside(2, T, B));
    assert_eq!(opens(&out), Some(("/two", "/p", Some("plan"), false)));
    let mut other = db::account(&c.db, B).unwrap().unwrap();
    other.engine = "other".into();
    db::store_account(&c.db, &other).unwrap();
    let refused = reply(c.call_as(1, beside(3, T, B)), 1).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Denied);
}
