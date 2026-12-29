use super::*;
use bc_proto::{Feature, QuickReply, Suggestion};

fn suggest(ui: &mut Ui<'_>, turn: i64) {
    let mut row = thread(ONE);
    row.suggestion = Some(Suggestion {
        turn: TurnId(turn),
        text: "Run the tests".into(),
    });
    ui.push(ServerMsg::Thread(row));
}

fn answer_replies(ui: &mut Ui<'_>, texts: &[&str]) {
    let (id, call) = crate::store::any_call(&ui.calls);
    assert_eq!(
        call,
        Call::QuickReplies {
            project: Some(PROJECT)
        }
    );
    ui.reply(
        id,
        Ok(Reply::QuickReplies(
            texts
                .iter()
                .map(|text| QuickReply {
                    norm: text.trim_end_matches('!').to_lowercase(),
                    text: (*text).into(),
                    pinned: true,
                })
                .collect(),
        )),
    );
}

fn replies(ui: &mut Ui<'_>) {
    answer_replies(ui, &["Go!"]);
    assert!(ui.cx.debug_bounds("quick reply 0").is_some());
}

#[gpui::test]
fn reordering_chips_during_a_click_cannot_send_the_replacement(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.push(ServerMsg::QuickRepliesChanged);
    answer_replies(&mut ui, &["Go!", "Stop"]);
    let point = ui.cx.debug_bounds("quick reply 0").unwrap().center();
    ui.cx
        .simulate_mouse_down(point, gpui::MouseButton::Left, Modifiers::none());
    ui.push(ServerMsg::QuickRepliesChanged);
    answer_replies(&mut ui, &["Stop", "Go!"]);
    ui.cx
        .simulate_mouse_up(point, gpui::MouseButton::Left, Modifiers::none());
    ui.cx.run_until_parked();
    assert!(ui.calls.is_empty());
    assert_eq!(ui.text(), "");
    ui.click("quick reply 0");
    ui.sent("Stop");
}

#[gpui::test]
fn chips_and_suggestions_wait_for_an_empty_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    answer_replies(&mut ui, &["Go!"]);
    suggest(&mut ui, 7);
    assert!(ui.cx.debug_bounds("quick reply 0").is_none());
    assert!(ui.cx.debug_bounds("next prompt").is_none());
    assert!(!ui.update(|pane, w, cx| pane.accept_suggestion(w, cx)));
    assert_eq!(ui.text(), "");
    ui.draft("");
    assert!(ui.cx.debug_bounds("quick reply 0").is_some());
    assert!(ui.cx.debug_bounds("next prompt").is_some());
}

#[gpui::test]
fn replies_follow_late_thread_metadata_and_feature_changes(cx: &mut TestAppContext) {
    let mut initial = shell();
    initial.threads.clear();
    let mut ui = Ui::new(cx, initial);
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    let (global, call) = crate::store::any_call(&ui.calls);
    assert_eq!(call, Call::QuickReplies { project: None });
    ui.draft("");
    ui.push(ServerMsg::Thread(thread(ONE)));
    replies(&mut ui);
    ui.reply(global, Ok(Reply::QuickReplies(vec![])));
    assert!(ui.cx.debug_bounds("quick reply 0").is_some());
    ui.push(ServerMsg::Thread(thread(TWO)));
    ui.push(ServerMsg::Off([Feature::QuickReplies].into()));
    assert!(ui.cx.debug_bounds("quick reply 0").is_none());
    assert!(ui.calls.is_empty());
    ui.push(ServerMsg::Off(Default::default()));
    replies(&mut ui);
}

#[gpui::test]
fn click_sends_once_and_shift_click_edits(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.push(ServerMsg::QuickRepliesChanged);
    replies(&mut ui);
    ui.click("quick reply 0");
    let (id, _) = ui.sent("Go!");
    assert!(ui.sending());
    assert!(ui.cx.debug_bounds("quick reply 0").is_none());
    ui.reply(id, Ok(Reply::Done));
    ui.push(ServerMsg::Off([Feature::QuickReplies].into()));
    assert!(ui.cx.debug_bounds("quick reply 0").is_none());
    ui.push(ServerMsg::Off(Default::default()));
    replies(&mut ui);
    let center = ui.cx.debug_bounds("quick reply 0").unwrap().center();
    ui.cx.simulate_click(
        center,
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    ui.cx.run_until_parked();
    assert!(ui.focused() && !ui.sending());
    assert!(ui.calls.is_empty());
    assert_eq!(ui.text(), "Go!");
    assert!(ui.cx.debug_bounds("quick reply 0").is_none());
    ui.keys("x");
    assert_eq!(ui.text(), "Go!x");
}

#[gpui::test]
fn tab_right_and_the_badge_insert_without_sending(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    suggest(&mut ui, 7);
    for key in ["tab", "right", "click"] {
        assert_eq!(
            ui.update(|pane, _, _| pane.placeholder.clone()),
            "Run the tests"
        );
        if key == "click" {
            ui.click("next prompt");
        } else {
            ui.keys(key);
        }
        assert_eq!(ui.text(), "Run the tests", "{key}");
        assert!(ui.focused() && !ui.sending() && ui.calls.is_empty());
        assert!(ui.cx.debug_bounds("next prompt").is_none());
        ui.keys("x left right y");
        assert_eq!(ui.text(), "Run the testsxy");
        ui.keys("ctrl-a backspace");
    }
}

#[gpui::test]
fn escape_dismisses_only_this_turn_and_off_restores_the_placeholder(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let placeholder = |ui: &mut Ui<'_>| ui.update(|pane, _, _| pane.placeholder.clone());
    let normal = placeholder(&mut ui);
    assert!(normal.starts_with("Message "));
    suggest(&mut ui, 3);
    assert!(ui.cx.debug_bounds("next prompt").is_some());
    ui.keys("escape");
    assert_eq!(placeholder(&mut ui), normal);
    suggest(&mut ui, 3);
    assert!(ui.cx.debug_bounds("next prompt").is_none());
    suggest(&mut ui, 4);
    assert_eq!(placeholder(&mut ui), "Run the tests");
    ui.push(ServerMsg::Off([Feature::NextPrompt].into()));
    suggest(&mut ui, 5);
    assert_eq!(placeholder(&mut ui), normal);
    assert!(ui.cx.debug_bounds("next prompt").is_none());
}

#[gpui::test]
fn how_to_bring_back_what_was_cleared_comes_before_a_suggestion(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    suggest(&mut ui, 7);
    ui.keys("o l d escape escape");
    ui.kept(Place::Thread(ONE), "old");
    assert_eq!(
        ui.update(|pane, _, _| pane.placeholder.clone()),
        keys::called("Cleared. Up or Ctrl+Z brings it back.")
    );
    assert!(ui.cx.debug_bounds("next prompt").is_none());
    ui.keys("right");
    assert_eq!(ui.text(), "");
    ui.keys("up");
    assert_eq!(ui.text(), "old");
    ui.keys("enter");
    let (send, _) = ui.sent("old");
    ui.reply(send, Ok(Reply::Done));
    assert!(ui.cx.debug_bounds("next prompt").is_some());
}
