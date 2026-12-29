use super::*;

fn switched() -> Core {
    let mut c = started();
    c.db.execute(
        "UPDATE accounts SET engine='other',data=json_set(data,'$.engine','other') WHERE id=2",
        [],
    )
    .unwrap();
    c.ev(Event::Session("first".into()));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(text(1, "One reply.", Status::Done));
    c.ev(end());
    c.ok(configure(B));
    c
}

fn message(out: &[Out], n: u128) -> Option<&str> {
    let commands = commands(out);
    let [
        Control::Message {
            request,
            history,
            prompt,
        },
    ] = commands.as_slice()
    else {
        panic!("{commands:?}");
    };
    assert_eq!(*request, req(n));
    assert_eq!(prompt.text, format!("m{n}"));
    history.as_deref()
}

#[test]
fn taking_back_the_first_message_leaves_the_history_for_the_next_one() {
    let mut c = switched();
    c.ok(send(2, B));
    c.ok(send(3, B));
    let out = c.exit();
    let history = message(&out, 2).unwrap();
    assert!(history.contains("One reply."));
    assert!(commands(&c.call_as(1, send(4, B))).is_empty());
    c.ok(take(3));
    c.call_as(2, take(2));
    assert_eq!(message(&c.ev(Event::Unread(req(2))), 4), Some(history));
    c.ok(send(5, B));
    c.ev(begin());
    assert_eq!(message(&c.ev(Event::Read(req(4))), 5), None);
    c.ev(Event::Read(req(5)));
    c.ev(end());
    assert_eq!(message(&c.call_as(1, send(6, B)), 6), None);
    let sent = db::sent(&c.db, Place::Thread(T), None).unwrap();
    assert_eq!(
        sent.prompts,
        ["m6", "m5", "m4", "  \n  /test is a command\nmore"].map(Prompt::from)
    );
}

#[test]
fn an_unread_turn_does_not_count_as_having_received_the_history() {
    let mut c = switched();
    c.exit();
    let out = c.call_as(1, send(2, B));
    let first = message(&out, 2).unwrap();
    let history = first
        .strip_prefix(&format!("{DEFAULT_AGENT_HINT}\n\n"))
        .unwrap();
    assert!(history.contains("One reply."));
    c.ev(Event::Session("second".into()));
    c.ok(send(3, B));
    c.ok(stop(false));
    assert!(commands(&c.ev(Event::Unread(req(2)))).is_empty());
    assert!(
        c.current()
            .live
            .pending
            .iter()
            .all(|p| p.state == PendingState::NotSent)
    );
    c.exit();
    c.active.clear();
    let out = c.call_as(1, send(4, B));
    assert_eq!(launches(&out)[0].resume.as_deref(), Some("second"));
    // The missed history still belongs to this session. The hint only goes on launch.
    assert_eq!(message(&out, 4), Some(history));
}

#[test]
fn a_reload_on_either_side_of_the_first_read_delivers_the_queue_once() {
    for just_read in [false, true] {
        let mut c = switched();
        c.exit();
        c.ok(send(2, B));
        c.ok(send(3, B));
        c.ev(begin());
        c.apply(Input::HandOver(1, "/next".into()));
        if just_read {
            assert!(commands(&c.ev(Event::Read(req(2)))).is_empty());
        }
        c.apply(left());
        let data = serde_json::to_vec(&c.kept().unwrap().1).unwrap();
        let kept = serde_json::from_slice(&data).unwrap();
        let mut c = Core::take_over(c.db, "/next".into(), c.now, kept).unwrap();
        let out = c.apply(Input::Hello(1, PROTO));
        if just_read {
            assert_eq!(message(&out, 3), None);
        } else {
            assert!(commands(&out).is_empty());
            assert_eq!(message(&c.ev(Event::Read(req(2))), 3), None);
        }
        assert!(commands(&c.ev(Event::Read(req(3)))).is_empty());
        assert!(c.current().live.pending.is_empty());
    }
}

#[test]
fn history_stops_at_a_reset_and_excludes_thinking_and_nested_messages() {
    let mut c = started();
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(text(1, "Old answer", Status::Done));
    c.ev(subagents::agent(2, None, "A task"));
    for (key, parent, content) in [
        (
            3,
            None,
            Content::Notice(Notice::Said {
                text: bc_engine::told::CLEARED.into(),
                warning: false,
            }),
        ),
        (4, Some(Key(2)), Content::Text("Nested".into())),
        (5, None, Content::Thinking("Thinking".into())),
    ] {
        c.ev(Event::Item {
            key: Key(key),
            parent,
            status: Status::Done,
            content,
            parts: None,
        });
    }
    c.ev(text(6, "New answer", Status::Done));
    let history = db::history(&c.db, T, "other", false).unwrap().unwrap();
    assert!(history.contains("New answer"));
    for excluded in ["Old answer", "/test", "Nested", "Thinking"] {
        assert!(!history.contains(excluded));
    }
}

#[test]
fn a_long_reply_keeps_its_end_and_says_what_was_left_out() {
    let mut c = started();
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let reply = "日".repeat(50_000) + "fim";
    c.ev(text(1, &reply, Status::Done));
    let history = db::history(&c.db, T, "other", false).unwrap().unwrap();
    assert!(history.contains("omitted"));
    assert!(history.contains("日fim"));
    assert!(!history.contains("/test"));
    assert!(history.len() < 33 * 1024);
}
