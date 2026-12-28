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
    assert!(jobs[0].want_title && jobs[0].want_highlight);
    let turn = jobs[0].turn;
    assert!(turn.is_some());

    // Stage 1 arrives while the turn is still running.
    c.apply(Input::Briefed {
        thread: T,
        turn,
        stage: 1,
        result: BriefResult {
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
        result: BriefResult {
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
        result: BriefResult {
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
        result: BriefResult {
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
    assert!(out.iter().any(|o| matches!(o, Out::StopBriefs)));

    // Turning both off means no brief runs on turn end either.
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
    assert!(briefs(&out).is_empty());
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
            result: BriefResult {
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
