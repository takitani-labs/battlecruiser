use super::*;
use bc_proto::{Answer, End, Outcome};
use gpui::{px, size};

fn ask(id: i64, ask: Ask) -> OpenAsk {
    OpenAsk { id: AskId(id), ask }
}

fn approval(id: i64) -> OpenAsk {
    ask(
        id,
        Ask::Approval {
            title: "Run a command".into(),
            subject: "git status".into(),
            reason: "Read files".into(),
        },
    )
}

fn question(multi: bool) -> Question {
    Question {
        header: "Where".into(),
        text: "Which endpoints?".into(),
        multi,
        choices_only: false,
        choices: ["Bulk", "Rows", "Files", "Users"]
            .into_iter()
            .map(|label| Choice {
                label: label.into(),
                text: "Details".into(),
                preview: Some("code".into()),
            })
            .collect(),
    }
}

fn questions(n: usize) -> OpenAsk {
    ask(
        8,
        Ask::Questions((0..n).map(|i| question(i != 0)).collect()),
    )
}

fn asks(asks: Vec<OpenAsk>) -> Live {
    Live {
        activity: Activity::Working,
        asks,
        ..Default::default()
    }
}

fn answered(ui: &Ui<'_>, ask: i64, answer: Answer) -> u64 {
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::Answer {
            thread: ONE,
            ask: AskId(ask),
            answer
        }
    );
    id
}

#[gpui::test]
fn oldest_first_with_no_accidental_second_approval(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![])));
    ui.keys("a");
    ui.live(asks(vec![approval(6), approval(5)]));
    assert!(ui.focused());
    ui.keys("enter");
    let (id, _) = ui.sent("a");
    ui.reply(id, Ok(Reply::Done));
    ui.keys("ctrl-j");
    assert!(!ui.focused());
    assert!(!ui.update(|p, w, cx| p.go_to_ask(w, cx)));
    ui.keys("escape");
    assert!(ui.focused());
    ui.keys("ctrl-j y y");
    let id = answered(&ui, 5, Answer::Allow);
    assert!(ui.focused());
    assert_eq!(ui.text(), "y");
    assert!(ui.calls.is_empty());
    ui.live(asks(vec![approval(6)]));
    ui.reply(id, Ok(Reply::Done));
    ui.keys("ctrl-j n");
    answered(&ui, 6, Answer::Deny);
    assert!(ui.focused());
}

#[gpui::test]
fn going_to_a_thread_that_asks_ends_on_its_card(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    let go = |ui: &mut Ui<'_>, thread| {
        ui.show(Showing::Thread(thread));
        ui.update(|p, w, cx| p.await_ask(w, cx));
        assert!(ui.focused());
    };
    go(&mut ui, ONE);
    ui.opened(running(asks(vec![approval(1)])));
    ui.draft("");
    assert!(!ui.focused());
    ui.keys("y");
    answered(&ui, 1, Answer::Allow);

    // Whoever types before it has loaded goes on typing.
    go(&mut ui, TWO);
    ui.keys("y");
    ui.opened(running(asks(vec![approval(2)])));
    assert!(ui.focused());
    assert_eq!(ui.text(), "y");
}

#[gpui::test]
fn an_ask_that_comes_later_does_not_take_the_focus(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(Showing::Thread(ONE));
    ui.update(|p, w, cx| p.await_ask(w, cx));
    ui.opened(running(asks(vec![])));
    ui.live(asks(vec![approval(1)]));
    assert!(ui.focused());
}

#[gpui::test]
fn the_way_to_the_card_shows_until_it_has_the_focus(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![approval(1)])));
    ui.click("answer");
    assert!(!ui.focused());
    assert!(ui.cx.debug_bounds("answer").is_none());
    ui.keys("escape");
    assert!(ui.focused());
    assert!(ui.cx.debug_bounds("answer").is_some());
}

#[gpui::test]
fn a_click_focuses_an_approval_and_withdrawal_returns_focus(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![approval(1)])));
    assert!(ui.focused());
    ui.click("card");
    assert!(!ui.focused());
    ui.live(asks(vec![]));
    assert!(ui.focused());
    assert!(ui.calls.is_empty());
    ui.live(asks(vec![approval(2)]));
    ui.click("deny");
    answered(&ui, 2, Answer::Deny);
}

#[gpui::test]
fn enter_in_the_composer_moves_text_and_enter_there_answers(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    ui.keys("a b enter");
    assert_eq!(ui.text(), "");
    assert!(ui.update(|p, w, cx| p.answer.focus_handle(cx).is_focused(w)));
    assert!(ui.calls.is_empty());
    ui.keys("shift-enter y n 1 enter");
    answered(&ui, 8, Answer::Choices(vec![vec!["ab\nyn1".into()]]));
    assert!(ui.focused());
    assert!(ui.update(|p, _, _| p.current().unwrap().card.is_none()));
}

#[gpui::test]
fn questions_remember_choices_across_pages(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(2)])));
    ui.keys("ctrl-j y n 2 enter");
    assert!(ui.calls.is_empty());
    ui.keys("space down down space");
    ui.click("back");
    ui.click("choice-3");
    ui.click("next");
    ui.keys("enter");
    answered(
        &ui,
        8,
        Answer::Choices(vec![
            vec!["Users".into()],
            vec!["Bulk".into(), "Files".into()],
        ]),
    );
    assert!(ui.focused());
}

#[gpui::test]
fn own_answer_survives_switch_and_is_recovered_on_withdrawal(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(2)])));
    ui.keys("p enter enter 5 q");
    ui.show(NEW);
    let save = ui.saves(Place::Thread(ONE), "");
    ui.reply(save, Ok(Reply::Done));
    ui.draft("");
    ui.show(Showing::Thread(ONE));
    ui.opened(running(asks(vec![questions(2)])));
    ui.draft("");
    assert_eq!(ui.update(|p, _, cx| p.answer.read(cx).value()), "q");
    ui.keys("b ctrl-j");
    ui.live(asks(vec![]));
    assert!(ui.focused());
    assert_eq!(ui.text(), "p\n\nq\n\nb");
    assert!(ui.fault().is_none());
}

#[gpui::test]
fn decline_and_refused_own_answer(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    ui.click("own-answer");
    ui.keys("m enter");
    let id = answered(&ui, 8, Answer::Choices(vec![vec!["m".into()]]));
    ui.error(id, ErrorCode::Stopping);
    assert_eq!(ui.update(|p, _, cx| p.answer.read(cx).value()), "m");
    ui.click("decline");
    answered(&ui, 8, Answer::Deny);
}

#[gpui::test]
fn card_scrolls_and_limits_its_height(cx: &mut TestAppContext) {
    let mut q = question(false);
    q.text = "Details of the decision. ".repeat(500);
    let mut ui = Ui::open(cx, running(asks(vec![ask(5, Ask::Questions(vec![q]))])));
    ui.cx
        .simulate_resize(gpui::size(gpui::px(800.), gpui::px(700.)));
    ui.cx.run_until_parked();
    let bounds = ui.cx.debug_bounds("card").unwrap();
    assert!(bounds.size.height <= gpui::px(386.), "{bounds:?}");
    ui.keys("ctrl-j 5");
    assert!(ui.update(|p, _, _| p.scroll.offset().y < gpui::px(0.)));
}

#[gpui::test]
fn copying_a_choice_does_not_pick_it(cx: &mut TestAppContext) {
    use gpui::{MouseButton, point, px};
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    let bounds = ui.cx.debug_bounds("label-1").unwrap();
    let start = bounds.origin + point(px(1.), px(7.));
    let end = start + point(px(34.), px(0.));
    let m = Modifiers::default();
    ui.cx.simulate_mouse_down(start, MouseButton::Left, m);
    ui.cx.simulate_mouse_move(end, MouseButton::Left, m);
    ui.cx.simulate_mouse_up(end, MouseButton::Left, m);
    ui.keys("ctrl-c");
    assert_eq!(ui.cx.read_from_clipboard().unwrap().text().unwrap(), "Rows");
    ui.keys("enter");
    answered(&ui, 8, Answer::Choices(vec![vec!["Bulk".into()]]));
}

#[gpui::test]
fn answered_asks_stay_closed_while_waiting_for_a_push(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![approval(1), approval(2)])));
    ui.click("allow");
    let id = answered(&ui, 1, Answer::Allow);
    ui.reply(id, Ok(Reply::Done));
    ui.push(ServerMsg::Thread(thread(ONE)));
    ui.keys("ctrl-j n");
    answered(&ui, 2, Answer::Deny);
}

#[gpui::test]
fn losing_the_answer_race_returns_the_typed_words(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    ui.keys("a enter enter");
    let id = answered(&ui, 8, Answer::Choices(vec![vec!["a".into()]]));
    ui.keys("b");
    ui.live(asks(vec![]));
    ui.error(id, ErrorCode::Gone);
    assert_eq!(ui.text(), "a\n\nb");
    assert!(ui.fault().is_none());
}

#[gpui::test]
fn a_press_cannot_answer_the_replacement_card(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![])));
    for (button, first) in [("next", questions(1)), ("allow", approval(1))] {
        let mut second = first.clone();
        second.id = AskId(first.id.0 + 1);
        ui.live(asks(vec![first]));
        let point = ui.cx.debug_bounds(button).unwrap().center();
        ui.cx
            .simulate_mouse_down(point, gpui::MouseButton::Left, Modifiers::default());
        ui.live(asks(vec![second]));
        assert!(ui.cx.debug_bounds(button).unwrap().contains(&point));
        ui.cx
            .simulate_mouse_up(point, gpui::MouseButton::Left, Modifiers::default());
        assert!(ui.calls.is_empty(), "{button}");
    }
}

#[gpui::test]
fn a_failed_answer_cannot_take_the_next_approval_key(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![approval(1), approval(2)])));
    ui.keys("ctrl-j n ctrl-j");
    let id = answered(&ui, 1, Answer::Deny);
    assert!(!ui.focused());
    ui.error(id, ErrorCode::Stopping);
    ui.keys("y");
    assert_eq!(ui.text(), "y");
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn gone_stays_closed_until_the_ask_disappears(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![approval(1), approval(2)])));
    ui.click("deny");
    let id = answered(&ui, 1, Answer::Deny);
    ui.error(id, ErrorCode::Gone);
    ui.keys("ctrl-j y");
    answered(&ui, 2, Answer::Allow);
    ui.live(asks(vec![]));
    assert!(ui.update(|p, _, _| p.current().unwrap().answering.is_empty()));
}

#[gpui::test]
fn enter_waits_for_the_question_to_load(cx: &mut TestAppContext) {
    let mut s = shell();
    s.threads[0].state = State::Question;
    let mut ui = Ui::new(cx, s);
    ui.show(Showing::Thread(ONE));
    let (open, _) = ui.next();
    ui.draft("");
    ui.keys("x enter");
    assert_eq!(ui.text(), "x");
    ui.reply(open, Ok(Reply::Opened(running(asks(vec![questions(1)])))));
    assert!(ui.calls.is_empty());
    ui.keys("enter");
    assert_eq!(ui.text(), "");
    assert_eq!(ui.update(|p, _, cx| p.answer.read(cx).value()), "x");
}

#[gpui::test]
fn multiple_choices_include_own_words_even_after_moving_away(cx: &mut TestAppContext) {
    let mut ui = Ui::open(
        cx,
        running(asks(vec![ask(1, Ask::Questions(vec![question(true)]))])),
    );
    ui.keys("ctrl-j 2 5 x enter");
    answered(
        &ui,
        1,
        Answer::Choices(vec![vec!["Rows".into(), "x".into()]]),
    );
    ui.live(asks(vec![ask(2, Ask::Questions(vec![question(true)]))]));
    ui.keys("x enter");
    ui.click("choice-1");
    assert!(ui.cx.debug_bounds("marked-1").is_some());
    assert!(ui.cx.debug_bounds("marked-4").is_some());
    ui.keys("enter");
    answered(
        &ui,
        2,
        Answer::Choices(vec![vec!["Rows".into(), "x".into()]]),
    );
}

#[gpui::test]
fn decline_text_aligns_with_the_choice_numbers(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, running(asks(vec![questions(1)])));
    let decline = ui.cx.debug_bounds("decline").unwrap();
    let number = ui.cx.debug_bounds("marked-0").unwrap();
    assert_eq!(decline.left() + gpui::px(12.), number.left());
}

#[gpui::test]
fn control_period_stops_from_both_text_fields(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    for selector in ["field", "own-answer"] {
        ui.click(selector);
        assert!(ui.update(|p, w, cx| {
            let target = if selector == "field" {
                &p.field
            } else {
                &p.answer
            };
            target.focus_handle(cx).is_focused(w)
        }));
        ui.keys("ctrl-.");
        assert_eq!(
            ui.next().1,
            Call::Stop {
                thread: ONE,
                force: false
            }
        );
        assert!(ui.calls.is_empty());
    }
}

#[gpui::test]
fn a_long_paste_keeps_the_caret_in_view_in_both_fields(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    let text = "line\n".repeat(29) + "end";
    ui.cx
        .write_to_clipboard(ClipboardItem::new_string(text.clone()));
    for selector in ["field", "own-answer"] {
        ui.click(selector);
        ui.keys("ctrl-v");
        let bounds = ui.cx.debug_bounds(selector).unwrap();
        let caret = ui
            .update(|p, _, cx| {
                let field = if selector == "field" {
                    &p.field
                } else {
                    &p.answer
                };
                let input = field.read(cx);
                let end = input.cursor();
                assert_eq!(end, text.len());
                input.range_to_bounds(&(end..end))
            })
            .unwrap_or_else(|| panic!("caret missing from {selector}"));
        assert!(
            bounds.top() <= caret.top()
                && caret.bottom() <= bounds.bottom()
                && bounds.left() <= caret.left()
                && caret.right() <= bounds.right(),
            "{selector}: {bounds:?} {caret:?}"
        );
    }
}

#[gpui::test]
fn escape_waits_for_the_live_ask_to_go_away(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![approval(1)])));
    ui.keys("ctrl-j n escape");
    answered(&ui, 1, Answer::Deny);
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn a_returned_answer_follows_the_stored_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(Showing::Thread(ONE));
    ui.opened(running(asks(vec![questions(1)])));
    ui.keys("ctrl-j 5 x");
    ui.live(asks(vec![]));
    ui.draft("old");
    assert_eq!(ui.text(), "old\n\nx");
    ui.tick(500);
    ui.saves(Place::Thread(ONE), "old\n\nx");
}

/// In a pane narrower than the column of 760 and in two wider ones. All of it fits into 55 percent of the height.
fn shows_whole(ui: &mut Ui<'_>, buttons: &[&'static str]) {
    for width in [727., 900., 1327.] {
        ui.cx.simulate_resize(size(px(width), px(1000.)));
        ui.cx.run_until_parked();
        let card = ui.cx.debug_bounds("card").unwrap();
        for name in buttons {
            let button = ui.cx.debug_bounds(name).unwrap();
            assert!(button.bottom() < card.bottom(), "{name} at {width}");
        }
    }
}

#[gpui::test]
fn a_long_command_leaves_the_buttons_in_sight(cx: &mut TestAppContext) {
    let what = Ask::Approval {
        title: "Run a command".into(),
        subject: "rm --recursive --one-file-system build && ".repeat(9),
        reason: "It removes files outside the project's folder. ".repeat(4),
    };
    let mut ui = Ui::open(cx, running(asks(vec![ask(1, what)])));
    shows_whole(&mut ui, &["allow", "deny"]);
}

#[gpui::test]
fn long_choices_leave_the_buttons_in_sight(cx: &mut TestAppContext) {
    let mut q = question(false);
    q.choices.truncate(2);
    for choice in &mut q.choices {
        choice.text = "It takes longer, and nothing else has to change. ".repeat(6);
        choice.preview = None;
    }
    let what = Ask::Questions(vec![q]);
    let mut ui = Ui::open(cx, running(asks(vec![ask(1, what)])));
    shows_whole(&mut ui, &["next"]);
}

#[gpui::test]
fn up_leaves_an_own_answer_from_its_first_line(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    ui.keys("ctrl-j down down down down");
    ui.cx.simulate_input("one");
    ui.keys("shift-enter");
    ui.cx.simulate_input("two");
    ui.keys("up end");
    ui.cx.simulate_input("!");
    ui.keys("down enter");
    answered(&ui, 8, Answer::Choices(vec![vec!["one!\ntwo".into()]]));
}

#[gpui::test]
fn the_arrows_lead_out_of_the_own_answer_again(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    ui.keys("ctrl-j down down down down up enter");
    answered(&ui, 8, Answer::Choices(vec![vec!["Users".into()]]));
}

/// Up in an answer that wraps must not turn it into the choice above.
#[gpui::test]
fn an_own_answer_that_wraps_keeps_the_arrows(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    let own = "word ".repeat(60);
    ui.keys("ctrl-j down down down down");
    ui.cx.simulate_input(&own);
    ui.keys("up enter");
    answered(&ui, 8, Answer::Choices(vec![vec![own]]));
}

#[gpui::test]
fn undo_does_not_reach_into_another_question(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    ui.click("own-answer");
    ui.keys("a b c");
    std::thread::sleep(STEP);
    ui.keys("ctrl-a backspace");
    let next = Ask::Questions(vec![question(false)]);
    ui.live(asks(vec![ask(9, next)]));
    ui.click("own-answer");
    ui.keys("ctrl-z");
    ui.update(|p, _, cx| assert_eq!(p.answer.read(cx).value(), ""));
}

#[gpui::test]
fn an_own_answer_is_kept_as_a_draft_when_the_window_closes(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    ui.click("own-answer");
    ui.keys("m");
    assert!(!ui.cx.simulate_close());
    let id = ui.saves(Place::Thread(ONE), "m");
    ui.reply(id, Ok(Reply::Done));
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn closing_waits_for_an_own_answer_typed_in_the_meantime(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    ui.keys("a");
    assert!(!ui.cx.simulate_close());
    let id = ui.saves(Place::Thread(ONE), "a");
    ui.click("own-answer");
    ui.keys("x");
    ui.reply(id, Ok(Reply::Done));
    let id = ui.saves(Place::Thread(ONE), "x\n\na");
    ui.reply(id, Ok(Reply::Done));
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn closing_saves_an_own_answer_typed_while_a_message_is_on_its_way(cx: &mut TestAppContext) {
    let place = Place::Thread(ONE);
    for saved_before in [true, false] {
        let mut ui = Ui::open(cx, running(asks(vec![])));
        ui.keys("a");
        ui.tick(500);
        let save = ui.saves(place, "a");
        if saved_before {
            ui.reply(save, Ok(Reply::Done));
        }
        ui.keys("enter");
        let (message, _) = ui.sent("a");
        ui.live(asks(vec![questions(1)]));
        ui.click("own-answer");
        ui.keys("x");
        assert!(!ui.cx.simulate_close());
        if !saved_before {
            ui.reply(save, Ok(Reply::Done));
        }
        ui.reply(message, Ok(Reply::Done));
        let save = ui.saves(place, "x");
        ui.reply(save, Ok(Reply::Done));
        assert!(ui.cx.windows().is_empty());
    }
}

#[gpui::test]
fn an_own_answer_that_comes_back_keeps_the_window_open(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(asks(vec![questions(1)])));
    ui.click("own-answer");
    ui.keys("x");
    ui.click("decline");
    answered(&ui, 8, Answer::Deny);
    assert!(!ui.cx.simulate_close());
    sending::disconnect(&mut ui);
    ui.tick(1000);
    let refusal = ui.update(|p, _, cx| p.refusal(cx)).unwrap();
    assert!(refusal.starts_with("There is no connection"));
    assert_eq!(ui.text(), "x");
    // The refusal did not speak of this one.
    ui.click("own-answer");
    ui.keys("y");
    assert!(!ui.cx.simulate_close());
}

#[gpui::test]
fn an_approval_reads_as_it_runs(cx: &mut TestAppContext) {
    let said = "rm \u{202e}xslx.tropeR\u{202c} -rf\u{a0}\u{200b}~\u{e0101}\r\n\techo ação 字 \u{1f600} \u{2764}\u{fe0f} a\u{fe0e}\u{180b}";
    let open = Ask::Approval {
        title: said.into(),
        subject: said.into(),
        reason: said.into(),
    };
    let mut ui = Ui::open(cx, running(asks(vec![ask(1, open)])));
    let shown = "rm \\u{202e}xslx.tropeR\\u{202c} -rf\\u{a0}\\u{200b}~\\u{e0101}\\u{d}\n\techo ação 字 \u{1f600} \u{2764}\u{fe0f} a\\u{fe0e}\\u{180b}";
    assert_eq!(
        ui.update(|p, _, _| p.card_mut().unwrap().ask.clone()),
        Ask::Approval {
            title: shown.into(),
            subject: shown.into(),
            reason: shown.into(),
        }
    );
}

#[gpui::test]
fn words_that_the_answer_leaves_out_go_back_to_the_composer(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    for (n, button, answer) in [
        (1, "decline", Answer::Deny),
        (2, "choice-1", Answer::Choices(vec![vec!["Rows".into()]])),
    ] {
        ui.live(asks(vec![ask(n, Ask::Questions(vec![question(false)]))]));
        ui.keys("w enter");
        assert_eq!(ui.text(), "");
        ui.click(button);
        if n == 2 {
            ui.keys("enter");
        }
        let id = answered(&ui, n, answer);
        ui.reply(id, Ok(Reply::Done));
        assert_eq!(ui.text(), "w");
        let id = ui.saves(Place::Thread(ONE), "w");
        ui.reply(id, Ok(Reply::Done));
        ui.keys("ctrl-a backspace");
    }
    ui.live(asks(vec![questions(1)]));
    ui.click("own-answer");
    ui.keys("space");
    ui.click("decline");
    let id = answered(&ui, 8, Answer::Deny);
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.text(), "");

    // The same words as a choice of the next question.
    let both = Ask::Questions(vec![question(false), question(false)]);
    ui.live(asks(vec![ask(9, both)]));
    ui.click("own-answer");
    ui.cx.simulate_input("Bulk");
    ui.click("choice-1");
    ui.keys("enter enter");
    let answer = Answer::Choices(vec![vec!["Rows".into()], vec!["Bulk".into()]]);
    let id = answered(&ui, 9, answer);
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.text(), "Bulk");
}

#[gpui::test]
fn a_long_press_answers_one_question(cx: &mut TestAppContext) {
    let three = ask(1, Ask::Questions(vec![question(false); 3]));
    let mut ui = Ui::open(cx, running(asks(vec![three, approval(2)])));
    ui.keys("ctrl-j");
    ui.hold("enter", 10);
    ui.keys("down enter");
    assert!(ui.calls.is_empty());
    ui.hold("enter", 10);
    let answer = ["Bulk", "Rows", "Bulk"].map(|label| vec![label.into()]);
    answered(&ui, 1, Answer::Choices(answer.to_vec()));
    ui.keys("ctrl-j");
    ui.hold("y", 10);
    answered(&ui, 2, Answer::Allow);
    assert!(ui.calls.is_empty() && ui.focused());
    assert_eq!(ui.text(), "");
}

#[gpui::test]
fn the_status_line_has_the_sign_of_the_card(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.live(asks(vec![approval(7)]));
    assert!(ui.cx.debug_bounds("status Some(Approval)").is_some());
    ui.live(asks(vec![questions(1)]));
    assert!(ui.cx.debug_bounds("status Some(Question)").is_some());
}

fn yes_or_no() -> Question {
    let choice = |label: &str| Choice {
        label: label.into(),
        text: String::new(),
        preview: None,
    };
    Question {
        header: "Urgent".into(),
        text: "Tell somebody right away?".into(),
        multi: false,
        choices_only: true,
        choices: vec![choice("Yes"), choice("No")],
    }
}

#[gpui::test]
fn a_question_with_fixed_choices_takes_no_other_words(cx: &mut TestAppContext) {
    let both = Ask::Questions(vec![yes_or_no(), question(false)]);
    let mut ui = Ui::open(cx, running(asks(vec![ask(3, both)])));
    assert!(ui.cx.debug_bounds("own-answer").is_none());
    // The composer keeps its words and sends them, as beside an approval.
    ui.keys("m e enter");
    let (id, _) = ui.sent("me");
    ui.reply(id, Ok(Reply::Done));
    ui.keys("ctrl-j 3 down down down");
    assert!(ui.cx.debug_bounds("marked-1").is_some());
    assert!(!ui.update(|p, w, cx| p.answer.focus_handle(cx).is_focused(w)));
    ui.keys("enter");
    // The next one does.
    assert!(ui.cx.debug_bounds("own-answer").is_some());
    ui.keys("enter");
    let answer = Answer::Choices(vec![vec!["No".into()], vec!["Bulk".into()]]);
    answered(&ui, 3, answer);

    // It is not the words that tell.
    let mut open = yes_or_no();
    open.choices_only = false;
    ui.live(asks(vec![ask(4, Ask::Questions(vec![open]))]));
    assert!(ui.cx.debug_bounds("Something else").is_some());
    for multi in [false, true] {
        let mut fixed = question(multi);
        fixed.choices_only = true;
        ui.live(asks(vec![ask(
            5 + i64::from(multi),
            Ask::Questions(vec![fixed]),
        )]));
        assert!(ui.cx.debug_bounds("choice-3").is_some());
        assert!(ui.cx.debug_bounds("own-answer").is_none());
    }
}

#[gpui::test]
fn a_question_without_choices_has_the_keyboard_in_its_field(cx: &mut TestAppContext) {
    let mut name = question(false);
    name.choices.clear();
    let both = Ask::Questions(vec![name.clone(), name]);
    let mut ui = Ui::open(cx, running(asks(vec![ask(3, both)])));
    assert!(ui.focused());
    assert!(ui.cx.debug_bounds("Your answer").is_some());
    ui.keys("ctrl-j o n e enter t w o enter");
    let answer = Answer::Choices(vec![vec!["one".into()], vec!["two".into()]]);
    answered(&ui, 3, answer);
}

/// The turn is over, and the agent still wants to know.
fn at_rest(asks: Vec<OpenAsk>) -> bc_proto::Transcript {
    let live = Live {
        asks,
        ..Default::default()
    };
    let mut t = running(live);
    t.page.turns[0].end = Some(End {
        at: now(),
        outcome: Outcome::Completed,
    });
    t
}

#[gpui::test]
fn a_question_stays_open_when_the_thread_rests(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, at_rest(vec![questions(1)]));
    for shown in ["card", "status Some(Question)", "answer"] {
        assert!(ui.cx.debug_bounds(shown).is_some(), "{shown}");
    }
    // There is no turn to stop.
    assert!(ui.cx.debug_bounds("stop").is_none());
    ui.keys("ctrl-.");
    assert!(ui.calls.is_empty());
    // The settings can be changed, and the list says what becomes of the question.
    ui.keys("ctrl-shift-a");
    assert!(ui.cx.debug_bounds("note").is_some());
    ui.keys("down enter");
    let (id, call) = ui.next();
    assert!(matches!(call, Call::Configure { .. }));
    ui.reply(id, Ok(Reply::Done));
    ui.keys("ctrl-j 2 enter");
    answered(&ui, 8, Answer::Choices(vec![vec!["Rows".into()]]));
    assert!(ui.focused());
}

#[gpui::test]
fn what_a_change_costs_stays_inside_the_list(cx: &mut TestAppContext) {
    let mut t = at_rest(vec![questions(1)]);
    t.live.background.push("server".into());
    let mut ui = Ui::open(cx, t);
    ui.keys("ctrl-shift-m");
    let list = ui.cx.debug_bounds("picker").unwrap();
    let note = ui.cx.debug_bounds("note").unwrap();
    assert!(note.right() < list.right(), "{note:?} {list:?}");
}
