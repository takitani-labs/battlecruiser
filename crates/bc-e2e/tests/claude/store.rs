use super::*;
use bc_ui::link::Daemon;
use bc_ui::store::{Conversation, Link, Store};
use gpui::{AppContext as _, Entity, TestAppContext};
use std::time::Duration;

// GPUI's clock drives batching. The socket and the child processes run in real time.
fn wait(cx: &mut TestAppContext, mut ready: impl FnMut(&mut TestAppContext) -> bool) {
    until(WAIT, || {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        ready(cx).then_some(())
    });
}

fn load_all(open: &Entity<Conversation>, cx: &mut TestAppContext) -> usize {
    let mut pages = 0;
    let more = |cx: &mut TestAppContext| {
        open.read_with(cx, |open, _| open.transcript().unwrap().page.more)
    };
    while let Some(before) = more(cx) {
        open.update(cx, |open, cx| open.load_older(cx));
        wait(cx, |cx| more(cx).is_none_or(|next| next < before));
        pages += 1;
    }
    pages
}

fn compare(
    home: &Home,
    store: &Entity<Store>,
    open: &[Entity<Conversation>],
    cx: &mut TestAppContext,
) {
    let mut reader = home.window();
    let mut fresh = shell(&mut reader);
    fresh.accounts.sort_by_key(|a| a.id);
    fresh.projects.sort_by_key(|p| p.id);
    fresh.threads.sort_by_key(|t| t.id);
    let snapshot = store.read_with(cx, |s, _| {
        let mut threads: Vec<_> = s.threads().cloned().collect();
        threads.sort_by_key(|t| t.id);
        Shell {
            off: Feature::ALL
                .iter()
                .copied()
                .filter(|&f| !s.has(f))
                .collect(),
            translation: s.translation(),
            releases: s.releases().to_vec(),
            search: s.search(),
            in_worktrees: s.in_worktrees(),
            accounts: s.accounts().cloned().collect(),
            projects: s.projects().cloned().collect(),
            threads,
            interrupted: s.interrupted().map(|t| t.id).collect(),
            links_inbox: s.links_inbox(),
            skills: s.skills().to_vec(),
        }
    });
    assert_eq!(snapshot, fresh);
    for conversation in open {
        let thread = conversation.read_with(cx, |c, _| c.thread());
        let mut expected = reader.open(thread);
        while let Some(before) = expected.page.more {
            let Reply::Older(older) = reader.call(Call::Older { thread, before }) else {
                panic!()
            };
            expected.prepend(older);
        }
        conversation.read_with(cx, |c, _| {
            assert!(
                c.transcript() == Some(&expected),
                "conversation {thread:?} diverged from Open"
            );
        });
    }
}

#[gpui::test]
fn real_store_matches_fresh_snapshots_across_pages_and_a_reconnect(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut home = accounts("usage_limit", "question");
    let mut w = launch(&mut home);
    let socket = home.path("state/socket");
    let store = cx.new(|cx| {
        Store::new(
            Daemon {
                socket,
                program: None,
                asks: true,
                remote: None,
            },
            cx,
        )
    });
    wait(cx, |cx| store.read_with(cx, |s, _| s.is_known()));
    let project = w.project(&home);
    w.start(&home);
    w.ended();
    // A large user item puts each of these turns on its own page.
    let mut said = vec!["m1".to_owned()];
    for n in 2..=4 {
        let text = n.to_string().repeat(1024 * 1024);
        said.push(text.clone());
        w.call(Call::Send {
            by: None,
            thread: T,
            account: AccountId(1),
            request: RequestId::from_u128(n),
            was: Prompt::default(),
            prompt: text.into(),
        });
        w.ended();
    }
    let first = store.update(cx, |s, cx| s.conversation(T, cx));
    wait(cx, |cx| {
        first.read_with(cx, |c, _| c.transcript().is_some())
    });
    assert_eq!(load_all(&first, cx), 3);
    first.read_with(cx, |c, _| {
        assert!(users(c.transcript().unwrap()) == said);
    });

    let Reply::Thread(second) = w.call(Call::Start {
        request: RequestId::new_v4(),
        project,
        config: config(2),
        was: Prompt::default(),
        prompt: "Ask me".into(),
        worktree: false,
        approach: None,
    }) else {
        panic!()
    };
    let question = store.update(cx, |s, cx| s.conversation(second, cx));
    wait(cx, |cx| {
        question.read_with(cx, |c, _| {
            c.transcript().is_some_and(|t| !t.live.asks.is_empty())
        })
    });
    let open = [first, question];
    compare(&home, &store, &open, cx);
    let ask = open[1].read_with(cx, |c, _| c.transcript().unwrap().live.asks[0].id);
    drop(store.update(cx, |s, _| {
        s.call(Call::Answer {
            thread: second,
            ask,
            answer: Answer::Choices(vec![vec!["Spaces".into()]]),
        })
    }));
    wait(cx, |cx| {
        open[1].read_with(cx, |c, _| {
            c.transcript().is_some_and(|t| {
                t.live.asks.is_empty() && t.page.turns.last().is_some_and(|t| t.end.is_some())
            })
        })
    });
    compare(&home, &store, &open, cx);

    home.stop(true);
    wait(cx, |cx| {
        store.read_with(cx, |s, _| matches!(s.link(), Link::Down(_)))
    });
    let mut w = launch(&mut home);
    w.call(Call::Rename {
        thread: second,
        title: "While offline".into(),
    });
    wait(cx, |cx| {
        store.read_with(cx, |s, _| {
            s.link() == &Link::Online
                && s.thread(second).is_some_and(|t| t.title == "While offline")
        }) && open[0].read_with(cx, |c, _| {
            c.transcript().is_some_and(|t| t.page.more.is_some())
        })
    });
    assert_eq!(load_all(&open[0], cx), 3);
    home.write(&format!("{SECOND}/fixture"), "background_command_wakes");
    w.call(Call::Send {
        by: None,
        thread: second,
        account: AccountId(2),
        request: RequestId::new_v4(),
        was: Prompt::default(),
        prompt: "Start work".into(),
    });
    wait(cx, |cx| {
        open[1].read_with(cx, |c, _| {
            c.transcript().is_some_and(|t| {
                let work = t.subagents.first().is_some_and(|work| work.ended.is_some());
                let turns = &t.page.turns;
                work && turns.len() == 3 && turns[2].by_agent && turns[2].end.is_some()
            })
        })
    });
    compare(&home, &store, &open, cx);
    home.stop(true);
}
