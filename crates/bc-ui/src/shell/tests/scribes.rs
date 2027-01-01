use super::panel::press;
use super::shortcuts::ONE;
use super::*;
use bc_proto::{CallError, Dictation, ErrorCode, Scribe};

fn chosen(scribe: Option<Scribe>, command: &str) -> Dictation {
    Dictation {
        scribe,
        command: command.into(),
    }
}

/// With what the daemon knows.
fn open<'a>(
    cx: &'a mut TestAppContext,
    dictation: Dictation,
    found: &[Scribe],
) -> (Fixture, &'a mut VisualTestContext) {
    let (app, cx) = setup(cx, snapshot(1));
    app.opened(ONE, Default::default(), cx);
    key(cx, "ctrl-, ctrl-, ctrl-, ctrl-, ctrl-, ctrl-,");
    assert_eq!(app.call().1, Call::LookForAccounts);
    focused(cx, context::SCRIBES);
    known(&app, dictation, found, cx);
    (app, cx)
}

fn known(app: &Fixture, dictation: Dictation, found: &[Scribe], cx: &mut VisualTestContext) {
    let (id, call) = app.call();
    assert_eq!(call, Call::Dictation);
    let found = found.to_vec();
    app.reply(id, Reply::Dictation { dictation, found }, cx);
}

fn ticks(cx: &mut VisualTestContext) -> Vec<&'static str> {
    [
        "Voxtype true",
        "Superwhisper true",
        "Your own command true",
        "no Voxtype",
        "no Superwhisper",
    ]
    .into_iter()
    .filter(|name| cx.debug_bounds(name).is_some())
    .collect()
}

#[gpui::test]
fn without_a_choice_the_first_that_is_there_has_the_tick(cx: &mut TestAppContext) {
    use Scribe::*;
    for (found, expected) in [
        (&[][..], &["no Voxtype", "no Superwhisper"][..]),
        (&[Voxtype, Superwhisper], &["Voxtype true"]),
        (&[Superwhisper], &["Superwhisper true", "no Voxtype"]),
    ] {
        let (_, cx) = open(cx, Dictation::default(), found);
        assert_eq!(ticks(cx), expected);
    }
    let (_, cx) = open(cx, chosen(Some(Command), "x"), &[Voxtype, Superwhisper]);
    assert_eq!(ticks(cx), ["Your own command true"]);
}

#[gpui::test]
fn a_row_chooses_its_program_when_the_daemon_says_so(cx: &mut TestAppContext) {
    use Scribe::*;
    let (app, cx) = open(cx, chosen(None, "mine"), &[Voxtype, Superwhisper]);
    key(cx, "down space space");
    let (id, call) = app.call();
    let superwhisper = Call::DictateWith(chosen(Some(Superwhisper), "mine"));
    assert_eq!(call, superwhisper);
    assert!(app.sent.is_empty());
    assert_eq!(ticks(cx), ["Voxtype true"]);
    app.reply(id, Reply::Done, cx);
    assert_eq!(ticks(cx), ["Superwhisper true"]);
    press(cx, "scribe Voxtype");
    let (id, _) = app.call();
    let error = CallError {
        code: ErrorCode::Internal,
        message: "Disk full.".into(),
    };
    app.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
    cx.run_until_parked();
    assert_eq!(ticks(cx), ["Superwhisper true"]);
    assert!(cx.debug_bounds("Disk full.").is_some());
}

#[gpui::test]
fn enter_in_the_field_chooses_the_command(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, Dictation::default(), &[]);
    press(cx, "scribe Your own command");
    assert!(app.sent.is_empty());
    assert!(cx.debug_bounds("Write the command first.").is_some());
    focused(cx, "Input");
    cx.simulate_input(" w $AUDIO ");
    key(cx, "enter");
    let (id, call) = app.call();
    let mine = chosen(Some(Scribe::Command), "w $AUDIO");
    assert_eq!(call, Call::DictateWith(mine));
    app.reply(id, Reply::Done, cx);
    assert!(ticks(cx).contains(&"Your own command true"));
    // The field is the last of the rows.
    key(cx, "down up space");
    let superwhisper = chosen(Some(Scribe::Superwhisper), "w $AUDIO");
    assert_eq!(app.call().1, Call::DictateWith(superwhisper));
    key(cx, "escape");
    assert!(!app.dialog(cx));
}

#[gpui::test]
fn the_composer_opens_it_when_nothing_writes(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    app.opened(ONE, Default::default(), cx);
    key(cx, "ctrl-shift-h");
    let listen = loop {
        let (id, call) = app.call();
        if call == Call::Listen {
            break id;
        }
    };
    let error = CallError {
        code: ErrorCode::NotFound,
        message: "Nothing.".into(),
    };
    app.store
        .update(cx, |s, cx| s.reply(listen, Err(error), cx));
    cx.run_until_parked();
    focused(cx, context::SCRIBES);
    known(&app, Dictation::default(), &[], cx);
    // Without the feature there is nothing to choose.
    app.push(ServerMsg::Off([Feature::Dictation].into()), cx);
    focused(cx, context::FEATURES);
    assert!(cx.debug_bounds("section Dictation").is_none());
    key(cx, "ctrl-, ctrl-, ctrl-, ctrl-,");
    focused(cx, context::TRANSLATION);
    key(cx, "ctrl-, ctrl-, ctrl-, ctrl-,");
    focused(cx, context::SHORTCUTS);
    key(cx, "ctrl-,");
    focused(cx, context::ACCOUNTS);
}
