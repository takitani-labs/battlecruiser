use super::*;
use crate::keys::{Back, Find};
use gpui::SharedString;

fn text(id: i64, turn: Option<i64>, content: Content) -> Item {
    Item {
        id: ItemId(id),
        turn: turn.map(TurnId),
        status: Status::Done,
        ..item(content)
    }
}

fn says(id: i64, turn: i64, words: &str) -> Item {
    text(id, Some(turn), Content::Text(words.into()))
}

fn asks(id: i64, turn: i64, words: &str) -> Item {
    text(id, Some(turn), Content::User(words.into()))
}

fn runs(id: i64, turn: i64, command: &str) -> Item {
    let Content::Tool(tool) = call().content else {
        unreachable!()
    };
    let detail = command.into();
    let mut item = text(id, Some(turn), Content::Tool(Tool { detail, ..tool }));
    item.parts = vec![part(Format::Output, "x")];
    item
}

fn turn(id: i64) -> Turn {
    let end = End {
        at: 12,
        outcome: Outcome::Completed,
    };
    Turn {
        id: TurnId(id),
        end: Some(end),
        ..data("").page.turns.remove(0)
    }
}

fn thread(turns: Vec<Turn>, items: Vec<Item>) -> proto::Transcript {
    proto::Transcript {
        page: Page {
            turns,
            items,
            more: None,
        },
        ..Default::default()
    }
}

impl Fixture {
    /// As with Ctrl+F from the transcript.
    fn find(&self, words: &str, cx: &mut VisualTestContext) {
        self.view
            .update_in(cx, |v, window, cx| v.find(false, window, cx));
        cx.run_until_parked();
        if !words.is_empty() {
            cx.simulate_input(words);
            cx.run_until_parked();
        }
    }

    /// What the bar says.
    fn says(&self, cx: &VisualTestContext) -> Option<SharedString> {
        self.view.read_with(cx, |v, _| v.found_words())
    }

    fn is_said(&self, words: &str, cx: &mut VisualTestContext) {
        assert_eq!(self.says(cx).as_deref(), Some(words));
        let drawn: &'static str = format!("found {words}").leak();
        assert!(cx.debug_bounds(drawn).is_some(), "{words} is not drawn");
    }

    /// The row with the match where the person is, and what is marked there. It has to be in sight, below the bar.
    fn here(&self, cx: &mut VisualTestContext) -> (Key, String) {
        cx.run_until_parked();
        self.view.read_with(cx, |v, _| {
            let mut rows = v.rows.iter().enumerate();
            let marked = rows.find(|(ix, _)| !v.marks(*ix).here.is_empty());
            let (ix, row) = marked.expect("a mark");
            let view = v.list.viewport_bounds();
            let place = v.marks(ix).here;
            let bounds = v.list.bounds_for_item(ix).expect("a row in sight");
            let line = v.frame.line(row.key, place.start);
            let (top, height) = line.unwrap_or((bounds.top(), bounds.size.height));
            assert!(top >= view.top() + px(48.), "{:?} is covered", row.key);
            assert!(top + height <= view.bottom(), "{:?} is too low", row.key);
            (row.key, find::words(row)[place].to_owned())
        })
    }
}

#[gpui::test]
fn it_finds_what_is_folded_and_what_is_not_loaded(cx: &mut TestAppContext) {
    let mut t = thread(
        vec![turn(20)],
        vec![
            asks(21, 20, "Please look for the Needle"),
            text(22, Some(20), Content::Thinking("A needle, I think".into())),
            says(23, 20, "First words about a needle"),
            runs(24, 20, "grep needle src"),
            says(
                25,
                20,
                &format!("{}The needle was here", "More\n\n".repeat(60)),
            ),
        ],
    );
    t.page.more = Some(20);
    let (f, cx) = setup(cx, t);
    let rows = f.view.read_with(cx, |v, _| v.rows.len());
    f.find("nee", cx);
    f.is_said("5 so far", cx);
    // The first match from the top of the view on.
    assert_eq!(f.here(cx).1, "nee");
    let last = f.here(cx).0;
    assert_eq!(last, Key::Answer(ItemId(25), 60));

    let (id, older) = next_call(&f.sent);
    let thread_id = THREAD;
    assert_eq!(
        older,
        Call::Older {
            thread: thread_id,
            before: 20
        }
    );
    let page = thread(
        vec![turn(2)],
        vec![
            asks(3, 2, "Something else"),
            asks(4, 2, &format!("{}nee\u{301}dle", "one line\n".repeat(20))),
            says(5, 2, "no more than that"),
        ],
    );
    let page = page.page;
    f.store
        .update(cx, |s, cx| s.reply(id, Ok(Reply::Older(page)), cx));
    cx.run_until_parked();
    f.is_said("6 of 6", cx);
    assert_eq!(f.here(cx).0, last);
    cx.simulate_input("dle");
    f.is_said("6 of 6", cx);
    assert_eq!(f.view.read_with(cx, |v, _| v.rows.len()), rows + 4);

    // From the last one to the first.
    cx.simulate_keystrokes("enter");
    f.is_said("1 of 6", cx);
    assert_eq!(f.here(cx).1, "nee\u{301}dle");
    let Key::Message(ItemId(4), 2) = f.here(cx).0 else {
        panic!("{:?}", f.here(cx));
    };
    for (key, n, row, words) in [
        ("down", 2, Key::Message(ItemId(21), 0), "Needle"),
        ("enter", 3, Key::Answer(ItemId(22), 0), "needle"),
        ("enter", 4, Key::Answer(ItemId(23), 0), "needle"),
        ("enter", 5, Key::Call(ItemId(24)), "needle"),
        ("enter", 6, last, "needle"),
        ("shift-enter", 5, Key::Call(ItemId(24)), "needle"),
        ("up", 4, Key::Answer(ItemId(23), 0), "needle"),
    ] {
        cx.simulate_keystrokes(key);
        f.is_said(&format!("{n} of 6"), cx);
        assert_eq!(f.here(cx), (row, words.into()), "{key} to {n}");
    }
    let open = |v: &Transcript| v.model.open.contains(&Key::Call(ItemId(24)));
    assert!(!f.view.read_with(cx, |v, _| open(v)));
    assert!(f.sent.is_empty());
}

#[gpui::test]
fn a_match_opens_the_runs_that_arrived_after_the_answer(cx: &mut TestAppContext) {
    let mut t = ended("Ready.");
    for id in 12..15 {
        let mut run = runs(id, TURN.0, "Claude");
        run.turn = None;
        let Content::Tool(tool) = &mut run.content else {
            unreachable!()
        };
        tool.kind = ToolKind::Agent;
        tool.label = "Agent: Grade samples".into();
        tool.outside = Some(Outside {
            engine: "claude".into(),
            account: Some(AccountId(1)),
            thread: None,
        });
        t.page.items.push(run);
    }
    let (f, cx) = setup(cx, t);
    let group = Key::Group(ItemId(12));
    assert!(f.view.read_with(cx, |v, _| v.index(group).is_some()));
    f.find("samples", cx);
    for id in 12..15 {
        if id != 12 {
            cx.simulate_keystrokes("enter");
        }
        assert_eq!(f.here(cx).0, Key::Call(ItemId(id)));
    }
    f.is_said("3 of 3", cx);
    assert!(f.sent.is_empty());
}

#[gpui::test]
fn what_a_call_brought_is_found_while_it_is_open(cx: &mut TestAppContext) {
    let mut t = data("");
    t.page.items[0] = call();
    t.page.items[0].parts = vec![part(Format::Output, "one needle\ntwo needles")];
    let (f, cx) = setup(cx, t);
    f.find("needle", cx);
    assert_eq!(f.says(cx), None);
    assert!(cx.debug_bounds("not found").is_some());
    f.view.update(cx, |v, cx| v.toggle(Key::Call(ITEM), cx));
    f.body(0, "one needle\ntwo needles", cx);
    f.is_said("1 of 2", cx);
    assert!(cx.debug_bounds("not found").is_none());
    assert_eq!(f.here(cx).0, Key::Body((ITEM, 0), 0));
    cx.simulate_keystrokes("enter");
    assert_eq!(f.here(cx).0, Key::Body((ITEM, 0), 1));
    f.view.update(cx, |v, cx| v.toggle(Key::Call(ITEM), cx));
    cx.run_until_parked();
    assert_eq!(f.says(cx), None);
    assert!(cx.debug_bounds("not found").is_some());
}

#[gpui::test]
fn what_comes_in_meanwhile_counts(cx: &mut TestAppContext) {
    let source = "A needle\n\n".repeat(3);
    let (f, cx) = setup(cx, data(&source));
    f.find("needle", cx);
    f.is_said("1 of 3", cx);
    let mut at = source.len() as u64;
    for (more, words) in [
        ("Another nee", "1 of 3"),
        ("dle", "1 of 4"),
        (" needle", "1 of 5"),
    ] {
        let append = Append {
            thread: THREAD,
            item: ITEM,
            at,
            text: more.into(),
        };
        at += more.len() as u64;
        f.push(ServerMsg::Append(append), cx);
        f.is_said(words, cx);
    }
    let request = RequestId::new_v4();
    let change = |items: Vec<Item>, removed: Vec<ItemId>, live: Option<Live>| {
        ServerMsg::Change(Change {
            thread: THREAD,
            items,
            turns: vec![],
            removed,
            live,
        })
    };
    let waits = Live {
        pending: vec![Pending {
            request,
            prompt: format!("{}needle", "line\n".repeat(12)).into(),
            state: PendingState::Waiting,
        }],
        ..Live::default()
    };
    f.push(change(vec![], vec![], Some(waits)), cx);
    f.is_said("1 of 6", cx);
    cx.simulate_keystrokes("shift-enter");
    f.is_said("6 of 6", cx);
    assert_eq!(f.here(cx).0, Key::Pending(request, 1));
    f.push(change(vec![], vec![ITEM], Some(Live::default())), cx);
    assert_eq!(f.says(cx), None);

    let failed = Turn {
        end: Some(End {
            at: 9,
            outcome: Outcome::Failed(Failure::Agent {
                message: "a needle in the haystack".into(),
            }),
        }),
        ..data("").page.turns.remove(0)
    };
    let change = Change {
        thread: THREAD,
        items: vec![says(12, 10, "needle")],
        turns: vec![failed],
        removed: vec![],
        live: None,
    };
    f.push(ServerMsg::Change(change), cx);
    // They do not take anybody away from where they are.
    f.is_said("2", cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(f.here(cx).0, Key::Answer(ItemId(12), 0));
    cx.simulate_keystrokes("enter");
    assert!(matches!(f.here(cx).0, Key::Failure(TURN, _)));

    // Another daemon answers, and the conversation is the same.
    f.reset(data("a needle"), cx);
    f.is_said("1", cx);
}

#[gpui::test]
fn only_what_counts_is_marked(cx: &mut TestAppContext) {
    let stopped = Turn {
        end: Some(End {
            at: 9000,
            outcome: Outcome::Stopped,
        }),
        at: 1000,
        ..turn(20)
    };
    let alone = Turn {
        by_agent: true,
        ..turn(30)
    };
    let items = vec![asks(21, 20, "Look"), says(31, 30, "I stopped it myself")];
    let (f, cx) = setup(cx, thread(vec![stopped, alone], items));
    for (words, says) in [
        ("stopped", Some("1 of 1")),
        ("self", Some("1 of 1")),
        ("after", None),
    ] {
        f.find(words, cx);
        assert_eq!(f.says(cx).as_deref(), says, "{words}");
        let marked = |v: &Transcript| (0..v.len()).map(|ix| v.marks(ix).all.len()).sum::<usize>();
        let marked = f.view.read_with(cx, |v, _| marked(v));
        assert_eq!(marked, usize::from(says.is_some()), "{words}");
    }
}

#[gpui::test]
fn a_match_can_lie_in_two_rows(cx: &mut TestAppContext) {
    // Without a space to divide it at, a long line is divided anywhere.
    let source = format!("{}needle{}", "x".repeat(1533), "y".repeat(400));
    let (f, cx) = setup(cx, data(&source));
    f.find("needle", cx);
    f.is_said("1 of 1", cx);
    f.view.read_with(cx, |v, _| {
        assert_eq!(v.rows.len(), 2);
        for (ix, part) in [1533..1536, 0..3].into_iter().enumerate() {
            let marks = v.marks(ix);
            assert_eq!(marks.here, part);
            assert_eq!(marks.all.len(), 1);
            assert_eq!(marks.all[0], part);
        }
    });
}

#[gpui::test]
fn a_very_long_line(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, data(&format!("{}\n\nab", "ab".repeat(800_000))));
    cx.simulate_keystrokes("home");
    let start = crate::clock::worked();
    f.find("b", cx);
    f.is_said("1 of 800,001", cx);
    cx.simulate_keystrokes("shift-enter shift-enter");
    f.is_said("800,000 of 800,001", cx);
    assert!((crate::clock::worked() - start).as_secs() < 2);
    let key = f.here(cx).0;
    f.view.read_with(cx, |v, _| {
        let ix = v.rows.iter().position(|row| row.key == key).unwrap();
        let end = find::words(&v.rows[ix]).len();
        assert_eq!(v.marks(ix).here, end - 1..end);
        assert!(!v.rows[ix + 1].continued());
    });
}

#[gpui::test]
fn code_moves_sideways_to_the_match(cx: &mut TestAppContext) {
    let line = format!("{}needle{}", "a".repeat(400), "b".repeat(400));
    let (f, cx) = setup(cx, data(&format!("```\nshort\n{line}\n```")));
    f.find("needle", cx);
    f.is_said("1 of 1", cx);
    let block = Key::Answer(ITEM, 0);
    let offset = f.view.read_with(cx, |v, _| v.horizontal[&block]);
    let start = px(400. * 7.8);
    assert!(offset < start && start < offset + px(500.), "{offset}");
    // `here` asks where it was drawn, which is only what was in sight.
    assert_eq!(f.here(cx).1, "needle");
    let drawn = f
        .view
        .read_with(cx, |v, _| v.frame.line(Key::Answer(ITEM, 1), 400));
    assert!(drawn.is_some());
}

#[gpui::test]
fn the_keyboard_goes_back_to_where_it_was(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, data("some words"));
    let has =
        |cx: &mut VisualTestContext| cx.update(|window, cx| f.view.read(cx).is_focused(window));
    f.find("words", cx);
    assert!(!has(cx));
    cx.simulate_keystrokes("escape");
    assert!(has(cx));
    assert!(cx.debug_bounds("find").is_none());
    assert!(f.events.is_empty());
    assert!(f.view.read_with(cx, |v, _| v.marks(0).all.is_empty()));

    // What was looked for is there again and nothing moves. Typing replaces it.
    f.find("", cx);
    f.is_said("1", cx);
    f.find("some", cx);
    f.is_said("1 of 1", cx);
    assert_eq!(f.here(cx).1, "some");
    f.find("", cx);
    cx.simulate_input("or");
    assert_eq!(f.here(cx).1, "or");

    // From a click in the text it closes too, and the next Escape leaves.
    f.view.update_in(cx, |v, window, cx| v.focus(window, cx));
    cx.dispatch_action(Back);
    assert!(cx.debug_bounds("find").is_none());
    assert!(f.events.is_empty());
    cx.dispatch_action(Back);
    assert_eq!(f.events.try_recv().unwrap(), "leave");

    f.view
        .update_in(cx, |v, window, cx| v.find(true, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    assert_eq!(f.events.try_recv().unwrap(), "leave");
    // The window opens it, not this view.
    cx.dispatch_action(Find);
    assert!(cx.debug_bounds("find").is_none());
}

#[gpui::test]
fn the_first_row_stands_below_the_bar(cx: &mut TestAppContext) {
    let items = vec![asks(11, 10, "needle"), says(12, 10, "needle")];
    let (f, cx) = setup(cx, thread(vec![turn(10)], items));
    let top = |f: &Fixture, cx: &VisualTestContext| {
        f.view.read_with(cx, |v, _| {
            let of = |ix| v.list.bounds_for_item(ix).unwrap().size.height;
            (of(0), of(1))
        })
    };
    let before = top(&f, cx);
    f.find("needle", cx);
    assert_eq!(f.here(cx).0, Key::Message(ItemId(11), 0));
    let with = top(&f, cx);
    assert_eq!(with.0, before.0 + px(56.));
    assert_eq!(with.1, before.1);
    cx.simulate_keystrokes("escape");
    assert_eq!(top(&f, cx), before);
}

#[gpui::test]
fn a_very_long_conversation(cx: &mut TestAppContext) {
    let mut turns = vec![];
    let mut items = vec![];
    for n in 0..5_000 {
        let id = 10 + n * 10;
        turns.push(turn(id));
        items.push(asks(id + 1, id, &format!("Question {n} about a needle")));
        items.push(says(id + 2, id, "Let me see"));
        items.push(runs(id + 3, id, "grep needle"));
        items.push(says(
            id + 4,
            id,
            &format!("Answer {n}, *with a needle* in it"),
        ));
    }
    let (f, cx) = setup(cx, thread(turns, items));
    cx.simulate_keystrokes("home");
    f.find("needle", cx);
    f.is_said("1 of 15,000", cx);
    assert_eq!(f.here(cx).0, Key::Message(ItemId(11), 0));
    cx.simulate_keystrokes("shift-enter");
    f.is_said("15,000 of 15,000", cx);
    assert_eq!(f.here(cx).0, Key::Answer(ItemId(50_004), 0));
    // Nothing is drawn or looked at again while nothing changes.
    let frame = f.view.read_with(cx, |v, _| v.last_frame());
    advance(400, cx);
    let same = f
        .view
        .read_with(cx, |v, _| Rc::ptr_eq(&frame, &v.last_frame()));
    assert!(same);
    f.view.read_with(cx, |v, _| {
        let find = v.find.as_ref().unwrap();
        assert!(find.is_done());
    });
}

#[gpui::test]
fn a_mark_of_the_text_before_cuts_no_letter(cx: &mut TestAppContext) {
    let text = "See **x \u{e9} \u{e9} \u{e9}";
    let (f, cx) = setup(cx, data(text));
    f.find("x", cx);
    assert_eq!(f.here(cx).1, "x");
    f.push(
        ServerMsg::Append(Append {
            thread: THREAD,
            item: ITEM,
            at: text.len() as u64,
            text: "** and".into(),
        }),
        cx,
    );
    assert_eq!(f.here(cx).1, "x");
}
