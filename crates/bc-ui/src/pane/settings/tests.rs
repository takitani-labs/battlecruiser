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
                    Setting::Model => assert_eq!(rows[0].detail, "opus"),
                    Setting::Effort => assert_eq!(rows[0].detail, "low"),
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
