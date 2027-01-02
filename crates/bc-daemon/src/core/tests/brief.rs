use super::*;

fn briefs(out: &[Out]) -> Vec<&BriefJob> {
    out.iter()
        .filter_map(|o| match o {
            Out::Brief(job) => Some(job),
            _ => None,
        })
        .collect()
}

fn start_with(n: u128, text: &str) -> Call {
    Call::Start {
        request: req(n),
        project: P,
        config: config(A),
        was: Prompt::default(),
        prompt: text.into(),
        worktree: false,
        approach: None,
    }
}

#[test]
fn auto_naming_and_highlights_update_on_start_and_turn_end() {
    let mut c = empty();
    let out = c.call_as(
        1,
        start_with(1, "Add auto naming and session highlights to settings"),
    );
    let jobs = briefs(&out);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].stage, 1);
    assert!(!jobs[0].want_suggestion);
    assert!(jobs[0].want_title && jobs[0].want_highlight);
    let turn = jobs[0].turn;
    assert!(turn.is_some());

    // Stage 1 arrives while the turn is still running.
    c.apply(Input::Briefed {
        thread: T,
        turn,
        stage: 1,
        suggestion_epoch: jobs[0].suggestion_epoch,
        result: BriefResult {
            suggestion: None,
            title: Some("Auto-naming and session highlights".into()),
            highlight: Some("Working on auto-naming and highlights settings".into()),
        },
    });
    let row = c.row();
    assert_eq!(row.title, "Auto-naming and session highlights");
    assert_eq!(row.highlights.len(), 1);
    assert_eq!(
        row.highlights[0].text,
        "Working on auto-naming and highlights settings"
    );

    // Turn 1 finishes: replaces the in-progress highlight for the same turn, does not overwrite title.
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(Event::Item {
        key: Key(1),
        parent: None,
        status: Status::Done,
        content: Content::Text("Added settings switches and hover tooltip.".into()),
        parts: None,
    });
    let out = c.ev(end());
    let jobs = briefs(&out);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].stage, 2);
    assert!(!jobs[0].want_title);
    assert!(jobs[0].want_highlight);
    let turn1 = jobs[0].turn;
    c.apply(Input::Briefed {
        thread: T,
        turn: turn1,
        stage: 2,
        suggestion_epoch: jobs[0].suggestion_epoch,
        result: BriefResult {
            suggestion: None,
            title: None,
            highlight: Some("Added auto-naming and highlights settings with hover tooltip".into()),
        },
    });
    let row = c.row();
    assert_eq!(row.highlights.len(), 1);
    assert_eq!(
        row.highlights[0].text,
        "Added auto-naming and highlights settings with hover tooltip"
    );

    // Turn 2 finishes: newest highlight appears first.
    c.ok(Call::Send {
        by: None,
        request: req(2),
        thread: T,
        account: A,
        was: Prompt::default(),
        prompt: "Fix tooltip spacing".into(),
    });
    c.ev(begin());
    c.ev(Event::Read(req(2)));
    c.ev(Event::Item {
        key: Key(2),
        parent: None,
        status: Status::Done,
        content: Content::Text("Adjusted spacing.".into()),
        parts: None,
    });
    let out = c.ev(end());
    let jobs = briefs(&out);
    assert_eq!(jobs.len(), 1);
    let turn2 = jobs[0].turn;
    assert_ne!(turn2, turn1);
    c.apply(Input::Briefed {
        thread: T,
        turn: turn2,
        stage: 2,
        suggestion_epoch: jobs[0].suggestion_epoch,
        result: BriefResult {
            suggestion: None,
            title: None,
            highlight: Some("Adjusted hover tooltip spacing".into()),
        },
    });
    let row = c.row();
    assert_eq!(row.highlights.len(), 2);
    assert_eq!(row.highlights[0].text, "Adjusted hover tooltip spacing");
    assert_eq!(
        row.highlights[1].text,
        "Added auto-naming and highlights settings with hover tooltip"
    );
}

#[test]
fn manual_rename_locks_title_against_auto_naming() {
    let mut c = empty();
    let out = c.call_as(1, start_with(1, "Investigate slow query in reports"));
    let turn = briefs(&out)[0].turn;

    // User renames before the in-flight brief returns.
    c.ok(Call::Rename {
        thread: T,
        title: "My custom name".into(),
    });
    c.apply(Input::Briefed {
        thread: T,
        turn,
        stage: 1,
        suggestion_epoch: briefs(&out)[0].suggestion_epoch,
        result: BriefResult {
            suggestion: None,
            title: Some("Slow query investigation".into()),
            highlight: Some("Investigating slow report query".into()),
        },
    });
    let row = c.row();
    assert_eq!(row.title, "My custom name");
    assert_eq!(row.highlights.len(), 1);
    assert_eq!(row.highlights[0].text, "Investigating slow report query");
}

#[test]
fn short_first_prompt_waits_for_turn_end_to_auto_name() {
    let mut c = empty();
    let out = c.call_as(1, start_with(1, "Continue"));
    assert!(briefs(&out).is_empty());

    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(Event::Item {
        key: Key(1),
        parent: None,
        status: Status::Done,
        content: Content::Text("Resumed fixing the database migration.".into()),
        parts: None,
    });
    let out = c.ev(end());
    let jobs = briefs(&out);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].stage, 2);
    assert!(jobs[0].want_title && jobs[0].want_highlight);
}

#[test]
fn feature_switches_control_auto_naming_and_highlights() {
    let mut c = empty();
    c.ok(Call::Switch {
        feature: Feature::AutoName,
        on: false,
        stop: false,
    });
    let out = c.call_as(1, start_with(1, "Refactor auth middleware and add tests"));
    let jobs = briefs(&out);
    assert_eq!(jobs.len(), 1);
    assert!(!jobs[0].want_title);
    assert!(jobs[0].want_highlight);

    let out = c.call_as(
        2,
        Call::Switch {
            feature: Feature::Highlights,
            on: false,
            stop: false,
        },
    );
    assert!(!out.iter().any(|o| matches!(o, Out::StopBriefs)));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(Event::Item {
        key: Key(1),
        parent: None,
        status: Status::Done,
        content: Content::Text("Done.".into()),
        parts: None,
    });
    let out = c.ev(end());
    let jobs = briefs(&out);
    assert_eq!(jobs.len(), 1);
    assert!(jobs[0].want_suggestion && !jobs[0].want_title && !jobs[0].want_highlight);
    assert_eq!(
        jobs[0].last_user_prompt,
        "Refactor auth middleware and add tests"
    );
    let out = c.call_as(
        3,
        Call::Switch {
            feature: Feature::NextPrompt,
            on: false,
            stop: false,
        },
    );
    assert!(out.iter().any(|o| matches!(o, Out::StopBriefs)));
    c.ok(send(2, A));
    c.ev(begin());
    c.ev(Event::Read(req(2)));
    assert!(briefs(&c.ev(end())).is_empty());
}

#[test]
fn highlights_cap_shown_entries_and_count_earlier_ones() {
    let mut c = empty();
    c.ok(start_with(1, "Work through many turns"));
    for i in 1..=13 {
        c.apply(Input::Briefed {
            thread: T,
            turn: None,
            stage: 2,
            suggestion_epoch: 0,
            result: BriefResult {
                suggestion: None,
                title: None,
                highlight: Some(format!("Step {i}")),
            },
        });
    }
    let row = c.row();
    assert_eq!(row.highlights.len(), 10);
    assert_eq!(row.highlights_more, 3);
    assert_eq!(row.highlights[0].text, "Step 13");
    assert_eq!(row.highlights[9].text, "Step 4");
}

fn suggested(turn: TurnId, stage: u8, suggestion_epoch: u64) -> Input {
    Input::Briefed {
        thread: T,
        turn: Some(turn),
        stage,
        suggestion_epoch,
        result: BriefResult {
            title: None,
            highlight: None,
            suggestion: Some("Run the tests".into()),
        },
    }
}

fn no_suggestion(c: &Core) {
    assert_eq!(c.row().suggestion, None);
    assert_eq!(db::thread(&c.db, T).unwrap().unwrap().suggestion, None);
}

#[test]
fn only_the_latest_finished_turn_can_suggest_a_message() {
    let mut c = done();
    let first = c.current().page.turns[0].id;
    let epoch = c.suggestion_epoch;
    c.apply(suggested(first, 1, epoch));
    no_suggestion(&c);
    c.ok(Call::Watch);
    let out = c.apply(suggested(first, 2, epoch));
    assert!(out.iter().any(|o| matches!(o, Out::Send(_, m) if matches!(m.as_ref(), ServerMsg::Thread(t) if t.suggestion.is_some()))));
    assert_eq!(
        db::threads(&c.db).unwrap()[0].suggestion,
        Some(Suggestion {
            turn: first,
            text: "Run the tests".into()
        })
    );
    c.ok(send(2, A));
    no_suggestion(&c);
    c.apply(suggested(first, 2, epoch));
    no_suggestion(&c);
    c.ev(begin());
    c.ev(Event::Read(req(2)));
    c.ev(end());
    c.apply(suggested(first, 2, epoch));
    no_suggestion(&c);
    let second = c.current().page.turns[1].id;
    c.apply(suggested(second, 2, c.suggestion_epoch));
    assert!(c.row().suggestion.is_some());
    c.ev(Event::TurnStarted { by_agent: true });
    no_suggestion(&c);
}

#[test]
fn closing_or_disabling_clears_the_suggestion_and_rejects_late_results() {
    for call in [
        close(true),
        Call::Switch {
            feature: Feature::NextPrompt,
            on: false,
            stop: false,
        },
    ] {
        let mut c = done();
        c.ok(Call::Watch);
        let turn = c.current().page.turns[0].id;
        let epoch = c.suggestion_epoch;
        c.apply(suggested(turn, 2, epoch));
        assert!(c.row().suggestion.is_some());
        let out = c.call_as(2, call);
        assert!(out.iter().any(|o| matches!(o, Out::Send(_, m) if matches!(m.as_ref(), ServerMsg::Thread(t) if t.suggestion.is_none()))));
        no_suggestion(&c);
        c.apply(suggested(turn, 2, epoch));
        no_suggestion(&c);
    }
}

#[test]
fn reopening_or_reenabling_rejects_only_the_in_flight_suggestion() {
    let next_prompt = |on| Call::Switch {
        feature: Feature::NextPrompt,
        on,
        stop: false,
    };
    for (disable, enable) in [
        (close(true), Call::ReopenThread { thread: T }),
        (next_prompt(false), next_prompt(true)),
    ] {
        let mut c = started();
        c.ev(begin());
        c.ev(Event::Read(req(1)));
        let out = c.ev(end());
        let job = briefs(&out)[0];
        assert!(job.want_suggestion);
        c.ok(disable);
        c.ok(enable);
        c.apply(Input::Briefed {
            thread: job.thread,
            turn: job.turn,
            stage: job.stage,
            suggestion_epoch: job.suggestion_epoch,
            result: BriefResult {
                title: Some("Fix retries".into()),
                highlight: Some("Fixed retries".into()),
                suggestion: Some("Run the tests".into()),
            },
        });
        no_suggestion(&c);
        assert_eq!(c.row().title, "Fix retries");
        assert_eq!(c.row().highlights[0].text, "Fixed retries");
    }
}
