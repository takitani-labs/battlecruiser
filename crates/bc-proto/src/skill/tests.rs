use super::*;

const NOW: Millis = 1_000 * DAY;

fn account(id: i64, engine: &str, models: &[&str]) -> Account {
    let model = |id: &&str| serde_json::json!({"id": id, "name": id.to_uppercase(), "efforts": ["high", "max"]});
    serde_json::from_value(serde_json::json!({
        "id": id, "engine": engine, "agent": engine.to_uppercase(), "name": format!("home {id}"), "home": "/h",
        "present": true, "used": true, "models": models.iter().map(model).collect::<Vec<_>>(),
        "model": null, "effort": null, "limited_until": null,
    }))
    .unwrap()
}

fn thread(id: i64, account: i64, state: &str) -> Thread {
    serde_json::from_value(serde_json::json!({
        "id": id, "project": 1, "title": "", "state": state, "since": 0, "returned": 0, "unseen": false,
        "config": {"account": account, "model": null, "effort": null}, "worktree": null, "elsewhere": null,
        "closed": null,
    }))
    .unwrap()
}

fn setup(names: &[&str]) -> SkillSetup {
    let mut setup = Skill::Yamato.usual();
    let one = setup.lineups.remove(0);
    setup.lineups = (1..)
        .zip(names)
        .map(|(id, name)| Lineup {
            id,
            name: (*name).into(),
            ..one.clone()
        })
        .collect();
    setup
}

fn seat() -> Seat {
    Seat {
        engine: "codex".into(),
        model: Some("m".into()),
        effort: None,
        account: None,
    }
}

fn order(accounts: &[Account], threads: &[Thread]) -> Vec<i64> {
    let turns = seat().turns(accounts, threads, NOW);
    turns.iter().map(|a| a.id.0).collect()
}

fn week(percent: u8, days: i64) -> Option<Quota> {
    let renews = Some(NOW + days * DAY + DAY / 2);
    Some(Quota {
        long: Some(Used { percent, renews }),
        short: None,
    })
}

#[test]
fn a_message_names_the_skill_and_perhaps_a_line_up() {
    let setup = setup(&["Standard", "Night", "Night shift", "Ação 2"]);
    let asked = |text: &str| setup.asked(text).map(|(l, task)| (l.id, task.to_owned()));
    let some = |id, task: &str| Some((id, task.to_owned()));
    assert_eq!(asked("/yamato fix it"), some(1, "fix it"));
    assert_eq!(asked("  /yamato\nfix it\n"), some(1, "fix it\n"));
    assert_eq!(asked("/yamato"), some(1, ""));
    assert_eq!(asked("/yamato night fix it"), some(2, "fix it"));
    assert_eq!(asked("/yamato Night-Shift: fix it"), some(3, "fix it"));
    assert_eq!(asked("/yamato night shift"), some(3, ""));
    assert_eq!(asked("/yamato AÇÃO 2 fix"), some(4, "fix"));
    assert_eq!(
        asked("/yamato nightly builds fail"),
        some(1, "nightly builds fail")
    );
    for text in ["/yamatos fix", "yamato fix", "fix /yamato", "/other", ""] {
        assert_eq!(asked(text), None, "{text}");
    }
}

#[test]
fn a_setup_has_names_that_can_be_told_apart_and_somebody_for_what_it_needs() {
    assert_eq!(setup(&["Standard", "Other"]).check(), Ok(()));
    let why = |setup: SkillSetup| setup.check().unwrap_err().message;
    assert_eq!(why(setup(&[])), "A skill needs a line-up.");
    assert_eq!(why(setup(&["A", " - "])), "A line-up needs a name.");
    let twice = why(setup(&["Night shift", "night-shift"]));
    assert_eq!(twice, "There are two line-ups called night-shift.");
    let mut without = setup(&["A"]);
    without.lineups[0].seats.remove("review");
    without.lineups[0].seats.remove("final");
    assert_eq!(without.check(), Ok(()));
    without.lineups[0].seats.remove("exec");
    assert_eq!(why(without), "A has nobody for Execution.");
}

#[test]
fn the_guide_names_who_does_what_and_leaves_out_who_does_not() {
    let mut setup = setup(&["Night shift"]);
    let accounts = [account(1, "codex", &["gpt-6.3-astra"])];
    let all = setup.guide(&setup.lineups[0], &accounts);
    assert!(
        all.contains("| spec | Constructor | CODEX GPT-6.3-ASTRA at max |"),
        "{all}"
    );
    assert!(all.contains("| exec | Operator | claude opus at xhigh |"));
    assert!(all.contains("agents start yamato:night-shift:STAGE"));
    assert!(all.contains("\"Night shift\""));
    assert!(!all.contains(['{', '%']), "{all}");
    for stage in Skill::Yamato.stages() {
        assert!(all.contains(&format!("\n## {}: the {}\n", stage.id, stage.title)));
    }
    setup.lineups[0].seats.remove("review");
    let fewer = setup.guide(&setup.lineups[0], &accounts);
    assert!(!fewer.contains("Sentinel"));
    assert!(fewer.contains("Artillery"));
}

#[test]
fn what_would_be_lost_first_goes_first_while_it_has_room() {
    let with = |id, quota| Account {
        quota,
        ..account(id, "codex", &["m"])
    };
    let all = [
        with(1, week(10, 5)),
        with(2, week(80, 1)),
        with(3, week(95, 0)),
        with(4, week(70, 1)),
        with(5, None),
    ];
    // The one that nobody asked yet says how much it has after it ran. The one that is nearly empty is the last.
    assert_eq!(order(&all, &[]), [5, 4, 2, 1, 3]);
    // Two stages at work there count before the vendor says so.
    let busy = [
        thread(1, 4, "working"),
        thread(2, 4, "working"),
        thread(3, 4, "working"),
    ];
    assert_eq!(order(&all, &busy), [5, 2, 1, 3, 4]);

    let mut limited = all.clone();
    limited[4].limited_until = Some(NOW + 1);
    limited[3].limited_until = Some(NOW - 1);
    assert_eq!(order(&limited, &[]), [4, 2, 1, 3, 5]);
    // A window that is over is empty again.
    limited[2].quota = week(95, -1);
    assert_eq!(order(&limited, &[]), [4, 2, 1, 3, 5]);
}

#[test]
fn accounts_that_say_nothing_take_turns() {
    let silent = |id| Account {
        quota: Some(Quota::default()),
        ..account(id, "codex", &["m"])
    };
    let all = [silent(1), silent(2), silent(3)];
    assert_eq!(order(&all, &[]), [1, 2, 3]);
    let threads = [thread(8, 1, "idle"), thread(9, 2, "idle")];
    assert_eq!(order(&all, &threads), [3, 1, 2]);
    let threads = [
        thread(8, 1, "working"),
        thread(9, 2, "idle"),
        thread(7, 3, "idle"),
    ];
    assert_eq!(order(&all, &threads), [3, 2, 1]);
}

#[test]
fn only_an_account_in_use_with_the_model_fits() {
    let mut all = [
        account(1, "codex", &["other"]),
        account(2, "claude", &["m"]),
        account(3, "codex", &["m"]),
        account(4, "codex", &[]),
        account(5, "codex", &["m"]),
    ];
    all[4].used = None;
    assert_eq!(order(&all, &[]), [3, 4]);
    let fixed = Seat {
        account: Some(AccountId(4)),
        ..seat()
    };
    assert_eq!(fixed.turns(&all, &[], NOW).len(), 1);
    assert_eq!(fixed.who(&all), "CODEX M, as home 4");
}

#[test]
fn a_thread_from_before_works_alone_and_a_skill_goes_over_the_wire() {
    let old = thread(1, 1, "idle");
    assert_eq!(old.approach, Approach::Alone);
    assert!(
        serde_json::to_value(&old)
            .unwrap()
            .get("approach")
            .is_none()
    );
    let with = Approach::With(Skill::Yamato, 2);
    assert_eq!(
        serde_json::to_string(&with).unwrap(),
        r#"{"with":["yamato",2]}"#
    );
    let mut setup = setup(&["A", "B"]);
    assert_eq!(setup.approach(), Approach::Alone);
    setup.always = true;
    assert_eq!(setup.approach(), Approach::Alone);
    setup.on = true;
    assert_eq!(setup.approach(), Approach::With(Skill::Yamato, 1));
    assert_eq!(setup.lineup(2).unwrap().name, "B");
    assert_eq!(setup.lineup(9).unwrap().name, "A");
}
