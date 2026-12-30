use super::*;
use crate::widgets::Look;
use bc_proto::{Feature, TranslationFlags};

const MIC: &str = "microphone";
const BAR: &str = "recording bar";
const DONE: &str = "dictation-done";
const CANCEL: &str = "dictation-cancel";
const METER: &str = "sound meter";
const MUTED: &str = "No sound, check if muted";

fn heard(text: &str) -> Result<Reply, CallError> {
    translated(text, None)
}

fn translated(text: &str, translated: Option<Result<(), String>>) -> Result<Reply, CallError> {
    let text = text.into();
    Ok(Reply::Heard { text, translated })
}

impl Ui<'_> {
    fn shows(&mut self, name: &'static str) -> bool {
        self.cx.debug_bounds(name).is_some()
    }

    fn level(&mut self, listen: u64, level: u8) {
        self.push(ServerMsg::SoundLevel { listen, level });
    }

    fn idle(&mut self, listen: u64) {
        // The composer's caret blinks while it has focus.
        self.update(|p, w, cx| p.focus_transcript(w, cx));
        self.tick(500);
        let before = self.draws.get();
        self.level(listen, 10);
        self.tick(3000);
        assert_eq!(self.draws.get(), before);
    }

    /// Returns the Listen and Hear call ids.
    fn dictate(&mut self) -> (u64, u64) {
        self.keys("ctrl-shift-h");
        self.is_on()
    }

    fn is_on(&mut self) -> (u64, u64) {
        let listen = self.asks(Call::Listen);
        self.reply(listen, Ok(Reply::Done));
        (listen, self.asks(Call::Hear))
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
fn the_bar_follows_the_microphone_and_gives_focus_back_to_the_composer(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    assert!(!ui.shows(BAR));
    ui.keys("ctrl-shift-h");
    assert!(ui.shows(BAR) && ui.shows("Starting microphone") && ui.shows("spinner"));
    assert!(ui.shows(CANCEL) && !ui.shows(DONE));
    ui.tick(400);
    let (listen, hears) = ui.is_on();
    assert!(ui.shows("Listening") && ui.shows("0:00") && ui.shows(DONE));
    assert!(!ui.shows("spinner") && !ui.shows(METER));
    ui.tick(1000);
    assert!(ui.shows("0:01"));
    ui.tick(64000);
    assert!(ui.shows("1:05") && !ui.shows(MUTED) && !ui.shows(METER));
    ui.click(DONE);
    ui.stops(true);
    assert!(ui.focused());
    assert!(ui.shows(BAR) && ui.shows("Writing it down") && ui.shows("spinner"));
    assert!(ui.shows(CANCEL) && !ui.shows(DONE));
    ui.reply(hears, heard("One."));
    assert!(!ui.shows(BAR) && !ui.shows("spinner"));
    assert_eq!(ui.text(), "One. ");
    ui.idle(listen);
}

#[gpui::test]
fn the_recording_buttons_work_without_focus_but_only_show_keys_in_the_composer(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::open(cx, Default::default());
    let (_, hears) = ui.dictate();
    assert!(ui.shows("dictation-enter") && ui.shows("dictation-esc"));
    ui.update(|p, w, cx| p.focus_transcript(w, cx));
    assert!(!ui.focused());
    assert!(!ui.shows("dictation-enter") && !ui.shows("dictation-esc"));
    ui.click(DONE);
    ui.stops(true);
    assert!(ui.focused() && ui.shows("dictation-esc"));
    ui.update(|p, w, cx| p.focus_transcript(w, cx));
    assert!(!ui.shows("dictation-esc"));
    ui.click(CANCEL);
    ui.stops(false);
    ui.reply(hears, heard("Discarded."));
    assert!(ui.focused() && !ui.shows(BAR));
    assert_eq!(ui.text(), "");
}

#[gpui::test]
fn cancel_is_available_throughout_dictation(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    for phase in 0..3 {
        ui.keys("ctrl-shift-h");
        let listen = ui.asks(Call::Listen);
        let mut last = listen;
        if phase > 0 {
            ui.reply(last, Ok(Reply::Done));
            last = ui.asks(Call::Hear);
        }
        if phase > 1 {
            ui.click(DONE);
            ui.stops(true);
        }
        ui.click(CANCEL);
        ui.stops(false);
        assert!(ui.focused());
        assert!(!ui.shows(BAR));
        ui.reply(last, heard("Too late."));
        assert_eq!(ui.text(), "");
        ui.idle(listen);
    }
}

#[gpui::test]
fn the_meter_warns_only_until_it_hears_sound(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("ctrl-shift-h");
    let listen = ui.asks(Call::Listen);
    ui.level(listen, 0);
    ui.tick(400);
    ui.reply(listen, Ok(Reply::Done));
    ui.asks(Call::Hear);
    assert!(ui.shows(METER) && !ui.shows("Listening"));
    ui.tick(1999);
    ui.level(listen, 0);
    assert!(!ui.shows(MUTED));
    ui.tick(1);
    assert!(ui.shows(MUTED));
    ui.level(listen, 1);
    assert!(!ui.shows(MUTED));
    for _ in 0..30 {
        ui.level(listen, 0);
        ui.tick(80);
    }
    assert!(!ui.shows(MUTED));
    ui.keys("escape");
    ui.stops(false);
    let (listen, _) = ui.dictate();
    assert!(ui.shows("Listening") && !ui.shows(METER));
    ui.tick(2100);
    assert!(!ui.shows(MUTED));
    ui.level(listen, 0);
    assert!(ui.shows(MUTED));
}

#[gpui::test]
fn a_cancelled_recording_cannot_hide_the_next_muted_warning(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let (old, hears) = ui.dictate();
    ui.keys("escape");
    ui.stops(false);
    ui.keys("ctrl-shift-h");
    let listen = ui.asks(Call::Listen);
    ui.level(old, 255);
    ui.reply(listen, Ok(Reply::Done));
    ui.asks(Call::Hear);
    ui.level(old, 255);
    assert!(!ui.shows(METER));
    ui.error(hears, ErrorCode::Gone);
    ui.level(listen, 0);
    ui.tick(2000);
    assert!(ui.shows(METER) && ui.shows(MUTED));
    ui.level(old, 255);
    assert!(ui.shows(MUTED));
    ui.level(listen, 255);
    assert!(!ui.shows(MUTED));
}

#[gpui::test]
fn the_meter_draws_a_tall_bar_for_sound_and_scrolls_it_left(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let (listen, _) = ui.dictate();
    ui.level(listen, 0);
    let quiet = ui.cx.debug_bounds("sound bar 23").unwrap();
    assert_eq!(quiet.size.height, gpui::px(3.));
    ui.level(listen, 255);
    let loud = ui.cx.debug_bounds("sound bar 23").unwrap();
    assert_eq!(loud.size.height, gpui::px(24.));
    assert_eq!(
        ui.cx.debug_bounds("sound bar 22").unwrap().size.height,
        quiet.size.height
    );
    ui.level(listen, 0);
    let previous = ui.cx.debug_bounds("sound bar 22").unwrap();
    assert!(previous.left() < loud.left());
    assert_eq!(previous.size.height, loud.size.height);
    assert_eq!(ui.cx.debug_bounds("sound bar 23").unwrap(), quiet);
}

#[gpui::test]
fn levels_and_seconds_leave_the_store_pane_and_transcript_alone(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let (listen, _) = ui.dictate();
    let before = ui.update(|p, _, cx| p.last_frame(cx));
    let told = Rc::new(Cell::new(0));
    let (store, pane) = (told.clone(), told.clone());
    let _subscriptions = ui.cx.update(|_, cx| {
        [
            cx.observe(&ui.store, move |_, _| store.set(store.get() + 1)),
            cx.observe(&ui.pane, move |_, _| pane.set(pane.get() + 1)),
        ]
    });
    ui.level(listen, 147);
    ui.tick(1000);
    assert!(ui.shows(METER) && ui.shows("0:01"));
    assert_eq!(told.get(), 0);
    assert!(Rc::ptr_eq(&before, &ui.update(|p, _, cx| p.last_frame(cx))));
}

#[gpui::test]
fn the_bar_fits_above_each_composer_even_with_the_warning(cx: &mut TestAppContext) {
    for showing in [NEW, Showing::Thread(ONE)] {
        let mut ui = Ui::new(cx, shell());
        ui.show(showing);
        if showing != NEW {
            ui.opened(Default::default());
        }
        ui.draft("");
        let (listen, _) = ui.dictate();
        ui.level(listen, 0);
        ui.tick(2100);
        for width in [1200., 640., 400., 300.] {
            ui.cx
                .simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
            ui.cx.run_until_parked();
            let bar = ui.cx.debug_bounds(BAR).unwrap();
            let composer = ui.cx.debug_bounds("composer").unwrap();
            assert_eq!(
                (bar.left(), bar.right()),
                (composer.left(), composer.right())
            );
            assert!(bar.bottom() < composer.top());
            for name in [METER, MUTED, "0:02", DONE, CANCEL] {
                let item = ui.cx.debug_bounds(name).unwrap();
                assert!(
                    item.left() >= bar.left()
                        && item.right() <= bar.right()
                        && item.top() >= bar.top()
                        && item.bottom() <= bar.bottom(),
                    "{name} at {width}: {item:?} in {bar:?}"
                );
            }
        }
    }
}

#[gpui::test]
fn what_was_said_comes_in_at_the_caret_and_is_not_sent(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a b left");
    let (_, hears) = ui.dictate();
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
    let (_, hears) = ui.is_on();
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
    let (_, hears) = ui.dictate();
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
    let (listen, hears) = ui.dictate();
    ui.show(Showing::Thread(TWO));
    assert!(!ui.shows(BAR));
    ui.saves(Place::Thread(ONE), "a");
    ui.opened(Default::default());
    ui.draft("");
    ui.idle(listen);
    ui.update(|p, w, cx| p.focus_composer(w, cx));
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
    let (_, hears) = ui.dictate();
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
    assert!(!ui.shows(BAR));
    assert_eq!(ui.fault().as_deref(), Some("Try later."));
    let (_, hears) = ui.dictate();
    assert_eq!(ui.fault(), None);
    ui.error(hears, ErrorCode::Internal);
    assert!(!ui.shows(BAR));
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
fn words_already_heard_survive_turning_dictation_off_in_the_same_batch(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let (listen, id) = ui.dictate();
    ui.level(listen, 147);
    assert!(ui.shows(BAR));
    let messages = [
        ServerMsg::Reply {
            id,
            result: heard("Keep these words."),
        },
        ServerMsg::Off([Feature::Dictation].into()),
    ];
    let batch = messages
        .into_iter()
        .map(|msg| Event::Message(Box::new(msg)))
        .collect();
    ui.store.update(ui.cx, |store, cx| store.receive(batch, cx));
    ui.cx.run_until_parked();
    assert!(!ui.shows(BAR) && !ui.shows(MIC));
    assert_eq!(ui.text(), "Keep these words. ");
    assert!(!ui.update(|p, _, _| p.is_dictating()));
    ui.idle(listen);
    ui.is_quiet();
}

#[gpui::test]
fn turned_off_it_leaves_without_a_word(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let (listen, hears) = ui.dictate();
    ui.push(ServerMsg::Off([Feature::Dictation].into()));
    assert!(!ui.shows(BAR));
    ui.idle(listen);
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
    let (_, hears) = ui.dictate();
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
    let (_, hears) = ui.dictate();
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
        let (_, hears) = ui.dictate();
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

#[gpui::test]
fn a_remote_window_cannot_turn_on_the_hosts_microphone(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.store.update(ui.cx, |store, _| {
        store.fake_remote("desk");
        assert!(store.has(Feature::Dictation));
    });
    ui.update(|_, _, cx| cx.notify());
    assert!(!ui.shows(MIC));
    ui.keys("ctrl-shift-h");
    assert_eq!(
        ui.fault().as_deref(),
        Some("Dictation uses the microphone on the remote computer.")
    );
    assert!(!ui.shows(BAR));
    ui.is_quiet();
}
