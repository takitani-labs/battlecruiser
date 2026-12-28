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
