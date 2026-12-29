use super::*;
use bc_proto::SlashCommand;

fn asked(ui: &mut Ui<'_>) -> (u64, (AccountId, Place)) {
    loop {
        if let (id, Call::Commands { account, place }) = crate::store::any_call(&ui.calls) {
            return (id, (account, place));
        }
    }
}

fn answer(ui: &mut Ui<'_>, place: Place, commands: &[(&str, &[&str])]) {
    let (id, asked) = asked(ui);
    assert_eq!(asked, (AccountId(1), place));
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
    answer(&mut ui, Place::NewIn(PROJECT), FEW);
    ui
}

fn wait(ui: &mut Ui<'_>) {
    ui.cx.executor().advance_clock(Duration::from_millis(301));
    ui.cx.run_until_parked();
}

#[gpui::test]
fn a_thread_that_stays_open_has_them_before_the_slash(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.update(|pane, _, _| pane.slash.expects = true);
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    wait(&mut ui);
    // Typed while they are on their way: nobody asks twice.
    ui.cx.simulate_input("/");
    answer(&mut ui, Place::NewIn(PROJECT), FEW);
    assert!(is_open(&mut ui));
    ui.cx.simulate_keystrokes("backspace");
    wait(&mut ui);
    // The second thread works in the same folder.
    ui.show(Showing::Thread(TWO));
    wait(&mut ui);
    while !ui.calls.is_empty() {
        let (_, call) = crate::store::any_call(&ui.calls);
        assert!(!matches!(call, Call::Commands { .. }), "known already");
    }
    ui.cx.simulate_input("/");
    assert!(is_open(&mut ui));
    assert_eq!(asked(&mut ui).1, (AccountId(1), Place::NewIn(PROJECT)));
    while !ui.calls.is_empty() {
        let (_, call) = crate::store::any_call(&ui.calls);
        assert!(!matches!(call, Call::Commands { .. }), "asked twice");
    }
}

#[gpui::test]
fn a_worktree_has_its_own(cx: &mut TestAppContext) {
    let mut shell = shell();
    shell.threads[0].worktree = Some(bc_proto::Worktree {
        branch: None,
        base: None,
        folder: "/repo/importer--worktrees/x".into(),
        removed: false,
    });
    let mut ui = Ui::new(cx, shell);
    ui.update(|pane, _, _| pane.slash.expects = true);
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    wait(&mut ui);
    let draws = ui.draws.get();
    answer(&mut ui, Place::Thread(ONE), FEW);
    assert_eq!(ui.draws.get(), draws);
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
fn it_opens_at_any_word_and_keeps_what_is_around(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.cx.simulate_input("é then  end");
    ui.cx.simulate_keystrokes("left left left left");
    ui.cx.simulate_input("/");
    answer(&mut ui, Place::NewIn(PROJECT), FEW);
    assert!(is_open(&mut ui));
    ui.cx.simulate_input("cl");
    ui.cx.simulate_keystrokes("enter");
    assert_eq!(ui.text(), "é then /clear  end");
    ui.cx.simulate_input("x");
    assert_eq!(ui.text(), "é then /clear x end");
    assert!(!is_open(&mut ui));
}

#[gpui::test]
fn a_space_or_a_name_that_nothing_has_is_just_text(cx: &mut TestAppContext) {
    let mut ui = open(cx);
    ui.cx.simulate_input(" 2 /");
    answer(&mut ui, Place::NewIn(PROJECT), FEW);
    assert!(is_open(&mut ui));
    // Its letters are in `tools:tdd` one after the other, but nobody means that.
    ui.cx.simulate_input("tsd");
    assert!(!is_open(&mut ui));
    ui.cx.simulate_keystrokes("enter");
    ui.sent("/ 2 /tsd");
}

#[test]
fn a_path_an_address_and_a_fraction_are_no_commands() {
    let query = |text: &str| super::super::slash::query(&text.into(), text.len());
    for text in ["/home/alex", "https://a", "1/2", "/re view", "and/or"] {
        assert_eq!(query(text), None, "{text}");
    }
    assert_eq!(query("see\n/re").as_deref(), Some("re"));
    assert_eq!(query(&format!("/{}", "é".repeat(300))), None);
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
    let (id, _) = asked(&mut ui);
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
    answer(&mut ui, Place::NewIn(PROJECT), &many);
    assert!(ui.cx.debug_bounds("command 0").is_some());
    assert!(ui.cx.debug_bounds("command 100").is_none());
    ui.cx.simulate_keystrokes("up");
    assert!(ui.cx.debug_bounds("command 4999").is_some());
}
