//! What is different with agents that say less than Claude, or say it later.

use super::*;
use bc_proto::{Answer, Content, End, Item, ItemId, Outcome, Status};
use gpui::{px, size};

fn model(id: &str, name: &str, efforts: Option<&[&str]>) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        efforts: (efforts.unwrap_or_default().iter())
            .map(|e| (*e).into())
            .collect(),
        efforts_later: efforts.is_none(),
        effort: None,
        ultracode: false,
    }
}

fn account(agent: &str, models: Vec<Model>) -> Account {
    Account {
        name: "default".into(),
        engine: agent.to_lowercase(),
        agent: agent.into(),
        models,
        model: None,
        effort: None,
        ..shell().accounts.remove(0)
    }
}

fn open<'a>(cx: &'a mut TestAppContext, account: Account, t: bc_proto::Transcript) -> Ui<'a> {
    let mut shell = shell();
    shell.accounts[0] = account;
    shell.threads[0].config = on(None);
    let mut ui = Ui::new(cx, shell);
    ui.show(Showing::Thread(ONE));
    ui.opened(t);
    ui.draft("");
    ui
}

fn on(model: Option<&str>) -> Config {
    Config {
        model: model.map(str::to_owned),
        effort: None,
        ..config(1)
    }
}

/// The sentence above the choices of the open list.
fn note(ui: &mut Ui<'_>) -> String {
    let note = ui.update(|p, _, _| p.menu.as_ref().unwrap().note.clone());
    let shown = ui.cx.debug_bounds("note").is_some();
    assert_eq!(shown, !note.is_empty());
    note
}

/// The control says when there will be more to choose, in more words.
fn width(ui: &mut Ui<'_>) -> f32 {
    ui.cx.debug_bounds("effort").unwrap().size.width.into()
}

/// Goes past the last choice and takes the one that is there.
fn last(ui: &mut Ui<'_>) -> Config {
    ui.keys("down down down down enter");
    let (id, call) = ui.next();
    ui.reply(id, Ok(Reply::Done));
    match call {
        Call::Configure { config, .. } => config,
        other => panic!("{other:?}"),
    }
}

#[gpui::test]
fn an_account_without_models_says_when_they_come(cx: &mut TestAppContext) {
    let mut ui = open(cx, account("Kimi", vec![]), Default::default());
    let later = width(&mut ui);
    for (keys, more) in [
        ("ctrl-shift-m", ""),
        ("ctrl-shift-e", "The efforts depend on the model. "),
    ] {
        ui.keys(keys);
        assert_eq!(
            note(&mut ui),
            format!("{more}The models appear with the first new thread of Kimi.")
        );
        // There is only the default, which is what it has.
        ui.keys("down down enter");
        assert!(ui.calls.is_empty());
    }
    // A cost is said first.
    ui.live(Live {
        background: vec!["server".into()],
        ..Default::default()
    });
    ui.keys("ctrl-shift-m");
    assert_eq!(
        note(&mut ui),
        "This ends 1 thing that Kimi left running. The models appear with the first new thread of Kimi."
    );
    ui.live(Live::default());
    // The open list has them as soon as they are there.
    let models = vec![
        model("a", "A", Some(&["on"])),
        model("b", "B", Some(&["on"])),
    ];
    ui.push(ServerMsg::Account(account("Kimi", models)));
    assert_eq!(note(&mut ui), "");
    assert!(width(&mut ui) < later);
    assert_eq!(last(&mut ui), on(Some("b")));
}

#[gpui::test]
fn an_account_without_models_takes_a_thread_on_its_default(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let mut other = account("Kimi", vec![]);
    other.id = AccountId(2);
    ui.push(ServerMsg::Account(other));
    ui.keys("ctrl-shift-a down enter");
    let (id, call) = ui.next();
    let config = Config {
        account: AccountId(2),
        ..on(None)
    };
    assert_eq!(
        call,
        Call::Configure {
            thread: ONE,
            config: config.clone()
        }
    );
    ui.push(ServerMsg::Thread(Thread {
        config,
        ..thread(ONE)
    }));
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(
        ui.update(|p, _, _| p.current().unwrap().fallback.clone().unwrap().2),
        "The models of Kimi are not known yet. The next message runs on its default model."
    );
}

#[gpui::test]
fn the_efforts_of_a_model_come_once_it_runs(cx: &mut TestAppContext) {
    let models = |b| {
        vec![
            model("a", "Quick", Some(&["low", "high"])),
            model("b", "Deep", b),
        ]
    };
    let mut ui = open(cx, account("OpenCode", models(None)), Default::default());
    let runs = |ui: &mut Ui<'_>, config: &Config| {
        ui.push(ServerMsg::Thread(Thread {
            config: config.clone(),
            ..thread(ONE)
        }))
    };
    ui.keys("ctrl-shift-e");
    assert_eq!(note(&mut ui), "");
    let config = last(&mut ui);
    assert_eq!(config.effort.as_deref(), Some("high"));
    runs(&mut ui, &config);
    ui.keys("ctrl-shift-m");
    let config = last(&mut ui);
    // Nobody can say whether it has that effort.
    assert_eq!(config, on(Some("b")));
    assert_eq!(
        ui.update(|p, _, _| p.current().unwrap().fallback.clone().unwrap().2),
        "The efforts of Deep are not known yet. The next message runs on its default effort."
    );
    runs(&mut ui, &config);
    let later = width(&mut ui);
    ui.keys("ctrl-shift-m");
    assert_eq!(note(&mut ui), "", "the models are all there");
    ui.keys("escape ctrl-shift-e");
    assert_eq!(
        note(&mut ui),
        "The efforts of Deep appear with its first message."
    );
    ui.keys("down enter");
    assert!(ui.calls.is_empty());

    ui.push(ServerMsg::Account(account(
        "OpenCode",
        models(Some(&["max"])),
    )));
    assert!(width(&mut ui) < later);
    ui.keys("ctrl-shift-e");
    assert_eq!(note(&mut ui), "");
    assert_eq!(last(&mut ui).effort.as_deref(), Some("max"));
    // Now it is known that it has none.
    ui.push(ServerMsg::Account(account("OpenCode", models(Some(&[])))));
    assert!(ui.cx.debug_bounds("effort").is_none());
}

#[gpui::test]
fn every_agent_is_called_by_its_own_name(cx: &mut TestAppContext) {
    for agent in [
        "Kimi",
        "Grok",
        "Antigravity",
        "Gemini",
        "OpenCode",
        "Muse Spark",
    ] {
        let mut ui = open(cx, account(agent, vec![]), running(Default::default()));
        let mut said = vec![ui.update(|p, _, _| p.placeholder.clone())];
        for (activity, background) in [
            (Activity::Working, 0),
            (Activity::Working, 2),
            (Activity::Resting, 1),
        ] {
            let ended = activity == Activity::Resting;
            let mut t = running(Live {
                activity,
                background: vec!["server".into(); background],
                ..Default::default()
            });
            if ended {
                t.page.turns[0].end = Some(End {
                    at: now(),
                    outcome: Outcome::Completed,
                });
            }
            ui.push(ServerMsg::Change(Change {
                thread: ONE,
                live: Some(t.live),
                items: vec![],
                turns: t.page.turns,
                removed: vec![],
            }));
            for what in [Setting::Account, Setting::Model, Setting::Effort] {
                ui.update(|p, w, cx| p.pick(what, w, cx));
                said.push(note(&mut ui));
            }
        }
        for said in said {
            assert!(said.contains(agent) && !said.contains("Claude"), "{said}");
        }
    }
}

/// The pane as it is in a window of 929 by 713, which is the smallest that has to be comfortable.
fn small(ui: &mut Ui<'_>) {
    ui.cx.simulate_resize(size(px(649.), px(713.)));
    ui.cx.run_until_parked();
}

fn edits(files: usize, reason: &str) -> Live {
    let files: Vec<_> = (0..files)
        .map(|n| format!("/home/me/project/src/part-{n}.rs"))
        .collect();
    Live {
        activity: Activity::Working,
        asks: vec![OpenAsk {
            id: AskId(1),
            ask: Ask::Approval {
                title: format!("Edit {} files", files.len()),
                subject: files.join("\n"),
                reason: reason.into(),
            },
        }],
        ..Default::default()
    }
}

#[gpui::test]
fn an_approval_of_some_files_scrolls_between_its_title_and_its_buttons(cx: &mut TestAppContext) {
    let mut ui = open(cx, account("Kimi", vec![]), running(edits(60, "Why.")));
    small(&mut ui);
    let sees = |ui: &mut Ui<'_>, name| {
        let part = ui.cx.debug_bounds(name).unwrap();
        let card = ui.cx.debug_bounds("card").unwrap();
        assert!(part.top() >= card.top() && part.bottom() <= card.bottom());
        assert!(card.bottom() < px(713.));
        part
    };
    let at = |ui: &mut Ui<'_>| ui.update(|p, _, _| f32::from(-p.scroll.offset().y).round());
    let end = ui.update(|p, _, _| f32::from(p.scroll.max_offset().y).round());
    assert!(end > 700., "{end}");
    let words = sees(&mut ui, "words");
    let page = f32::from(words.size.height).round();
    assert!(page > 100., "{page}");
    assert!(sees(&mut ui, "allow").top() >= words.bottom());
    ui.keys("ctrl-j");
    for (key, y) in [
        ("down", 20.),
        ("down", 40.),
        ("up", 20.),
        ("pagedown", 20. + page),
        ("pageup", 20.),
        ("pageup", 0.),
        ("end", end),
        ("down", end),
        ("home", 0.),
        ("up", 0.),
    ] {
        ui.keys(key);
        assert_eq!(at(&mut ui), y, "{key}");
        assert_eq!(sees(&mut ui, "words"), words);
        sees(&mut ui, "allow");
        sees(&mut ui, "deny");
    }
    ui.keys("end n");
    let (_, call) = ui.next();
    assert!(matches!(
        call,
        Call::Answer {
            answer: Answer::Deny,
            ..
        }
    ));
}

#[gpui::test]
fn an_approval_of_thousands_of_files_draws_the_ones_in_sight(cx: &mut TestAppContext) {
    let mut ui = open(cx, account("Kimi", vec![]), running(edits(5000, "Why.")));
    small(&mut ui);
    let card = ui.cx.debug_bounds("card").unwrap();
    let words = ui.cx.debug_bounds("words").unwrap();
    assert!(card.size.height > px(300.) && card.bottom() < px(713.));
    ui.keys("ctrl-j");
    let page = (f32::from(words.size.height) / 18.) as usize;
    // The one at the top, and how many of all are laid out.
    let mut seen = |keys: &str| {
        if !keys.is_empty() {
            ui.keys(keys);
        }
        for button in ["allow", "deny"] {
            let button = ui.cx.debug_bounds(button).unwrap();
            assert!(button.top() >= words.bottom() && button.bottom() <= card.bottom());
        }
        assert_eq!(ui.cx.debug_bounds("words").unwrap(), words);
        ui.update(|p, _, _| {
            let list = p.long().unwrap();
            let drawn = |row: &usize| list.bounds_for_item(*row).is_some();
            let top = list.logical_scroll_top().item_ix;
            (top, (0..5001).filter(drawn).count())
        })
    };
    assert_eq!(seen("").0, 0);
    // The reason comes first, and is higher than a line.
    assert_eq!(seen("pagedown").0, page - 1);
    assert_eq!(seen("pageup").0, 0);
    assert_eq!(seen("down down").0, 1);
    let (top, drawn) = seen("end");
    assert!(top > 5000 - page && top < 5001, "{top}");
    assert!(drawn < 200, "{drawn}");
    assert_eq!(seen("home").0, 0);
    ui.keys("end y");
    assert!(matches!(ui.next().1, Call::Answer { .. }));
}

#[gpui::test]
fn an_approval_draws_what_is_in_sight_of_any_long_text(cx: &mut TestAppContext) {
    // One endless line, and many that are short.
    for (text, most) in [
        ("echo one two three ".repeat(6000), 10),
        ("ls\n".repeat(3000), 200),
    ] {
        let mut live = edits(1, "Why.");
        let Ask::Approval { subject, .. } = &mut live.asks[0].ask else {
            unreachable!()
        };
        *subject = text;
        let mut ui = open(cx, account("Kimi", vec![]), running(live));
        small(&mut ui);
        let words = ui.cx.debug_bounds("words").unwrap();
        assert!(words.size.height > px(200.), "{words:?}");
        ui.keys("ctrl-j");
        for keys in ["pagedown", "end", "home"] {
            ui.keys(keys);
            assert!(ui.cx.debug_bounds("allow").unwrap().bottom() < px(713.));
            let drawn = ui.update(|p, _, _| {
                let list = p.long().unwrap();
                let drawn = |row: &usize| list.bounds_for_item(*row).is_some();
                (0..list.item_count()).filter(drawn).count()
            });
            assert!(drawn < most, "{keys}: {drawn}");
        }
        let top = ui.update(|p, _, _| p.long().unwrap().logical_scroll_top());
        assert_eq!((top.item_ix, top.offset_in_item), (0, px(0.)));
    }
}

#[gpui::test]
fn the_reason_of_an_approval_stands_above_what_is_asked(cx: &mut TestAppContext) {
    for files in [1, 60, 400, 5000] {
        for reason in ["Why.", ""] {
            let mut ui = open(cx, account("Kimi", vec![]), running(edits(files, reason)));
            small(&mut ui);
            let words = ui.cx.debug_bounds("words").unwrap();
            let shown = ui.cx.debug_bounds("reason");
            assert_eq!(shown.is_some(), !reason.is_empty(), "{files}");
            if let Some(shown) = shown {
                assert_eq!(shown.top(), words.top(), "{files}");
                assert!(shown.bottom() < words.bottom(), "{files}");
            }
        }
    }
}

#[gpui::test]
fn the_thumb_of_a_long_approval_is_where_the_reader_is_or_not_there(cx: &mut TestAppContext) {
    for (files, thumb) in [(400, true), (1000, true), (1001, false), (5000, false)] {
        let mut ui = open(cx, account("Kimi", vec![]), running(edits(files, "Why.")));
        small(&mut ui);
        ui.keys("ctrl-j pagedown pagedown pagedown pagedown");
        let top =
            |ui: &mut Ui<'_>| ui.update(|p, _, _| p.long().unwrap().logical_scroll_top().item_ix);
        let before = top(&mut ui);
        let words = ui.cx.debug_bounds("words").unwrap();
        // A press on the track goes to that part of all lines.
        let track = gpui::point(words.right() - px(6.), words.center().y);
        ui.cx.simulate_click(track, Modifiers::default());
        ui.cx.run_until_parked();
        let after = top(&mut ui);
        if thumb {
            assert!(after.abs_diff(files / 2) < 20, "{files}: {after}");
        } else {
            assert_eq!(after, before, "{files}");
        }
    }
}

#[gpui::test]
fn the_words_of_a_long_approval_are_copied_across_its_lines(cx: &mut TestAppContext) {
    use gpui::{MouseButton, point};
    for (files, expected) in [(60, "part-1.rs\n/home"), (5000, "part-1.rs\n/home")] {
        let mut ui = open(cx, account("Kimi", vec![]), running(edits(files, "")));
        small(&mut ui);
        let words = ui.cx.debug_bounds("words").unwrap().origin;
        let at = |column: f32, line: f32| {
            words + point(px(12. + 7.2 * column), px(4. + 18. * line + 9.))
        };
        // From the name of the second file into the third path.
        let (start, end) = (at(21., 1.), at(5., 2.));
        let none = Modifiers::default();
        ui.cx.simulate_mouse_down(start, MouseButton::Left, none);
        ui.cx.simulate_mouse_move(end, MouseButton::Left, none);
        ui.cx.simulate_mouse_up(end, MouseButton::Left, none);
        ui.keys("ctrl-j ctrl-c");
        let copied = ui.cx.read_from_clipboard().unwrap().text().unwrap();
        assert_eq!(copied, expected, "{files}");
    }
}

#[gpui::test]
fn a_short_approval_takes_no_more_than_it_needs(cx: &mut TestAppContext) {
    let mut ui = open(cx, account("Kimi", vec![]), running(edits(2, "Why.")));
    small(&mut ui);
    let height = |ui: &mut Ui<'_>, name| f32::from(ui.cx.debug_bounds(name).unwrap().size.height);
    assert_eq!(
        ui.update(|p, _, _| p.scroll.max_offset().y),
        px(0.),
        "nothing to scroll"
    );
    let short = height(&mut ui, "card");
    ui.live(Live::default());
    ui.live(edits(5, "Why."));
    let more = height(&mut ui, "card") - short;
    assert!(more > 40. && more < 80., "three lines are {more}");
}

#[gpui::test]
fn what_an_agent_does_by_itself_can_be_stopped(cx: &mut TestAppContext) {
    let mut t = running(Live {
        activity: Activity::Working,
        ..Default::default()
    });
    t.page.turns[0].by_agent = true;
    let mut ui = open(cx, account("OpenCode", vec![]), t.clone());
    for press in ["stop", "escape", "ctrl-."] {
        match press {
            "stop" => ui.click("stop"),
            key => ui.keys(key),
        }
        let stop = Call::Stop {
            thread: ONE,
            force: false,
        };
        assert_eq!(ui.next().1, stop, "{press}");
    }

    // The daemon calls it over when the agent begins its last words, which go on.
    t.page.turns[0].end = Some(End {
        at: now(),
        outcome: Outcome::Completed,
    });
    let words = |text: &str| Item {
        id: ItemId(9),
        turn: Some(TurnId(4)),
        at: now(),
        ended: Some(now()),
        status: Status::Done,
        content: Content::Text(text.into()),
        parts: vec![],
    };
    for text in ["The", "The tests", "The tests pass."] {
        ui.push(ServerMsg::Change(Change {
            thread: ONE,
            live: Some(Live::default()),
            items: vec![words(text)],
            turns: t.page.turns.clone(),
            removed: vec![],
        }));
        assert!(ui.cx.debug_bounds("stop").is_none());
        ui.keys("escape ctrl-.");
        assert!(ui.calls.is_empty());
    }
}
