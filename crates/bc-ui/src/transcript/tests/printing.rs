use super::updates::change;
use super::*;

const FILE: &str = "/tmp/tasks/b1.output";
const OF: Follow = Follow {
    item: ITEM,
    whole: true,
};
const TEXT: PartId = (ITEM, 1);

/// A command that runs, and where its output goes.
fn printing() -> Item {
    let mut call = call();
    let output = Part {
        file: Some(FILE.into()),
        ..part(Format::Output, "")
    };
    call.parts.push(output);
    call
}

fn over(before: u64, bytes: u64) -> Item {
    let mut call = printing();
    (call.status, call.ended) = (Status::Done, Some(9));
    let part = &mut call.parts[1];
    (part.before, part.bytes, part.total) = (before, bytes, before + bytes);
    call
}

/// A long answer, the call, and a longer answer.
fn around(call: Item) -> proto::Transcript {
    let text = |id, n| Item {
        id: ItemId(id),
        status: Status::Done,
        ..item(Content::Text("paragraph\n\n".repeat(n)))
    };
    let mut t = data("");
    t.page.items = vec![
        Item {
            id: ItemId(10),
            ..text(10, 30)
        },
        call,
        text(12, 60),
    ];
    t.page.turns[0].id = TurnId(9);
    t.page
        .items
        .iter_mut()
        .for_each(|i| i.turn = Some(TurnId(9)));
    t
}

fn lines(range: std::ops::Range<usize>) -> String {
    range.map(|n| format!("line {n}\n")).collect()
}

fn printed(before: u64, keep: usize, text: String) -> ServerMsg {
    ServerMsg::Printed(Printed {
        of: OF,
        before,
        keep: keep as u64,
        text,
        gone: false,
    })
}

impl Fixture {
    fn asked(&self) -> Vec<Call> {
        std::iter::from_fn(|| (!self.sent.is_empty()).then(|| next_call(&self.sent).1)).collect()
    }

    /// What the call shows of its output, and what stands around that.
    fn shows(&self, cx: &VisualTestContext) -> Vec<String> {
        self.view.read_with(cx, |v, _| {
            let ours = v.rows.iter().filter(|row| match row.key {
                Key::Body(id, _) | Key::More(id, _) | Key::Hint(id) => id == TEXT,
                _ => false,
            });
            let text = |row: &Row| match &row.kind {
                Kind::More(lines) => format!("all {lines}"),
                _ => row.text().to_owned(),
            };
            ours.map(text).collect()
        })
    }

    /// Where a line of the output stands on the screen, and what number it has.
    fn line(&self, text: &str, cx: &VisualTestContext) -> (Key, Pixels) {
        self.view.read_with(cx, |v, _| {
            let ix = v.rows.iter().position(|row| row.text() == text).unwrap();
            let bounds = v.list.bounds_for_item(ix);
            (v.rows[ix].key, bounds.unwrap().top())
        })
    }

    fn press(&self, key: Key, cx: &mut VisualTestContext) {
        self.view.update(cx, |v, cx| v.activate(key, cx));
        cx.run_until_parked();
    }

    /// The call is open, at the end of the conversation.
    fn opened(cx: &mut TestAppContext, call: Item) -> (Self, &mut VisualTestContext) {
        let mut t = data(&"paragraph\n\n".repeat(60));
        t.page.items[0].id = ItemId(10);
        t.page.turns[0].id = TurnId(9);
        t.page.items[0].status = Status::Done;
        t.page.items.push(call);
        t.page
            .items
            .iter_mut()
            .for_each(|i| i.turn = Some(TurnId(9)));
        let (f, cx) = setup(cx, t);
        f.press(Key::Call(ITEM), cx);
        (f, cx)
    }

    /// The call is open, at the top of the screen and with a long text below it.
    fn opened_above(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        let (f, cx) = setup(cx, around(printing()));
        f.to_call(cx);
        f.press(Key::Call(ITEM), cx);
        (f, cx)
    }

    fn to_call(&self, cx: &mut VisualTestContext) {
        self.view.update(cx, |v, cx| {
            let item_ix = v.index(Key::Call(ITEM)).unwrap();
            v.list.scroll_to(gpui::ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
            cx.notify();
        });
        cx.run_until_parked();
    }
}

const COMMAND: Call = Call::Body {
    item: ITEM,
    part: 0,
};
const OUTPUT: Call = Call::Body {
    item: ITEM,
    part: 1,
};

#[gpui::test]
fn an_open_call_shows_the_end_of_what_it_prints(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, printing());
    assert_eq!(f.asked(), [COMMAND, Call::Follow(OF)]);
    assert!(f.shows(cx).is_empty());
    f.push(printed(0, 0, String::new()), cx);
    assert_eq!(f.shows(cx), ["It has printed nothing so far."]);
    let gone = |keep, gone| {
        let news = printed(0, keep, String::new());
        let ServerMsg::Printed(news) = news else {
            unreachable!()
        };
        ServerMsg::Printed(Printed { gone, ..news })
    };
    f.push(gone(0, true), cx);
    assert_eq!(f.shows(cx), ["There is no output to read now."]);
    f.push(gone(0, false), cx);
    assert_eq!(f.shows(cx), ["It has printed nothing so far."]);
    f.push(printed(0, 0, lines(0..3)), cx);
    assert_eq!(f.shows(cx), ["line 0", "line 1", "line 2"]);
    let mut has = lines(0..3).len();
    f.push(gone(has, true), cx);
    assert_eq!(f.shows(cx), ["line 0", "line 1", "line 2"]);
    for end in (10..=300).step_by(10) {
        let from = if end == 10 { 3 } else { end - 10 };
        f.push(printed(0, has, lines(from..end)), cx);
        has = lines(0..end).len();
        // Nobody went away from the end, so it stays in sight.
        let (_, top) = f.line(&format!("line {}", end - 1), cx);
        let view = f.view.read_with(cx, |v, _| v.list.viewport_bounds());
        assert!(top > view.top() && top + px(18.) <= view.bottom(), "{end}");
    }
    let last = (288..300).map(|n| format!("line {n}"));
    let expected: Vec<_> = ["all 300".to_owned()].into_iter().chain(last).collect();
    assert_eq!(f.shows(cx), expected);
    // It asks for nothing while that comes.
    assert!(f.asked().is_empty());
    // Its rows are those that a whole build makes.
    let rows = |v: &Transcript| format!("{:?}", v.rows);
    f.view.update(cx, |v, cx| {
        let before = rows(v);
        v.rebuild(cx);
        assert_eq!(rows(v), before);
    });
}

#[gpui::test]
fn what_is_out_of_sight_is_not_followed(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, printing());
    f.push(printed(0, 0, lines(0..12)), cx);
    let before = f.shows(cx);
    f.asked();
    f.wheel(4000., cx);
    assert_eq!(f.asked(), [Call::Unfollow(OF)]);
    // One that was on its way.
    f.push(printed(0, 0, lines(0..20)), cx);
    assert_eq!(f.shows(cx), before);
    f.push(change(vec![], vec![printing()], vec![]), cx);
    assert!(f.asked().is_empty());
    cx.simulate_keystrokes("end");
    assert_eq!(f.asked(), [Call::Follow(OF)]);
    assert_eq!(f.shows(cx), before);
    f.push(printed(0, 0, lines(0..20)), cx);
    assert_eq!(f.shows(cx).last().unwrap(), "line 19");
    f.press(Key::Call(ITEM), cx);
    assert_eq!(f.asked(), [Call::Unfollow(OF)]);
    f.press(Key::Call(ITEM), cx);
    assert_eq!(f.asked(), [Call::Follow(OF)]);
    // It does not show how far it was before.
    assert!(f.shows(cx).is_empty());
    f.view.update(cx, |v, cx| v.show(None, cx));
    cx.run_until_parked();
    assert!(f.asked().contains(&Call::Unfollow(OF)));
}

/// Three thousand lines are open, and somebody reads one of them.
#[gpui::test]
fn who_has_scrolled_up_stays_where_they_are(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, printing());
    f.push(printed(0, 0, lines(0..3000)), cx);
    f.press(Key::More(TEXT, false), cx);
    cx.simulate_keystrokes("end");
    assert_eq!(f.shows(cx).len(), 3002);
    f.asked();
    f.wheel(900., cx);
    let place = f.line("line 2945", cx);
    assert_eq!(f.asked(), [Call::Unfollow(OF)]);
    let gone = lines(0..500).len() as u64;
    f.push(printed(gone, 0, lines(500..3400)), cx);
    assert_eq!(f.line("line 2945", cx), place);
    // At the end of what is there it goes on, and no line jumps.
    f.wheel(-900., cx);
    let place = f.line("line 2999", cx);
    assert_eq!(f.asked(), [Call::Follow(OF)]);
    f.push(printed(gone, 0, lines(500..3002)), cx);
    assert_eq!(f.line("line 2999", cx).0, place.0);
    let above = "Cut here: 4 KB came before this. The whole text is in /tmp/tasks/b1.output.";
    assert_eq!(f.shows(cx)[0], above);
}

/// Two bytes each.
#[gpui::test]
fn of_very_many_lines_it_shows_the_last_while_they_come(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, printing());
    f.push(printed(1024, 0, "y\n".repeat(98_304)), cx);
    f.press(Key::More(TEXT, false), cx);
    cx.simulate_keystrokes("end");
    let above = "Cut here: 183 KB came before this. The whole text is in /tmp/tasks/b1.output.";
    let shows = f.shows(cx);
    assert_eq!((&*shows[0], &*shows[1]), (above, "all 5000"));
    assert_eq!(shows.iter().filter(|line| *line == "y").count(), 5000);
}

#[gpui::test]
fn what_stands_below_moves_only_until_the_box_is_full(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened_above(cx);
    let call = f.view.read_with(cx, |v, _| v.index(Key::Call(ITEM)));
    f.push(printed(0, 0, lines(0..100)), cx);
    let below = |cx: &VisualTestContext| {
        f.view.read_with(cx, |v, _| {
            let ix = v.index(Key::Answer(ItemId(12), 0)).unwrap();
            v.list.bounds_for_item(ix).unwrap().top()
        })
    };
    let place = below(cx);
    f.push(printed(0, lines(0..100).len(), lines(100..200)), cx);
    f.push(printed(90, 0, lines(90..300)), cx);
    assert_eq!(f.shows(cx).last().unwrap(), "line 299");
    assert_eq!(below(cx) - place, px(24.));
    assert_eq!(f.view.read_with(cx, |v, _| v.index(Key::Call(ITEM))), call);
}

/// More at once than the list measures below its edge.
#[gpui::test]
fn the_end_stays_in_sight_however_much_comes(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened_above(cx);
    f.push(printed(0, 0, lines(0..100)), cx);
    f.press(Key::More(TEXT, false), cx);
    f.press(Key::Call(ITEM), cx);
    f.to_call(cx);
    f.press(Key::Call(ITEM), cx);
    f.asked();
    let mut has = 0;
    for end in [3000, 3300, 4900] {
        let from = lines(0..end).find(&format!("line {has}\n")).unwrap();
        f.push(printed(0, from, lines(has..end)), cx);
        has = end;
        let (_, top) = f.line(&format!("line {}", end - 1), cx);
        let view = f.view.read_with(cx, |v, _| v.list.viewport_bounds());
        let room = view.bottom() - top;
        assert!(room >= px(18.) && room < px(60.), "{end}: {room}");
    }
    assert!(f.asked().is_empty());
}

#[gpui::test]
fn the_button_says_how_many_lines_stay(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, printing());
    f.push(printed(0, 0, lines(0..100)), cx);
    assert!(cx.debug_bounds("Show all 100 lines").is_some());
    f.press(Key::More(TEXT, false), cx);
    cx.simulate_keystrokes("end");
    assert!(cx.debug_bounds("Show 12 lines").is_some());
    f.press(Key::More(TEXT, false), cx);
    assert_eq!(f.shows(cx).len(), 1 + 12);
}

/// It opens where its last line is just above the edge.
#[gpui::test]
fn the_end_stays_in_sight_when_little_comes(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened_above(cx);
    let view = f.view.read_with(cx, |v, _| v.list.viewport_bounds());
    let mut has = lines(0..20);
    f.push(printed(0, 0, has.clone()), cx);
    f.press(Key::More(TEXT, false), cx);
    let mut lowest = view.top();
    for n in 20..100 {
        let line = format!("line {n}\n");
        f.push(printed(0, has.len(), line.clone()), cx);
        has += &line;
        let (_, top) = f.line(line.trim_end(), cx);
        assert!(top + px(18.) <= view.bottom(), "{n}");
        lowest = lowest.max(top);
    }
    assert!(lowest + px(60.) > view.bottom());
    assert!(!f.asked().contains(&Call::Unfollow(OF)));
}

#[gpui::test]
fn after_the_end_it_shows_what_was_kept(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, printing());
    f.push(printed(0, 0, lines(0..3)), cx);
    f.asked();
    // The daemon has not read the file for the last time yet.
    f.push(change(vec![], vec![over(0, 0)], vec![]), cx);
    assert_eq!(f.shows(cx).len(), 3);
    assert_eq!(f.asked(), [Call::Unfollow(OF)]);
    f.push(change(vec![], vec![over(700, 28)], vec![]), cx);
    assert_eq!(f.shows(cx), ["line 0", "line 1", "line 2"]);
    let (id, call) = next_call(&f.sent);
    assert_eq!(call, OUTPUT);
    let body = Ok(Reply::Body(lines(1..5)));
    f.store.update(cx, |s, cx| s.reply(id, body, cx));
    cx.run_until_parked();
    let above = "Cut here: 700 bytes came before this. The whole text is in /tmp/tasks/b1.output.";
    assert_eq!(f.shows(cx), [above, "line 1", "line 2", "line 3", "line 4"]);
    assert!(f.asked().is_empty());
}

#[gpui::test]
fn an_output_that_nobody_could_read_is_lost_and_not_empty(cx: &mut TestAppContext) {
    let gone = |text: String| {
        ServerMsg::Printed(Printed {
            of: OF,
            before: 0,
            keep: 0,
            text,
            gone: true,
        })
    };
    let (f, cx) = Fixture::opened(cx, printing());
    f.push(gone(String::new()), cx);
    assert_eq!(f.shows(cx), ["There is no output to read now."]);
    f.asked();
    // The daemon looks for it once more meanwhile.
    for why in ["The output is still only in b1", "The output is lost."] {
        f.push(change(vec![], vec![over(0, 0)], vec![]), cx);
        let mut calls = std::iter::from_fn(|| (!f.sent.is_empty()).then(|| next_call(&f.sent)));
        let (id, _) = calls.find(|(_, call)| *call == OUTPUT).unwrap();
        let error = CallError {
            code: ErrorCode::NotFound,
            message: why.into(),
        };
        f.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
        cx.run_until_parked();
        assert_eq!(f.shows(cx), [why]);
    }

    // What somebody has read of it stays.
    let (f, cx) = Fixture::opened(cx, printing());
    f.push(gone(lines(0..3)), cx);
    f.asked();
    f.push(change(vec![], vec![over(0, 0)], vec![]), cx);
    assert_eq!(f.shows(cx).len(), 3);
    assert_eq!(f.asked(), [Call::Unfollow(OF)]);
}

#[gpui::test]
fn who_reads_above_the_end_keeps_that_text_when_it_is_over(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, printing());
    f.push(printed(0, 0, lines(0..3000)), cx);
    f.press(Key::More(TEXT, false), cx);
    cx.simulate_keystrokes("end");
    f.wheel(900., cx);
    let place = f.line("line 2945", cx);
    f.asked();
    f.push(change(vec![], vec![over(1 << 30, 9000)], vec![]), cx);
    assert_eq!(f.line("line 2945", cx), place);
    assert!(f.asked().is_empty());
    cx.simulate_keystrokes("end");
    assert_eq!(f.asked(), [OUTPUT]);
}

#[gpui::test]
fn an_output_that_is_not_there_says_why(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, over(0, 0));
    let answer = |why: &str, cx: &mut VisualTestContext| {
        let (id, call) = next_call(&f.sent);
        if call == COMMAND {
            return;
        }
        assert_eq!(call, OUTPUT);
        let why = CallError {
            code: ErrorCode::NotFound,
            message: why.into(),
        };
        f.store.update(cx, |s, cx| s.reply(id, Err(why), cx));
        cx.run_until_parked();
    };
    answer("", cx);
    answer("The output is still only in /tmp/tasks/b1.output", cx);
    assert_eq!(
        f.shows(cx),
        ["The output is still only in /tmp/tasks/b1.output"]
    );
    // The daemon has tried, and there was no file.
    f.push(change(vec![], vec![over(0, 0)], vec![]), cx);
    answer("The output is lost. It was in /tmp/tasks/b1.output", cx);
    assert_eq!(
        f.shows(cx),
        ["The output is lost. It was in /tmp/tasks/b1.output"]
    );
    f.push(change(vec![], vec![over(0, 0)], vec![]), cx);
    let (id, _) = next_call(&f.sent);
    let empty = Ok(Reply::Body(String::new()));
    f.store.update(cx, |s, cx| s.reply(id, empty, cx));
    cx.run_until_parked();
    assert_eq!(f.shows(cx), ["It printed nothing."]);
}

/// The result of a command in the foreground does not name the file that it was in meanwhile.
#[gpui::test]
fn the_text_stays_until_the_result_is_here(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, call());
    f.push(change(vec![], vec![printing()], vec![]), cx);
    assert!(f.asked().ends_with(&[Call::Follow(OF)]));
    f.push(printed(0, 0, lines(0..30)), cx);
    let mut done = over(0, 0);
    done.parts[1] = part(Format::Output, &lines(0..31));
    f.push(change(vec![], vec![done], vec![]), cx);
    assert_eq!(f.shows(cx).len(), 13);
    let mut calls = [next_call(&f.sent), next_call(&f.sent)];
    calls.sort_by_key(|(_, call)| *call != OUTPUT);
    let [(id, output), (_, last)] = calls;
    assert_eq!((output, last), (OUTPUT, Call::Unfollow(OF)));
    let body = Ok(Reply::Body(lines(0..31)));
    f.store.update(cx, |s, cx| s.reply(id, body, cx));
    cx.run_until_parked();
    assert_eq!(f.shows(cx).len(), 31);
    assert!(f.asked().is_empty());
}

/// The daemon reads the file once more, which nobody else finds any more.
#[gpui::test]
fn the_text_stays_when_the_file_has_more_than_the_agent_said(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, printing());
    f.push(printed(0, 0, lines(0..30)), cx);
    f.asked();
    let mut failed = over(0, 0);
    failed.status = Status::Failed;
    failed.parts[1] = part(Format::Output, &lines(0..5));
    let mut kept = failed.clone();
    let text = lines(10..40);
    let (before, bytes) = (700, text.len() as u64);
    let part = &mut kept.parts[1];
    (part.before, part.bytes, part.total) = (before, bytes, before + bytes);
    let shown = f.shows(cx);
    let mut asked = vec![];
    for call in [failed, kept] {
        f.push(change(vec![], vec![call], vec![]), cx);
        assert_eq!(f.shows(cx), shown);
        while !f.sent.is_empty() {
            let (id, call) = next_call(&f.sent);
            asked.extend((call == OUTPUT).then_some(id));
        }
    }
    let [early, late] = asked[..] else {
        panic!("{asked:?}")
    };
    for (id, text) in [(early, lines(0..5)), (late, text)] {
        assert_eq!(f.shows(cx), shown);
        let body = Ok(Reply::Body(text));
        f.store.update(cx, |s, cx| s.reply(id, body, cx));
        cx.run_until_parked();
    }
    let shown = f.shows(cx);
    let above = "Cut here: 700 bytes came before this.";
    assert_eq!((&*shown[0], &*shown[1]), (above, "all 30"));
    assert_eq!(shown.last().unwrap(), "line 39");
}

/// Such as one on another workspace.
#[gpui::test]
fn a_window_that_does_not_draw_lets_go(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, printing());
    let hidden = cx.update(|window, cx| {
        let previews = f.view.read(cx).previews.clone();
        let hidden = cx.new(|cx| Transcript::new(f.store.clone(), previews, window, cx));
        hidden.update(cx, |hidden, cx| {
            hidden.show(f.view.read(cx).conversation().cloned(), cx);
            hidden.model.open.insert(Key::Call(ITEM));
            hidden.rebuild(cx);
        });
        hidden
    });
    f.view.update(cx, |v, cx| v.show(None, cx));
    cx.run_until_parked();
    f.asked();
    hidden.update(cx, |hidden, cx| hidden.follow(TEXT, cx));
    assert_eq!(f.asked(), [Call::Follow(OF)]);
    f.push(printed(0, 0, lines(0..3)), cx);
    assert!(f.asked().is_empty());
    f.push(printed(0, 0, lines(0..4)), cx);
    assert_eq!(f.asked(), [Call::Unfollow(OF)]);
    let lines = hidden.read_with(cx, |hidden, _| {
        hidden.model.bodies[&TEXT]
            .1
            .as_ref()
            .map(|b| b.as_ref().unwrap().lines)
    });
    assert_eq!(lines, Some(3));
}

#[gpui::test]
fn no_frame_is_drawn_while_nothing_comes(cx: &mut TestAppContext) {
    let (f, cx) = Fixture::opened(cx, printing());
    f.push(printed(0, 0, lines(0..3)), cx);
    // A call that runs counts its seconds as long as it is in sight.
    cx.update(|window, _| window.activate_window());
    f.wheel(4000., cx);
    let frame = f.view.read_with(cx, |v, _| v.last_frame());
    advance(10_000, cx);
    f.push(printed(0, 0, lines(0..4)), cx);
    let same = f
        .view
        .read_with(cx, |v, _| Rc::ptr_eq(&frame, &v.last_frame()));
    assert!(same);
}
