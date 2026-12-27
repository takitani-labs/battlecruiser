use super::*;
use bc_proto::{AccountId, Live, Page, Turn, TurnId};

impl StatusLine {
    pub(crate) fn counts(&self) -> bool {
        self.clock.runs()
    }

    pub(crate) fn says(&self) -> String {
        self.line.text(0)
    }
}

#[test]
fn messages_and_priority() {
    let turn = Turn {
        id: TurnId(2),
        by_agent: false,
        at: 0,
        account: Some(AccountId(1)),
        end: None,
    };
    let retry = Activity::Retrying {
        attempt: 3,
        of: 10,
        at: 8000,
        why: "Claude's API is busy".into(),
    };
    let uncounted = |at, why: &str| Activity::Retrying {
        attempt: 0,
        of: 0,
        at,
        why: why.into(),
    };
    for (activity, ask, now, text) in [
        (
            Activity::Stopping { since: 0 },
            Some(Mark::Question),
            0,
            "Stopping",
        ),
        (
            retry.clone(),
            Some(Mark::Question),
            0,
            "Claude is waiting for your answer",
        ),
        (
            retry.clone(),
            None,
            5,
            "Retrying in 8s, try 3 of 10: Claude's API is busy.",
        ),
        (
            retry.clone(),
            None,
            8000,
            "Retrying now, try 3 of 10: Claude's API is busy.",
        ),
        (uncounted(9000, " "), None, 8000, "Retrying in 1s."),
        (
            uncounted(8000, "waiting for network"),
            None,
            8000,
            "Retrying now: waiting for network.",
        ),
        (Activity::Compacting, None, 0, "Compacting the conversation"),
        (Activity::Starting, None, 0, "Claude is starting"),
        (Activity::Working, None, 252000, "Working for 4m 12s"),
    ] {
        let t = Transcript {
            page: Page {
                turns: vec![turn.clone()],
                ..Page::default()
            },
            live: Live {
                activity,
                background: vec!["server".into()],
                ..Live::default()
            },
            ..Default::default()
        };
        assert_eq!(describe(&t, "Claude", ask, None).text(now), text);
    }
    let mut t = Transcript::default();
    assert_eq!(describe(&t, "Claude", None, None), Line::Idle);
    assert_eq!(
        describe(&t, "Claude", None, Some("Next".into())).text(0),
        "Next"
    );
    assert_eq!(
        describe(&t, "Claude", Some(Mark::Approval), None),
        Line::Waiting("Claude".into(), Mark::Approval)
    );
    let says = |mark| Line::Waiting("Claude".into(), mark).text(0);
    assert_eq!(says(Mark::Approval), "Claude is waiting for your approval");
    assert_eq!(says(Mark::Question), "Claude is waiting for your answer");
    t.live.background = vec!["npm run dev".into(), "reviewer agent".into()];
    assert_eq!(
        describe(&t, "Claude", None, Some("Next".into())).text(0),
        "2 running in the background: npm run dev, reviewer agent"
    );
}

#[test]
fn only_the_stop_that_works_is_offered() {
    for (line, time, escape, stop) in [
        (Line::Stopping(10), 10009, true, None),
        (
            Line::Stopping(10),
            10010,
            true,
            Some(("Force stop", None, true)),
        ),
        (
            Line::Working(0, String::new()),
            0,
            true,
            Some(("Stop", Some("Esc"), false)),
        ),
        (
            Line::Working(0, String::new()),
            0,
            false,
            Some(("Stop", Some("Ctrl+."), false)),
        ),
        (
            Line::Background("server".into()),
            0,
            false,
            Some(("Stop", None, true)),
        ),
        (
            Line::Waiting("Claude".into(), Mark::Approval),
            0,
            false,
            None,
        ),
        (Line::Idle, 0, false, None),
    ] {
        assert_eq!(line.stop(time, escape), stop);
    }
}

#[test]
fn the_last_running_call_yields_to_an_unread_message() {
    use bc_proto::{Item, ItemId, Pending, Tool, ToolKind};
    let mut t = super::super::tests::running(Live::default());
    for (id, label, status) in [
        (5, "Read", Status::Running),
        (6, "Edit", Status::Running),
        (7, "Run", Status::Done),
    ] {
        t.page.items.push(Item {
            id: ItemId(id),
            turn: Some(TurnId(4)),
            at: 0,
            ended: None,
            status,
            content: Content::Tool(Tool {
                name: "tool".into(),
                label: label.into(),
                kind: ToolKind::Command,
                detail: String::new(),
                note: String::new(),
                changed: None,
                outside: None,
            }),
            parts: vec![],
        });
    }
    for (state, expected) in [
        (PendingState::Waiting, "Claude reads your message next"),
        (PendingState::NotSent, "Edit"),
        (PendingState::Unsure, "Edit"),
    ] {
        t.live.pending = vec![Pending {
            request: RequestId::nil(),
            prompt: Default::default(),
            state,
        }];
        for agent in ["Claude", "Kimi"] {
            assert_eq!(
                describe(&t, agent, None, None),
                Line::Working(t.page.turns[0].at, expected.replace("Claude", agent))
            );
        }
    }
}
