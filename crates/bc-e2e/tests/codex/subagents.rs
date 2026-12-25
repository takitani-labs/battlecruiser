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
        ("count_lines", Done, 1, "There are 3 lines.", None),
        ("list_files", Done, 2, "One file: retry.rs", None),
        // Codex begins a turn in the same agent, and each turn is an entry.
        ("count_lines", Done, 0, "Still 3.", None),
    ];
    assert_eq!(list(&t), all);
    // These models keep to themselves what they asked, so nothing says it.
    let words = [
        vec!["Run", "There are 3 lines."],
        vec!["Run", "List files", "One file: retry.rs"],
        vec!["Still 3."],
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
    let one = |line| ("Count the lines", Status::Done, 0, line, None);
    assert_eq!(list(&t), [one("There are 3 lines."); 2]);
    let words = [
        vec!["asked: Count the lines", "There are 3 lines."],
        // The second time it was a message, which is a call of the thread.
        vec!["There are 3 lines."],
    ];
    assert_eq!(inside(&mut w, &t), words);
    home.stop(true);
}

#[test]
fn agents_of_codex_stand_below_the_one_that_told_them_something() {
    use Status::Done;
    let (mut home, mut w) = start("agents_nested");
    w.ended();
    for n in 2..=3 {
        w.call(send(n, 1));
        w.ended();
    }
    let t = w.open(T);
    let all = [
        ("outer", Done, 1, "Inner says 3.", None),
        ("inner", Done, 1, "3", Some("outer")),
        // The message, and the turn that it began.
        ("outer", Done, 2, "Still 3.", None),
        ("inner", Done, 0, "3 again", Some("outer")),
        ("inner", Done, 0, "Me alone: 3", None),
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
