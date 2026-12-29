use super::*;
use bc_proto::SlashCommand;

fn answer(ui: &mut Ui<'_>, place: Place, commands: &[(&str, &[&str])]) {
    let (id, call) = ui.next();
    let account = AccountId(1);
    assert_eq!(call, Call::Commands { account, place });
    let commands = commands.iter().map(|(name, aliases)| SlashCommand {
        name: (*name).into(),
        description: "Does it".into(),
        aliases: aliases.iter().map(|a| (*a).into()).collect(),
    });
    ui.reply(id, Ok(Reply::Commands(commands.collect())));
}

const FEW: &[(&str, &[&str])] = &[
    ("review-pr", &[]),
    ("tools:tdd", &[]),
    ("clear", &["reset"]),
    ("pr", &[]),
];

fn open<'a>(cx: &'a mut TestAppContext) -> Ui<'a> {
    let mut ui = Ui::open(cx, Default::default());
    ui.cx.simulate_input("/");
    answer(&mut ui, Place::Thread(ONE), FEW);
    ui
}

fn is_open(ui: &mut Ui<'_>) -> bool {
    ui.cx.debug_bounds("commands").is_some()
}

#[gpui::test]
fn a_slash_shows_every_command_in_the_order_of_the_daemon(cx: &mut TestAppContext) {
    let mut ui = open(cx);
    assert!(is_open(&mut ui));
    ui.update(|pane, _, _| assert_eq!(pane.slash.shown, [0, 1, 2, 3]));
    ui.cx.simulate_keystrokes("down enter");
    assert_eq!(ui.text(), "/tools:tdd ");
    assert!(!is_open(&mut ui));
    // Nothing went yet: the arguments follow.
    ui.cx.simulate_input("now");
    assert!(!is_open(&mut ui));
    ui.cx.simulate_keystrokes("enter");
    ui.sent("/tools:tdd now");
}

#[gpui::test]
fn typing_finds_a_name_a_word_in_it_and_an_alias(cx: &mut TestAppContext) {
    let mut ui = open(cx);
    ui.cx.simulate_input("pr");
    // The whole name comes before one that is used more.
    ui.update(|pane, _, _| assert_eq!(pane.slash.shown, [3, 0]));
    ui.cx.simulate_keystrokes("backspace backspace");
    ui.cx.simulate_input("res");
    ui.update(|pane, _, _| assert_eq!(pane.slash.shown, [2]));
    ui.cx.simulate_keystrokes("tab");
    assert_eq!(ui.text(), "/clear ");
}

#[gpui::test]
fn enter_sends_a_name_that_is_complete(cx: &mut TestAppContext) {
    let mut ui = open(cx);
    ui.cx.simulate_input("pr");
    ui.cx.simulate_keystrokes("enter");
    ui.sent("/pr");
    assert!(!is_open(&mut ui));
}

#[gpui::test]
fn a_click_picks_and_leaves_the_caret_in_the_message(cx: &mut TestAppContext) {
    let mut ui = open(cx);
    ui.click("command 2");
    assert_eq!(ui.text(), "/clear ");
    ui.cx.simulate_input("x");
    assert_eq!(ui.text(), "/clear x");
}

#[gpui::test]
fn up_from_the_first_goes_to_the_last(cx: &mut TestAppContext) {
    let mut ui = open(cx);
    ui.cx.simulate_keystrokes("up tab");
    assert_eq!(ui.text(), "/pr ");
}

#[gpui::test]
fn escape_closes_it_until_the_message_begins_anew(cx: &mut TestAppContext) {
    let mut ui = open(cx);
    ui.cx.simulate_keystrokes("escape");
    assert_eq!(ui.text(), "/");
    ui.cx.simulate_input("re");
    assert!(!is_open(&mut ui));
    ui.cx.simulate_keystrokes("backspace backspace backspace");
    ui.cx.simulate_input("/");
    // Those from before are there at once.
    assert!(is_open(&mut ui));
}

#[gpui::test]
fn a_path_and_a_sentence_open_nothing(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.cx.simulate_input("a /");
    assert!(!is_open(&mut ui));
    assert!(!ui.update(|pane, _, _| pane.slash.query.is_some()));
    let paths = ["/home/alex", "/re view"].map(|t| super::super::slash::query(&t.into()));
    assert_eq!(paths, [None, None]);
}

#[gpui::test]
fn a_new_thread_has_the_commands_of_its_project(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(NEW);
    ui.draft("");
    ui.cx.simulate_input("/");
    answer(&mut ui, Place::NewIn(PROJECT), FEW);
    assert!(is_open(&mut ui));
}

#[gpui::test]
fn a_failure_says_so_and_enter_still_sends(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.cx.simulate_input("/");
    let (id, _) = ui.next();
    ui.error(id, ErrorCode::Internal);
    assert!(is_open(&mut ui));
    ui.cx.simulate_input("pr");
    ui.cx.simulate_keystrokes("enter");
    ui.sent("/pr");
}

#[gpui::test]
fn thousands_draw_only_what_fits_and_all_can_be_reached(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.cx.simulate_input("/");
    let names: Vec<String> = (0..5000).map(|n| format!("skill-{n}")).collect();
    let many: Vec<(&str, &[&str])> = names.iter().map(|n| (n.as_str(), &[][..])).collect();
    answer(&mut ui, Place::Thread(ONE), &many);
    assert!(ui.cx.debug_bounds("command 0").is_some());
    assert!(ui.cx.debug_bounds("command 100").is_none());
    ui.cx.simulate_keystrokes("up");
    assert!(ui.cx.debug_bounds("command 4999").is_some());
}
