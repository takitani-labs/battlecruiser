use super::super::tests::{config, shell};
use super::*;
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
                assert_eq!(rows.iter().filter(|c| c.note == "current").count(), 1);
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
    for (busy, n, text) in [
        (false, 0, ""),
        (
            true,
            2,
            "Claude is working. Stop the turn or wait for it to end.",
        ),
        (false, 1, "This ends 1 thing that Claude left running."),
        (false, 2, "This ends 2 things that Claude left running."),
    ] {
        assert_eq!(note(busy, n), text);
    }
    let account = shell().accounts.remove(0);
    let mut c = config(1);
    c.model = Some("haiku".into());
    assert_eq!(
        normalize(&mut c, &account, None).unwrap(),
        "Haiku has no high effort. The next message runs on its default effort."
    );
    assert!(c.effort.is_none());
}
