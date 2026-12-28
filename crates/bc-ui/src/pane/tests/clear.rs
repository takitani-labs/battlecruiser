use super::pictures::{prompt, shown};
use super::*;
use bc_proto::Prompt;

const HERE: Place = Place::Thread(ONE);

#[gpui::test]
fn two_escapes_clear_it_and_undo_brings_it_back(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let all = prompt("see [Image #1] and [Image #2]", &[1, 2]);
    ui.news(all.clone());
    for _ in 0..2 {
        assert!(matches!(ui.next().1, Call::Picture { .. }));
    }
    ui.keys("escape");
    assert_eq!(ui.text(), all.text);
    ui.keys("escape");
    assert_eq!(ui.text(), "");
    assert!(ui.tiles().is_empty() && ui.focused());
    let save = ui.save(HERE, all.clone(), Prompt::default());
    ui.reply(save, Ok(Reply::Done));

    // What was written since then is undone first, also when it was deleted.
    ui.keys("a b");
    std::thread::sleep(STEP);
    ui.keys("ctrl-a backspace ctrl-z");
    assert_eq!(ui.text(), "ab");
    std::thread::sleep(STEP);
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "");
    assert!(ui.tiles().is_empty());
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), all.text);
    assert_eq!(ui.tiles(), shown([1, 2]));
    let save = ui.save(HERE, Prompt::default(), all.clone());
    ui.reply(save, Ok(Reply::Done));
    ui.keys("ctrl-z !");
    assert_eq!(ui.text(), format!("{}!", all.text));
}

#[gpui::test]
fn two_escapes_that_do_not_belong_together_clear_nothing(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a escape");
    ui.tick(1100);
    ui.keys("escape b escape c");
    assert_eq!(ui.text(), "abc");
    ui.hold("escape", 30);
    assert_eq!(ui.text(), "abc");
    ui.tick(1100);
    // The first one closes a list.
    ui.keys("ctrl-shift-a escape escape");
    assert_eq!(ui.text(), "abc");
    ui.keys("escape");
    assert_eq!(ui.text(), "");
}

#[gpui::test]
fn one_escape_too_many_does_not_stop_the_turn(cx: &mut TestAppContext) {
    let live = Live {
        activity: Activity::Working,
        ..Default::default()
    };
    let mut ui = Ui::open(cx, running(live));
    ui.keys("a escape escape escape escape");
    assert_eq!(ui.text(), "");
    let save = ui.saves(HERE, "");
    ui.reply(save, Ok(Reply::Done));
    assert!(ui.calls.is_empty());
    let why = "That Esc stopped nothing. Ctrl+. stops.";
    assert!(ui.cx.debug_bounds(why).is_some());
    ui.keys("b backspace escape");
    let stop = Call::Stop {
        thread: ONE,
        force: false,
    };
    assert_eq!(ui.next().1, stop);
}

#[gpui::test]
fn what_was_cleared_stays_with_its_message_and_thread(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("o l d escape escape n e w enter");
    let (send, _) = ui.sent("new");
    ui.reply(send, Ok(Reply::Done));
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "");
    ui.keys("o l d escape escape");
    ui.show(Showing::Thread(TWO));
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "");
}

#[gpui::test]
fn a_message_on_its_way_is_not_cleared(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a enter escape escape");
    let (send, _) = ui.sent("a");
    assert_eq!(ui.text(), "a");
    ui.error(send, ErrorCode::Denied);
    ui.keys("escape escape");
    assert_eq!(ui.text(), "");
    assert_eq!(ui.fault(), None);
}
