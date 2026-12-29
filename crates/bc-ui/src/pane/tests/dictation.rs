use super::*;
use crate::widgets::Look;
use bc_proto::{Feature, TranslationFlags};

const MIC: &str = "microphone";

fn heard(text: &str) -> Result<Reply, CallError> {
    translated(text, None)
}

fn translated(text: &str, translated: Option<Result<(), String>>) -> Result<Reply, CallError> {
    let text = text.into();
    Ok(Reply::Heard { text, translated })
}

impl Ui<'_> {
    /// Until the microphone is on. Returns the call that waits for the words.
    fn dictate(&mut self) -> u64 {
        self.keys("ctrl-shift-h");
        self.is_on()
    }

    fn is_on(&mut self) -> u64 {
        let id = self.asks(Call::Listen);
        self.reply(id, Ok(Reply::Done));
        self.asks(Call::Hear)
    }

    fn asks(&mut self, expected: Call) -> u64 {
        loop {
            let (id, call) = self.next();
            if !matches!(call, Call::SaveDraft { .. }) {
                assert_eq!(call, expected);
                return id;
            }
        }
    }

    fn stops(&mut self, keep: bool) {
        self.asks(Call::StopListening { keep });
    }

    /// Neither the microphone nor the agent gets a call.
    fn is_quiet(&mut self) {
        self.cx.run_until_parked();
        while !self.calls.is_empty() {
            let (_, call) = next_call(&self.calls);
            assert!(
                matches!(
                    call,
                    Call::SaveDraft { .. } | Call::Seen { .. } | Call::Close { .. }
                ),
                "{call:?}"
            );
        }
    }
}

#[gpui::test]
fn what_was_said_comes_in_at_the_caret_and_is_not_sent(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a b left");
    let hears = ui.dictate();
    ui.keys("c");
    ui.keys("ctrl-shift-h");
    ui.stops(true);
    assert_eq!(ui.update(|pane, _, _| pane.send_look()), Look::Off);
    // Again does nothing, for the words are on their way.
    ui.keys("ctrl-shift-h enter");
    ui.is_quiet();
    ui.reply(hears, heard("two words"));
    assert_eq!(ui.text(), "ac two words b");
    ui.keys("d");
    assert_eq!(ui.text(), "ac two words db");
    ui.is_quiet();
    ui.keys("enter");
    ui.sent("ac two words db");
}

#[gpui::test]
fn a_click_begins_and_ends_it_and_the_composer_keeps_the_keyboard(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.click(MIC);
    let hears = ui.is_on();
    assert!(ui.focused());
    ui.click(MIC);
    ui.stops(true);
    ui.reply(hears, heard("One."));
    ui.keys("h i");
    assert_eq!(ui.text(), "One. hi");
}

#[gpui::test]
fn enter_ends_it_and_the_next_one_sends(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a");
    let hears = ui.dictate();
    ui.keys("enter");
    ui.stops(true);
    ui.reply(hears, heard("b"));
    ui.is_quiet();
    ui.keys("enter");
    ui.sent("a b ");
}

#[gpui::test]
fn escape_forgets_what_was_said_and_does_not_stop_the_agent(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(Live::default()));
    // Then the button to stop the agent does not name it.
    let taken =
        |pane: &mut Pane, _: &mut Window, cx: &mut Context<Pane>| pane.status.read(cx).taken;
    for phase in 0..3 {
        assert!(!ui.update(taken));
        ui.keys("ctrl-shift-h");
        assert!(ui.update(taken));
        let listen = ui.asks(Call::Listen);
        let mut last = listen;
        if phase > 0 {
            ui.reply(listen, Ok(Reply::Done));
            last = ui.asks(Call::Hear);
        }
        if phase > 1 {
            ui.keys("ctrl-shift-h");
            ui.stops(true);
        }
        ui.keys("escape");
        ui.stops(false);
        // Whoever pressed it once more than there are steps.
        ui.keys("escape");
        ui.is_quiet();
        ui.reply(last, heard("Too late"));
        assert_eq!((ui.text(), ui.fault()), (String::new(), None));
        // Another key ends the run.
        ui.keys("a backspace");
    }
    ui.is_quiet();
    ui.keys("escape");
    let (_, call) = ui.next();
    assert!(matches!(call, Call::Stop { .. }), "{call:?}");
}

#[gpui::test]
fn the_words_go_to_the_thread_where_they_were_said(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a");
    let hears = ui.dictate();
    ui.show(Showing::Thread(TWO));
    ui.saves(Place::Thread(ONE), "a");
    ui.opened(Default::default());
    ui.draft("");
    ui.keys("b");
    // It ends from anywhere, and Escape and Enter are for the thread that shows.
    ui.keys("escape");
    ui.is_quiet();
    ui.click(MIC);
    ui.stops(true);
    ui.reply(hears, heard("two words"));
    assert_eq!(ui.text(), "b");
    ui.show(Showing::Thread(ONE));
    assert_eq!(ui.text(), "a\n\ntwo words");
}

#[gpui::test]
fn words_that_come_while_a_message_goes_out_stay_for_the_next_one(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a");
    let hears = ui.dictate();
    ui.keys("ctrl-shift-h");
    ui.stops(true);
    // Enter is for the microphone now. This is what came just before.
    ui.update(|pane, window, cx| {
        let dictation = pane.dictation.take();
        pane.send(window, cx);
        pane.dictation = dictation;
    });
    let (sent, _) = ui.sent("a");
    ui.reply(hears, heard("later"));
    ui.reply(sent, Ok(Reply::Done));
    assert_eq!(ui.text(), "later");
}

#[gpui::test]
fn a_failure_is_told_where_it_was_said_until_the_next_try(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("ctrl-shift-h");
    let listen = ui.asks(Call::Listen);
    ui.error(listen, ErrorCode::Busy);
    assert_eq!(ui.fault().as_deref(), Some("Try later."));
    let hears = ui.dictate();
    assert_eq!(ui.fault(), None);
    ui.error(hears, ErrorCode::Internal);
    assert_eq!(ui.fault().as_deref(), Some("Try later."));
    assert!(!ui.update(|pane, _, _| pane.is_dictating()));
}

#[gpui::test]
fn without_a_program_the_person_is_asked_for_one(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let asked = Rc::new(Cell::new(0));
    let count = asked.clone();
    let pane = ui.pane.clone();
    let hears = move |_, event: &PaneEvent, _: &mut App| {
        if matches!(event, PaneEvent::ChooseScribe) {
            count.set(count.get() + 1);
        }
    };
    ui.cx.update(|_, cx| cx.subscribe(&pane, hears).detach());
    ui.keys("ctrl-shift-h");
    let listen = ui.asks(Call::Listen);
    ui.error(listen, ErrorCode::NotFound);
    assert_eq!((asked.get(), ui.fault()), (1, None));
}

#[gpui::test]
fn turned_off_it_leaves_without_a_word(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let hears = ui.dictate();
    ui.push(ServerMsg::Off([Feature::Dictation].into()));
    ui.error(hears, ErrorCode::Gone);
    assert_eq!(ui.fault(), None);
    assert!(ui.cx.debug_bounds(MIC).is_none());
    ui.keys("ctrl-shift-h");
    ui.is_quiet();
}

#[gpui::test]
fn words_that_nobody_translated_are_there_with_the_reason(cx: &mut TestAppContext) {
    let why = "Not translated. No answer from Ollama.";
    let failed = || translated("arruma isso", Some(Err("No answer from Ollama.".into())));
    let mut ui = Ui::open(cx, Default::default());
    ui.push(ServerMsg::TranslationFlags(TranslationFlags {
        on_dictation: true,
        on_send: true,
    }));
    let hears = ui.dictate();
    ui.keys("ctrl-shift-h");
    ui.stops(true);
    ui.reply(hears, failed());
    assert_eq!(ui.text(), "arruma isso ");
    assert_eq!(ui.fault().as_deref(), Some(why));
    // It is stored like what was typed, and the reason stays until the next edit.
    ui.tick(500);
    let save = ui.saves(Place::Thread(ONE), "arruma isso ");
    ui.reply(save, Ok(Reply::Done));
    assert_eq!(ui.fault().as_deref(), Some(why));
    ui.keys("a");
    assert_eq!(ui.fault(), None);
    // They still wait for a translator.
    ui.keys("enter");
    ui.asks(Call::Translate {
        text: "arruma isso a".into(),
    });
    ui.keys("escape");

    // And where they were said, when that is another thread by now.
    let hears = ui.dictate();
    ui.keys("ctrl-shift-h");
    ui.stops(true);
    ui.show(Showing::Thread(TWO));
    ui.reply(hears, failed());
    assert_eq!((ui.text(), ui.fault()), (String::new(), None));
    ui.show(Showing::Thread(ONE));
    assert_eq!(ui.text(), "arruma isso a\n\narruma isso");
    assert_eq!(ui.fault().as_deref(), Some(why));
}

#[gpui::test]
fn only_the_daemon_knows_whether_it_translated_what_was_said(cx: &mut TestAppContext) {
    for (done, asks) in [(Some(Ok(())), false), (None, true)] {
        let mut ui = Ui::open(cx, Default::default());
        let hears = ui.dictate();
        // Too late for this recording.
        ui.push(ServerMsg::TranslationFlags(TranslationFlags {
            on_dictation: true,
            on_send: true,
        }));
        ui.keys("ctrl-shift-h");
        ui.stops(true);
        ui.reply(hears, translated("fix this", done));
        ui.keys("enter");
        if asks {
            ui.asks(Call::Translate {
                text: "fix this ".into(),
            });
        } else {
            ui.sent("fix this ");
        }
    }
}
