use super::updates::change;
use super::*;
use gpui::ListOffset;

impl Fixture {
    fn place(&self, key: Key, cx: &VisualTestContext) -> Pixels {
        self.view.read_with(cx, |v, _| {
            let row = v.index(key).unwrap();
            v.list.bounds_for_item(row).unwrap().top()
        })
    }

    fn click(&self, key: Key, cx: &mut VisualTestContext) {
        self.view.update(cx, |v, cx| v.activate(key, cx));
        cx.run_until_parked();
    }

    fn put(&self, key: Key, y: f32, cx: &mut VisualTestContext) {
        // The first time measures what stands above it.
        for _ in 0..2 {
            self.view.update(cx, |v, cx| {
                let item_ix = v.index(key).unwrap();
                let offset_in_item = px(0.);
                v.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item,
                });
                v.list.scroll_by(px(-y));
                cx.notify();
            });
            cx.run_until_parked();
        }
        assert_eq!(self.place(key, cx), px(y));
    }
}

fn done(id: i64, content: Item) -> Item {
    Item {
        id: ItemId(id),
        status: Status::Done,
        ended: Some(2),
        ..content
    }
}

fn text(id: i64, text: &str) -> Item {
    done(id, item(Content::Text(text.into())))
}

fn question(text: &str) -> Item {
    let mut ask = call();
    ask.parts = vec![part(Format::Markdown, text)];
    if let Content::Tool(tool) = &mut ask.content {
        tool.kind = ToolKind::Question;
    }
    ask
}

#[gpui::test]
fn a_call_opened_at_the_end_stays_under_the_pointer(cx: &mut TestAppContext) {
    let mut t = data(&"paragraph\n\n".repeat(60));
    t.page.items[0].status = Status::Done;
    t.page.items.push(call());
    let (f, cx) = setup(cx, t);
    let key = Key::Call(call().id);
    let before = f.place(key, cx);
    f.click(key, cx);
    let (id, _) = next_call(&f.sent);
    let body = Ok(Reply::Body("line\n".repeat(20)));
    f.store.update(cx, |s, cx| s.reply(id, body, cx));
    cx.run_until_parked();
    assert_eq!(f.place(key, cx), before);
}

/// What the last line holds comes into sight when it opens, and the line stays there.
#[gpui::test]
fn the_last_line_opens_into_sight(cx: &mut TestAppContext) {
    let mut t = data(&"paragraph\n\n".repeat(60));
    t.page.items[0].status = Status::Done;
    let mut last = call();
    last.id = ItemId(12);
    t.page.items.push(last);
    let (f, cx) = setup(cx, t);
    let in_sight = |key, rows, cx: &mut VisualTestContext| {
        f.view.read_with(cx, |v, _| {
            let view = v.list.viewport_bounds();
            let line = v.index(key).unwrap();
            assert!(v.list.bounds_for_item(line).unwrap().top() >= view.top());
            assert!(v.list.bounds_for_item(line + rows).unwrap().bottom() <= view.bottom());
        });
    };
    cx.simulate_keystrokes("end enter");
    let (id, _) = next_call(&f.sent);
    let body = Ok(Reply::Body("line\n".repeat(20)));
    f.store.update(cx, |s, cx| s.reply(id, body, cx));
    cx.run_until_parked();
    in_sight(Key::Call(ItemId(12)), 5, cx);

    let thought = Item {
        id: ItemId(13),
        ..item(Content::Thinking("line\n\n".repeat(20)))
    };
    f.push(change(vec![], vec![thought], vec![]), cx);
    cx.simulate_keystrokes("end enter");
    in_sight(Key::Thinking(ItemId(13)), 5, cx);

    let said = Item {
        id: ItemId(14),
        ..item(Content::User("line\n".repeat(9).into()))
    };
    f.push(change(vec![], vec![said], vec![]), cx);
    cx.simulate_keystrokes("end enter");
    in_sight(Key::Message(ItemId(14), 0), 1, cx);
}

#[gpui::test]
fn a_line_that_opens_moves_only_for_what_it_holds(cx: &mut TestAppContext) {
    let mut t = ended(&"answer\n\n".repeat(60));
    t.page.items[0].id = ItemId(12);
    let call = Item {
        status: Status::Done,
        ended: Some(5),
        ..call()
    };
    let said = Item {
        id: ItemId(5),
        ..item(Content::User("line\n".repeat(8).into()))
    };
    t.page.items.splice(0..0, [said, call]);
    let (f, cx) = setup(cx, t);
    let key = Key::Work(TURN);
    cx.simulate_keystrokes("home");
    let before = f.place(key, cx);
    f.click(key, cx);
    f.view.read_with(cx, |v, _| {
        let row = v.index(key).unwrap();
        assert_eq!(v.rows[row + 1].key, Key::Call(ITEM));
        assert_eq!(v.rows[row + 2].key, Key::Answer(ItemId(12), 0));
    });
    assert_eq!(f.place(key, cx), before);
}

/// A closed fold already shows some of what it holds.
#[gpui::test]
fn a_fold_opens_into_sight(cx: &mut TestAppContext) {
    let calls = |ids: std::ops::Range<i64>| ids.map(|id| done(id, call()));
    let mut group = data("");
    let failed = Item {
        status: Status::Failed,
        ..done(12, call())
    };
    group.page.items = vec![text(5, &"paragraph\n\n".repeat(60)), failed];
    group.page.items.extend(calls(13..18));
    group.page.items.push(item(Content::Text("so".into())));

    let mut turn = ended("answer");
    turn.page.items[0].id = ItemId(20);
    let said = done(5, item(Content::User("line\n".repeat(8).into())));
    let more = done(13, item(Content::User("and this".into())));
    let mut items = vec![said, done(12, question("- [x] Tabs\n")), more];
    for id in [14, 16] {
        items.push(done(id, item(Content::Thinking("hm".into()))));
        items.push(done(id + 1, call()));
    }
    turn.page.items.splice(0..0, items);

    for (t, key, last) in [
        (group, Key::Group(ItemId(12)), Key::Call(ItemId(17))),
        (turn, Key::Work(TURN), Key::Call(ItemId(17))),
    ] {
        let (f, cx) = setup(cx, t);
        cx.simulate_resize(size(px(900.), px(270.)));
        cx.run_until_parked();
        f.click(key, cx);
        f.view.read_with(cx, |v, _| {
            let last = v.list.bounds_for_item(v.index(last).unwrap()).unwrap();
            assert!(last.bottom() <= v.list.viewport_bounds().bottom());
        });
    }
}

/// One row of a text can be higher than the view.
#[gpui::test]
fn a_long_text_opens_where_it_was_clicked(cx: &mut TestAppContext) {
    let thought = |sentences| {
        let paragraph = "A sentence about the plan and its parts. ".repeat(sentences) + "\n\n";
        Content::Thinking(paragraph.repeat(8))
    };
    let log = Content::User("a line of a log\n".repeat(100).into());
    for (content, key, y, stays) in [
        (thought(20), Key::Thinking(ITEM), 400., true),
        (log, Key::Message(ITEM, 0), 400., true),
        // At the lower edge.
        (thought(30), Key::Thinking(ITEM), 976., false),
    ] {
        let mut t = data("");
        t.page.items = vec![
            text(5, &"before\n\n".repeat(60)),
            done(11, item(content)),
            text(20, &"after\n\n".repeat(60)),
        ];
        let (f, cx) = setup(cx, t);
        cx.simulate_resize(size(px(900.), px(1000.)));
        cx.run_until_parked();
        f.put(key, y, cx);
        f.click(key, cx);
        let place = f.place(key, cx);
        assert_eq!(place == px(y), stays, "{place:?}");
        assert!(place < px(900.));
    }
}

/// Its text goes on in the last of its rows and below it.
#[gpui::test]
fn a_message_of_long_lines_opens_where_it_ends(cx: &mut TestAppContext) {
    let long = ("word ".repeat(80) + "\n").repeat(20);
    let mut t = data("");
    t.page.items = vec![
        text(5, &"before\n\n".repeat(60)),
        done(11, item(Content::User(long.clone().into()))),
        text(20, &"after\n\n".repeat(60)),
    ];
    let request = RequestId::from_u128(1);
    t.live.pending.push(Pending {
        request,
        prompt: long.into(),
        state: PendingState::Waiting,
    });
    let (f, cx) = setup(cx, t);
    cx.simulate_resize(size(px(900.), px(1000.)));
    cx.run_until_parked();
    let height = |key, cx: &VisualTestContext| {
        f.view.read_with(cx, |v, _| {
            let row = v.list.bounds_for_item(v.index(key).unwrap());
            row.unwrap().size.height
        })
    };
    let toggle = |key, cx: &mut VisualTestContext| {
        f.view.update(cx, |v, cx| v.toggle(key, cx));
        cx.run_until_parked();
    };
    let (first, end) = (Key::Message(ITEM, 0), Key::Message(ITEM, 2));
    for y in [600., 900.] {
        f.put(end, y, cx);
        let closed = height(end, cx);
        toggle(first, cx);
        assert!(height(end, cx) > closed);
        // Eight lines below its old end.
        assert_eq!(f.place(end, cx), px(y).min(px(1000. - 192.) - closed));
        toggle(first, cx);
    }

    cx.simulate_keystrokes("end");
    let end = Key::Pending(request, 2);
    let closed = height(end, cx);
    toggle(Key::Pending(request, 0), cx);
    assert_eq!(f.place(end, cx), px(1000. - 192.) - closed);
}

#[gpui::test]
fn enter_brings_its_line_into_sight(cx: &mut TestAppContext) {
    let mut t = data("");
    t.page.items = vec![done(11, call()), item(Content::Text("text\n\n".into()))];
    t.page.items[1].id = ItemId(12);
    let (f, cx) = setup(cx, t);
    let key = Key::Call(ITEM);
    cx.simulate_keystrokes("home enter");
    f.body(0, "ls", cx);
    cx.simulate_keystrokes("enter");
    let more = Append {
        thread: THREAD,
        item: ItemId(12),
        at: 6,
        text: "text\n\n".repeat(60),
    };
    f.push(ServerMsg::Append(more), cx);
    let seen = |f: &Fixture, cx: &VisualTestContext| {
        f.view
            .read_with(cx, |v, _| v.visible().any(|(row, _)| row.key == key))
    };
    f.wheel(-600., cx);
    assert!(!seen(&f, cx));
    cx.simulate_keystrokes("enter");
    f.view
        .read_with(cx, |v, _| assert!(v.model.open.contains(&key)));
    assert!(seen(&f, cx));
}

#[gpui::test]
fn a_reconnection_leaves_an_open_question_in_its_place(cx: &mut TestAppContext) {
    let choices = "- [ ] Choice\n".repeat(38);
    let mut t = data("");
    t.page.items = vec![
        text(5, &"before\n\n".repeat(30)),
        done(11, question(&choices)),
        text(20, &"after\n\n".repeat(60)),
    ];
    let (f, cx) = setup(cx, t.clone());
    let key = Key::Call(ITEM);
    f.put(key, 100., cx);
    f.click(key, cx);
    f.body(0, &choices, cx);
    // The place of the view is inside the text of the question.
    f.wheel(-300., cx);
    let place = f.top(cx);
    assert!(matches!(place.0, Key::Body(..)));
    f.reset(t, cx);
    assert_eq!(f.top(cx), place);
    f.body(0, &choices.replacen("[ ]", "[x]", 1), cx);
    assert_eq!(f.top(cx), place);
}

#[gpui::test]
fn an_open_call_reads_the_last_word_of_its_label(cx: &mut TestAppContext) {
    use crate::code::Token;
    use crate::transcript::body::Content as BodyContent;

    for (kind, label, format, source, want) in [
        (
            ToolKind::Read,
            "Read retry.py",
            Format::Source { from: 2 },
            "def retry():",
            Some(Token::Word),
        ),
        (
            ToolKind::Read,
            "Read src/my a,b.rs",
            Format::Source { from: 1 },
            "fn retry() {}",
            Some(Token::Word),
        ),
        (
            ToolKind::Edit,
            "Edit importer.rs",
            Format::Diff,
            "@@\n+fn go() {}",
            Some(Token::Word),
        ),
        (
            ToolKind::Command,
            "Run",
            Format::Command,
            "git status -s",
            Some(Token::Call),
        ),
        (
            ToolKind::Command,
            "Run",
            Format::Output,
            "git status -s",
            None,
        ),
    ] {
        let mut t = data("");
        let mut item = call();
        let Content::Tool(tool) = &mut item.content else {
            panic!()
        };
        tool.kind = kind;
        tool.label = label.into();
        item.parts = vec![part(format, source)];
        t.page.items[0] = item;
        let (f, cx) = setup(cx, t);
        cx.simulate_keystrokes("home enter");
        f.body(0, source, cx);
        f.view.read_with(cx, |v, _| {
            let text = v
                .rows
                .iter()
                .rev()
                .find_map(|row| {
                    if let Kind::Part { content, .. } = &row.kind
                        && let BodyContent::Text(line) = content.as_ref()
                    {
                        return Some(line);
                    }
                    None
                })
                .unwrap();
            assert_eq!(text.tokens.first().map(|s| s.token), want, "{label}");
        });
    }
}
