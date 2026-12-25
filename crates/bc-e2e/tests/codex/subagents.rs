use super::*;

/// The thread when its turn has ended. The list comes in a message of its own, after what it is about.
fn ended(w: &mut Window) -> Transcript {
    w.ended();
    w.open(T)
}

/// Title, status, calls and last line of each, and which one started it.
fn list(t: &Transcript) -> Vec<(&str, Status, u32, &str, Option<&str>)> {
    let title = |id| Subagent::find(&t.subagents, id).map(|s| &*s.title);
    let all = t.subagents.iter();
    all.map(|s| {
        (
            &*s.title,
            s.status,
            s.calls,
            &*s.line,
            s.parent.and_then(title),
        )
    })
    .collect()
}

/// What is in each: a call by its label.
fn inside(w: &mut Window, t: &Transcript) -> Vec<Vec<String>> {
    let words = |i: Item| match i.content {
        Content::User(prompt) => format!("asked: {}", prompt.text),
        Content::Text(text) => text,
        Content::Tool(tool) => tool.label,
        other => panic!("{other:?}"),
    };
    let all = t.subagents.iter().map(|s| w.open(s.thread()));
    all.map(|t| t.page.items.into_iter().map(words).collect())
        .collect()
}

#[test]
fn an_agent_of_codex_is_a_subagent_and_the_thread_keeps_it_without_its_conversation() {
    use Status::Done;
    let (mut home, mut w) = start("agents");
    w.ended();
    w.call(send(2, 1));
    let t = ended(&mut w);
    let all = [
        // It had one turn in each turn of the thread.
        ("count_lines", Done, 1, "Still 3.", None),
        ("list_files", Done, 2, "One file: retry.rs", None),
    ];
    assert_eq!(list(&t), all);
    // These models keep to themselves what they asked, so nothing says it.
    let words = [
        vec!["Run", "There are 3 lines.", "Still 3."],
        vec!["Run", "List files", "One file: retry.rs"],
    ];
    assert_eq!(inside(&mut w, &t), words);
    process_ended(&home, 1);

    fs::remove_dir_all(home.path(&format!("{PERSONAL}/sessions"))).unwrap();
    home.write(&format!("{PERSONAL}/fixture"), "unknown_session");
    w.call(send(3, 1));
    let lost = ended(&mut w);
    assert_eq!(outcome(&lost), &Outcome::Failed(Failure::SessionLost));
    assert_eq!(lost.subagents, t.subagents);
    home.stop(true);
    let mut cmd = home.command();
    cmd.env("BATTLECRUISER_CODEX", CODEX);
    let mut w = home.spawn(cmd);
    assert_eq!(w.open(T).subagents, t.subagents);
    assert_eq!(inside(&mut w, &t), words);
    home.stop(true);
}

#[test]
fn what_codex_asked_an_agent_shows_when_it_says_so() {
    let (mut home, mut w) = start("agents_old");
    let t = ended(&mut w);
    let said = "There are 3 lines.";
    assert_eq!(list(&t), [("Count the lines", Status::Done, 0, said, None)]);
    let words = ["asked: Count the lines", said, "asked: And the words", said];
    assert_eq!(inside(&mut w, &t), [words]);
    home.stop(true);
}

#[test]
fn agents_of_codex_stay_below_the_one_that_began_them() {
    use Status::Done;
    let (mut home, mut w) = start("agents_nested");
    w.ended();
    for n in 2..=3 {
        w.call(send(n, 1));
        w.ended();
    }
    let t = w.open(T);
    let all = [
        // It began the inner one, and later wrote to it.
        ("outer", Done, 2, "Still 3.", None),
        // The last time the thread itself wrote to it.
        ("inner", Done, 1, "Me alone: 3", Some("outer")),
    ];
    assert_eq!(list(&t), all);
    home.stop(true);
}

#[test]
fn an_agent_of_codex_that_broke_says_why() {
    let (mut home, mut w) = start("agents_fail");
    let t = ended(&mut w);
    assert_eq!(list(&t), [("broken", Status::Failed, 0, "", None)]);
    let inside = w.open(t.subagents[0].thread());
    let message = "This content is too long".into();
    assert_eq!(
        outcome(&inside),
        &Outcome::Failed(Failure::Agent { message })
    );
    assert_eq!(inside.page.items, []);
    home.stop(true);
}
