use super::super::tests::{config, shell};
use super::*;
use crate::rank;
use bc_proto::AccountId;
use gpui::TestAppContext;

#[gpui::test]
fn choices_and_defaults(cx: &mut TestAppContext) {
    let mut shell = shell();
    shell.accounts[0].limited_until = Some(100);
    shell.threads[0].state = State::Working;
    shell.threads[1].state = State::Approval;
    let store = cx.new(|cx| Store::fake(shell, cx).0);
    store.read_with(cx, |store, _| {
        for (what, labels) in [
            (Setting::Account, vec!["client-max", "team-max"]),
            (Setting::Model, vec!["Default", "Opus 5.6", "Haiku"]),
            (Setting::Effort, vec!["Default", "low", "high"]),
        ] {
            for busy in [true, false] {
                let rows = choices(store, what, Some(&config(1)), busy, 0);
                assert_eq!(
                    rows.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(),
                    labels
                );
                assert!(rows.iter().all(|c| c.off == busy));
                assert_eq!(rows.iter().filter(|c| c.current).count(), 1);
                match what {
                    Setting::Account => assert!(
                        rows[0]
                            .detail
                            .starts_with("2 threads working, limit until ")
                    ),
                    Setting::Model => assert_eq!(rows[0].detail, "Opus 5.6"),
                    Setting::Effort => assert_eq!(rows[0].detail, "low"),
                    Setting::Mode => unreachable!(),
                }
            }
        }
        assert_eq!(
            choices(store, Setting::Account, None, false, 100)[0].detail,
            "2 threads working"
        );
    });
}

#[test]
fn picker_warnings_and_effort_fallback() {
    let working = "Claude is working. Stop the turn or wait for it to end.";
    for (busy, asks, n, text) in [
        (false, false, 0, ""),
        (true, true, 2, working),
        (
            false,
            false,
            1,
            "This ends 1 thing that Claude left running.",
        ),
        (
            false,
            false,
            2,
            "This ends 2 things that Claude left running.",
        ),
        (false, true, 0, "This drops the question from Claude."),
        (
            false,
            true,
            1,
            "This drops the question from Claude and ends 1 thing that Claude left running.",
        ),
    ] {
        assert_eq!(note("Claude", busy, asks, n), text);
    }
    let account = shell().accounts.remove(0);
    let mut c = config(1);
    c.model = Some("haiku".into());
    assert_eq!(
        normalize(&mut c, &account, "client", None).unwrap(),
        "Haiku has no high effort. The next message runs on its default effort."
    );
    assert!(c.effort.is_none());
}

#[test]
fn what_nobody_chose_is_called_by_its_name() {
    let known = shell().accounts.remove(0);
    let config = Config {
        model: None,
        effort: None,
        ..config(1)
    };
    let labels = |account: &Account, config: &Config| {
        let set = (Some(account), Some(config));
        (model_label(set.0, set.1), effort_label(set.0, set.1))
    };
    let are = |model: &str, effort: &str| (model.to_owned(), effort.to_owned());
    let is = are("Opus 5.6 (default)", "low (default)");
    assert_eq!(labels(&known, &config), is);

    // An agent that says nothing about its account: the first model is the one, and has an effort of its own.
    let mut account = Account {
        model: None,
        effort: None,
        ..known.clone()
    };
    let is = are("Opus 5.6 (default)", "Default effort");
    assert_eq!(labels(&account, &config), is);
    account.models[0].effort = Some("high".into());
    let is = are("Opus 5.6 (default)", "high (default)");
    assert_eq!(labels(&account, &config), is);
    // What is set for one model counts more than what is set for all.
    account.effort = Some("low".into());
    assert_eq!(labels(&account, &config), is);
    // The model has no such effort, so it runs at another one.
    account.models[0].effort = None;
    account.effort = Some("max".into());
    assert_eq!(labels(&account, &config).1, "Default effort");

    account.model = Some("not-in-the-list".into());
    assert_eq!(labels(&account, &config).0, "not-in-the-list (default)");
    account.models[0].efforts_later = true;
    assert_eq!(labels(&account, &config).1, "Default effort for now");
    (account.model, account.models) = (None, vec![]);
    let is = are("Default model", "Default effort for now");
    assert_eq!(labels(&account, &config), is);

    let chosen = super::super::tests::config(1);
    let is = are("Opus 5.6", "high");
    assert_eq!(labels(&known, &chosen), is);
    assert_eq!(model_label(None, Some(&chosen)), "opus");
    assert_eq!(effort_label(None, Some(&chosen)), "high");
    let nothing = (model_label(None, None), effort_label(None, None));
    assert_eq!(nothing, are("Default model", "Default effort"));
}

#[gpui::test]
fn ultracode_is_beside_the_efforts_of_the_models_that_have_it(cx: &mut TestAppContext) {
    let mut shell = shell();
    shell.accounts[0].models[0].ultracode = true;
    let account = shell.accounts[0].clone();
    let store = cx.new(|cx| Store::fake(shell, cx).0);
    let off = config(1);
    let on = Config {
        ultracode: true,
        ..off.clone()
    };
    store.read_with(cx, |store, _| {
        for (is, other, label) in [
            (&off, &on, "Turn on ultracode"),
            (&on, &off, "Turn off ultracode"),
        ] {
            let rows = choices(store, Setting::Effort, Some(is), false, 0);
            let labels: Vec<_> = rows.iter().map(|c| c.label.as_str()).collect();
            assert_eq!(labels, ["Default", "low", "high", label]);
            assert_eq!(&rows[3].value, other);
            // Another effort leaves it as it is.
            assert!(rows[..3].iter().all(|c| c.value.ultracode == is.ultracode));
            let current: Vec<_> = rows.iter().map(|c| c.current).collect();
            assert_eq!(current, [false, false, true, false]);
        }
    });
    let label = |config: &Config| effort_label(Some(&account), Some(config));
    assert_eq!(label(&off), "high");
    assert_eq!(label(&on), "high, ultracode");
    let mut default = on.clone();
    default.effort = None;
    assert_eq!(label(&default), "low, ultracode");

    let mut lacks = account.clone();
    lacks.models[0].ultracode = false;
    assert_eq!(effort_label(Some(&lacks), Some(&on)), "high");
    let mut config = on.clone();
    assert_eq!(normalize(&mut config, &account, "client", None), None);
    assert_eq!(config, on);
    assert_eq!(
        normalize(&mut config, &lacks, "client", None).unwrap(),
        "Opus 5.6 has no ultracode. The next message runs without it."
    );
    assert_eq!(config, off);
}

#[gpui::test]
fn accounts_stand_with_their_agent_and_are_found_by_either_word(cx: &mut TestAppContext) {
    let mut shell = shell();
    let claude = shell.accounts.remove(0);
    let account = |id, agent: &str, name: &str| Account {
        id: AccountId(id),
        agent: agent.into(),
        name: name.into(),
        ..claude.clone()
    };
    shell.accounts = vec![
        account(1, "Claude", "personal"),
        account(2, "Codex", "personal"),
        account(3, "Kimi", "default"),
        account(4, "Codex", "studio"),
        account(5, "Claude", "client"),
        Account {
            present: false,
            ..account(6, "Grok", "personal")
        },
    ];
    let store = cx.new(|cx| Store::fake(shell, cx).0);
    store.read_with(cx, |store, _| {
        let rows = choices(store, Setting::Account, Some(&config(1)), false, 0);
        let labels: Vec<_> = rows.iter().map(|c| c.label.to_string()).collect();
        assert_eq!(
            labels,
            [
                "Claude personal",
                "Claude client",
                "Codex personal",
                "Codex studio",
                "Kimi"
            ]
        );
        let names: Vec<_> = labels.iter().map(|l| rank::fold(l)).collect();
        for (typed, mut found) in [
            ("codex", vec![2, 3]),
            ("personal", vec![0, 2]),
            ("Codex pers", vec![2]),
            ("kimi", vec![4]),
        ] {
            let mut rows = rank::rank(typed, &names);
            rows.sort();
            found.sort();
            assert_eq!(rows, found, "{typed}");
        }
    });
}

#[gpui::test]
fn the_account_list_leaves_out_declined_and_undecided_accounts(cx: &mut TestAppContext) {
    let mut data = shell();
    data.accounts[0].used = None;
    data.accounts[1].used = Some(false);
    data.accounts[2].present = true;
    let store = cx.new(|cx| Store::fake(data, cx).0);
    store.read_with(cx, |store, _| {
        let rows = choices(store, Setting::Account, Some(&config(1)), false, 0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value.account, AccountId(3));
    });
}

#[gpui::test]
fn the_modes_of_an_agent_are_a_choice_and_never_widen_in_silence(cx: &mut TestAppContext) {
    let mut shell = shell();
    let account = &mut shell.accounts[0];
    account.mode = Some(Mode {
        name: "bypass permissions".into(),
        full: true,
    });
    account.modes = vec![ModeChoice {
        id: "auto".into(),
        name: "auto".into(),
        does: "asks at times".into(),
    }];
    let account = account.clone();
    let store = cx.new(|cx| Store::fake(shell, cx).0);
    let full = config(1);
    let auto = Config {
        mode: Some("auto".into()),
        ..full.clone()
    };
    store.read_with(cx, |store, _| {
        let rows = choices(store, Setting::Mode, Some(&auto), false, 0);
        let rows: Vec<_> = rows
            .iter()
            .map(|c| (c.label.as_str(), &c.value, c.current))
            .collect();
        assert_eq!(
            rows,
            [("bypass permissions", &full, false), ("auto", &auto, true)]
        );
    });
    let named = |account: &Account, config: &Config| {
        let mode = mode(account, config).unwrap();
        (mode.name, mode.full)
    };
    assert_eq!(named(&account, &full), ("bypass permissions".into(), true));
    assert_eq!(named(&account, &auto), ("auto".into(), false));

    let other = Account {
        mode: Some(Mode {
            name: "danger full access".into(),
            full: true,
        }),
        modes: vec![],
        ..account.clone()
    };
    // It would run with full access, whatever was chosen for another agent.
    assert_eq!(named(&other, &auto), ("danger full access".into(), true));
    let mut config = auto.clone();
    assert_eq!(normalize(&mut config, &account, "Claude", None), None);
    assert_eq!(config, auto);
    assert_eq!(
        normalize(&mut config, &other, "Codex", Some(&account)).unwrap(),
        "Codex has no auto mode. The next message runs in danger full access."
    );
    assert_eq!(config, full);
}
