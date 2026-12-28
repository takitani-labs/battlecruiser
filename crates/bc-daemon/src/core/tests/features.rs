use super::*;
use Feature::*;

fn switch(feature: Feature, on: bool) -> Call {
    Call::Switch { feature, on }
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
