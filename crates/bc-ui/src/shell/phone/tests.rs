use super::view::seen;
use super::*;
use crate::link::{Down, Event};
use crate::shell::tests::{Fixture, focused, hold, key, setup, snapshot};
use crate::store::next_watch;
use bc_proto::{CallError, Phone};
use gpui::{Keystroke, Modifiers, TestAppContext, VisualTestContext, size};
use std::{cell::Cell, rc::Rc};

const URL: &str = "https://desk.tail1234.ts.net:7447";
const LONG_URL: &str =
    "https://mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm.tail1234.ts.net:7447";

fn on() -> Access {
    Access::On { url: URL.into() }
}

fn blocked() -> Access {
    let why = "Tailscale is not connected on this computer.".into();
    Access::Blocked { why }
}

fn phones(access: Access, ids: impl IntoIterator<Item = i64>) -> Phones {
    let paired = ids.into_iter().map(|id| Phone {
        id: PhoneId(id),
        name: "iPhone".into(),
        paired: 1_000,
        seen: 2_000,
        here: false,
    });
    Phones {
        access,
        code: None,
        paired: paired.collect(),
        reached: false,
    }
}

fn code(until: Millis) -> PairingCode {
    let code = "7KQ2-MX4P".into();
    PairingCode { code, until }
}

struct Ui<'a> {
    app: Fixture,
    view: Entity<PhoneView>,
    cx: &'a mut VisualTestContext,
}

impl<'a> Ui<'a> {
    fn open(cx: &'a mut TestAppContext) -> Self {
        let (app, cx) = setup(cx, snapshot(3));
        key(cx, "ctrl-shift-p");
        let view = app
            .shell
            .read_with(cx, |s, _| match &s.layer.as_ref().unwrap().content {
                Dialog::Phone(view, _) => view.clone(),
                _ => panic!(),
            });
        Self { app, view, cx }
    }

    fn with(cx: &'a mut TestAppContext, first: Phones) -> Self {
        let mut ui = Self::open(cx);
        ui.say(&first);
        ui
    }

    fn asked(&self) -> (u64, PhoneCall) {
        match self.app.call() {
            (id, Call::Phone { call }) => (id, call),
            other => panic!("{other:?}"),
        }
    }

    fn watches(&self, known: &Phones) {
        assert_eq!(next_watch(&self.app.sent).as_ref(), Some(known));
    }

    /// This is the case now, whoever changed it.
    fn say(&mut self, phones: &Phones) {
        let store = &self.app.store;
        store.update(self.cx, |s, cx| s.say_phones(phones.clone(), cx));
        self.cx.run_until_parked();
        self.watches(phones);
        assert!(self.app.sent.is_empty());
    }

    fn done(&mut self, call: PhoneCall) {
        let (id, asked) = self.asked();
        assert_eq!(asked, call);
        self.app.reply(id, Reply::Done, self.cx);
    }

    fn fail(&mut self, code: ErrorCode) {
        let (id, _) = self.asked();
        let message = "Try later.".into();
        let error = Err(CallError { code, message });
        self.app
            .store
            .update(self.cx, |s, cx| s.reply(id, error, cx));
        self.cx.run_until_parked();
    }

    /// Asks for a code and gets this one.
    fn pair(&mut self, until: Millis) {
        key(self.cx, "enter");
        let (id, call) = self.asked();
        assert_eq!(call, PhoneCall::Pair);
        self.app.reply(id, Reply::PairingCode(code(until)), self.cx);
    }

    fn stage(&self) -> Stage {
        self.view.read_with(self.cx, |v, cx| v.stage(now(), cx))
    }

    fn state<T>(&self, read: impl FnOnce(&PhoneView) -> T) -> T {
        self.view.read_with(self.cx, |v, _| read(v))
    }

    fn ready(&mut self) -> bool {
        let main = self.state(|v| v.main.clone());
        self.cx.update(|window, _| main.is_focused(window))
    }

    fn click(&mut self, what: &'static str) {
        let at = self.cx.debug_bounds(what).unwrap().center();
        self.cx.simulate_click(at, Modifiers::none());
    }

    fn shows(&mut self, what: &'static str) -> bool {
        self.cx.debug_bounds(what).is_some()
    }
}

#[gpui::test]
fn enter_goes_from_off_to_a_paired_phone(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    assert_eq!(ui.stage(), Stage::Waiting);
    key(ui.cx, "enter");
    ui.say(&phones(Access::Off, []));
    assert_eq!(ui.stage(), Stage::Off);
    assert!(ui.ready() && !ui.shows("off") && !ui.shows("paired"));
    key(ui.cx, "enter");
    ui.done(PhoneCall::Allow { on: true });
    ui.say(&phones(Access::Opening, []));
    assert_eq!(ui.stage(), Stage::Opening);
    assert!(!ui.shows("main") && ui.shows("off"));
    key(ui.cx, "enter");
    ui.say(&phones(on(), []));
    assert_eq!(ui.stage(), Stage::On);
    assert!(ui.ready());

    let until = now() + 300_000;
    ui.pair(until);
    assert_eq!(ui.stage(), Stage::Pairing);
    assert!(ui.shows("qr") && ui.shows("firewall") && ui.ready());
    let wide = ui.cx.debug_bounds("qr").unwrap().size.width;
    assert!(wide >= px(250.), "{wide:?}");
    let shown = Qr::new(&format!("{URL}/#7KQ2-MX4P"));
    assert!(ui.state(|v| v.pairing.as_ref().unwrap().qr == shown));
    let letters = ui.cx.debug_bounds("code").unwrap().size.width;
    assert!(letters > px(50.), "{letters:?}");
    let mut state = phones(on(), []);
    state.code = Some(until);
    state.reached = true;
    ui.say(&state);
    assert_eq!(ui.stage(), Stage::Pairing);
    assert!(!ui.shows("firewall"), "somebody came through");

    let mut state = phones(on(), [4]);
    state.paired[0].seen = state.paired[0].paired;
    ui.say(&state);
    assert_eq!(ui.stage(), Stage::On);
    assert!(ui.ready() && ui.shows("arrived") && ui.shows("paired"));
    assert_eq!(ui.state(|v| v.cursor), Some(PhoneId(4)));
    ui.say(&phones(on(), []));
    assert!(!ui.shows("arrived") && !ui.shows("paired"));
}

#[gpui::test]
fn a_code_that_ended_makes_room_for_a_new_one(cx: &mut TestAppContext) {
    let known = phones(on(), [1]);
    let mut ui = Ui::with(cx, known.clone());
    ui.pair(now() - 1);
    assert_eq!(ui.stage(), Stage::Expired);
    assert!(ui.ready() && ui.shows("back") && !ui.shows("qr"));
    let until = now() + 300_000;
    ui.pair(until);
    assert_eq!(ui.stage(), Stage::Pairing);

    // Another window asked for one.
    let other = Phones {
        code: Some(until + 5),
        ..known.clone()
    };
    ui.say(&other);
    assert_eq!(ui.stage(), Stage::Expired);
    ui.pair(until + 9);
    assert_eq!(ui.stage(), Stage::Pairing);
    ui.click("back");
    assert_eq!(ui.stage(), Stage::On);
    assert!(ui.ready());

    ui.pair(until + 10);
    ui.say(&phones(blocked(), [1]));
    assert!(matches!(ui.stage(), Stage::Blocked(_)));
    ui.say(&known);
    assert_eq!(ui.stage(), Stage::On, "the code ended with the address");
}

#[gpui::test]
fn what_another_window_does_is_seen_here(cx: &mut TestAppContext) {
    let mut ui = Ui::with(cx, phones(on(), [1, 2]));
    ui.say(&phones(Access::Off, [1, 2]));
    assert_eq!(ui.stage(), Stage::Off);
    assert!(ui.ready() && ui.shows("paired"), "they stay paired");
    ui.say(&phones(blocked(), [1, 2]));
    assert!(ui.ready() && ui.shows("off"));
    key(ui.cx, "enter");
    ui.done(PhoneCall::Allow { on: true });
    ui.click("off");
    ui.done(PhoneCall::Allow { on: false });
    ui.say(&phones(Access::Off, [2]));
    assert!(!ui.shows("off"));
}

#[gpui::test]
fn it_goes_on_when_the_connection_is_back(cx: &mut TestAppContext) {
    let known = phones(on(), [1]);
    let mut ui = Ui::with(cx, known.clone());
    let until = now() + 300_000;
    ui.pair(until);
    let with_code = Phones {
        code: Some(until),
        ..known.clone()
    };
    ui.say(&with_code);
    for batch in [false, true] {
        let (send, sent) = smol::channel::unbounded();
        let down = Event::Down(Down::Lost(String::new()));
        let up = Event::Up { send };
        if batch {
            ui.app
                .store
                .update(ui.cx, |s, cx| s.receive(vec![down, up], cx));
        } else {
            ui.app
                .store
                .update(ui.cx, |s, cx| s.receive(vec![down], cx));
            ui.cx.run_until_parked();
            assert_eq!(ui.stage(), Stage::Offline);
            assert!(!ui.shows("main") && !ui.shows("paired") && !ui.shows("qr"));
            key(ui.cx, "enter delete");
            ui.app.store.update(ui.cx, |s, cx| s.receive(vec![up], cx));
        }
        ui.cx.run_until_parked();
        ui.app.sent = sent;
        assert_eq!(ui.app.call().1, Call::Watch);
        assert_eq!(next_watch(&ui.app.sent), None);
        assert_eq!(ui.stage(), Stage::Pairing);
        assert!(ui.ready());
    }
    // The daemon started again and knows of no code.
    ui.say(&known);
    assert_eq!(ui.stage(), Stage::Expired);
}

#[gpui::test]
fn thousands_of_phones_are_reached_and_forgotten_by_key(cx: &mut TestAppContext) {
    let mut ui = Ui::with(cx, phones(on(), 1..=5_000));
    let cursor = |ui: &Ui| ui.state(|v| v.cursor.unwrap().0);
    assert_eq!(cursor(&ui), 1);
    key(ui.cx, "delete tab tab");
    focused(ui.cx, context::PHONES);
    key(ui.cx, "down down up");
    assert_eq!(cursor(&ui), 2);
    key(ui.cx, "pagedown");
    assert_eq!(cursor(&ui), 10);
    key(ui.cx, "end");
    assert_eq!(cursor(&ui), 5_000);
    assert!(ui.shows("forget 5000") && !ui.shows("forget 1"));
    let forget = |id| PhoneCall::Forget { phone: PhoneId(id) };

    let delete = Keystroke::parse("delete").unwrap();
    hold(ui.cx, delete.clone());
    ui.done(forget(5_000));
    ui.say(&phones(on(), 1..=4_999));
    assert_eq!(cursor(&ui), 4_999);
    hold(ui.cx, delete);
    assert!(ui.app.sent.is_empty(), "the key stayed down");
    key(ui.cx, "home down");
    assert_eq!(cursor(&ui), 2);
    ui.say(&phones(on(), 2..=4_999));
    assert_eq!(cursor(&ui), 2, "another window forgot the first");
    key(ui.cx, "delete");
    ui.fail(ErrorCode::NotFound);
    assert_eq!(ui.state(|v| v.error.clone()), None);
    ui.click("forget 3");
    ui.fail(ErrorCode::Stopping);
    let error = ui.state(|v| v.error.clone());
    assert_eq!(error.as_deref(), Some("Try later."));
    assert!(ui.shows("error"));
    ui.click("forget 3");
    ui.done(forget(3));
    assert!(ui.state(|v| v.error.is_none()) && !ui.shows("error"));
    ui.say(&phones(on(), []));
    assert!(ui.ready(), "the list had the focus and is gone");
}

#[gpui::test]
fn the_newest_phone_is_in_sight_and_new_only_once(cx: &mut TestAppContext) {
    let mut ui = Ui::with(cx, phones(on(), 1..=100));
    assert!(ui.shows("forget 1") && !ui.shows("forget 100"));
    ui.pair(now() + 300_000);
    ui.say(&phones(on(), 1..=101));
    assert!(ui.shows("arrived") && ui.shows("forget 101"));
    ui.pair(now() + 300_000);
    ui.click("back");
    assert_eq!(ui.stage(), Stage::On);
    assert!(!ui.shows("arrived"));
}

#[gpui::test]
fn one_call_goes_out_at_a_time(cx: &mut TestAppContext) {
    let mut ui = Ui::with(cx, phones(on(), [1]));
    key(ui.cx, "enter");
    let (id, call) = ui.asked();
    assert_eq!(call, PhoneCall::Pair);
    key(ui.cx, "enter");
    ui.click("forget 1");
    assert!(ui.app.sent.is_empty());
    let answer = Reply::PairingCode(code(now() + 300_000));
    ui.app.reply(id, answer, ui.cx);
    ui.click("back");
    ui.click("forget 1");
    ui.done(PhoneCall::Forget { phone: PhoneId(1) });
}

#[gpui::test]
fn the_list_is_one_stop_for_tab(cx: &mut TestAppContext) {
    let ui = Ui::with(cx, phones(on(), 1..=3));
    key(ui.cx, "tab tab");
    focused(ui.cx, context::PHONES);
    key(ui.cx, "tab enter");
    assert!(ui.app.sent.is_empty());
    let closed = ui.app.shell.read_with(ui.cx, |s, _| s.layer.is_none());
    assert!(closed, "the next stop is the button that closes it");
}

#[gpui::test]
fn a_double_click_forgets_one_phone(cx: &mut TestAppContext) {
    let mut ui = Ui::with(cx, phones(on(), 1..=3));
    let position = ui.cx.debug_bounds("forget 1").unwrap().center();
    ui.click("forget 1");
    ui.done(PhoneCall::Forget { phone: PhoneId(1) });
    ui.say(&phones(on(), 2..=3));
    let below = ui.cx.debug_bounds("forget 2").unwrap();
    assert!(below.contains(&position), "it moved up");
    ui.cx.simulate_event(gpui::MouseDownEvent {
        position,
        click_count: 2,
        ..Default::default()
    });
    ui.cx.simulate_event(gpui::MouseUpEvent {
        position,
        click_count: 2,
        ..Default::default()
    });
    assert!(ui.app.sent.is_empty());
}

#[gpui::test]
fn everything_fits_in_the_smallest_window(cx: &mut TestAppContext) {
    let long = Access::On {
        url: LONG_URL.into(),
    };
    let sweep: Vec<_> = (400..=720)
        .step_by(5)
        .map(|high| (640., high as f32))
        .chain([(929., 713.), (1600., 1000.)])
        .collect();
    for (access, sizes) in [
        (on(), &[(640., 400.), (929., 713.), (1600., 1000.)][..]),
        (long, &sweep[..]),
    ] {
        let mut ui = Ui::with(cx, phones(access, 1..=100));
        for &(wide, high) in sizes {
            ui.cx.simulate_resize(size(px(wide), px(high)));
            ui.cx.run_until_parked();
            let dialog = ui.cx.debug_bounds("phones").unwrap();
            assert!(
                dialog.bottom() <= px(high) && dialog.top() >= px(0.),
                "{dialog:?} in {wide}x{high}"
            );
            let url = ui.cx.debug_bounds("url").unwrap();
            assert!(url.is_contained_within(&dialog), "url at {wide}x{high}");
            ui.pair(now() + 300_000);
            let dialog = ui.cx.debug_bounds("phones").unwrap();
            assert!(
                dialog.bottom() <= px(high) && dialog.right() <= px(wide),
                "{dialog:?} in {wide}x{high}"
            );
            for inside in ["qr", "url", "code", "firewall", "back"] {
                let inner = ui.cx.debug_bounds(inside).unwrap();
                assert!(
                    inner.is_contained_within(&dialog),
                    "{inside} at {wide}x{high}"
                );
            }
            key(ui.cx, "enter");
            assert_eq!(ui.stage(), Stage::On);
        }
    }
}

#[gpui::test]
fn it_opens_from_the_sidebar_and_gives_the_focus_back(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    let at = cx.debug_bounds("phone").unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    assert!(app.shell.read_with(cx, |s, _| s.layer.is_some()));
    for close in ["escape", "tab enter"] {
        key(cx, "ctrl-shift-p");
        key(cx, close);
        assert!(app.shell.read_with(cx, |s, _| s.layer.is_none()), "{close}");
        focused(cx, context::COMPOSER);
    }
}

#[gpui::test]
fn it_wakes_only_for_text_about_time(cx: &mut TestAppContext) {
    let ui = Ui::with(cx, phones(on(), []));
    let ticks = |paired: Phones, stage| {
        let view = |view: &PhoneView| view.ticks(&stage);
        ui.view
            .update(&mut ui.cx.clone(), |v, _| v.phones = Some(paired));
        ui.state(view)
    };
    let mut never = phones(on(), [1]);
    never.paired[0].seen = never.paired[0].paired;
    let mut here = phones(on(), [1]);
    here.paired[0].here = true;
    let minute = Some(Duration::from_secs(60));
    assert_eq!(ticks(phones(on(), []), Stage::On), None);
    assert_eq!(ticks(never, Stage::On), None);
    assert_eq!(ticks(here, Stage::On), None);
    assert_eq!(ticks(phones(on(), [1]), Stage::On), minute);
    assert_eq!(ticks(phones(on(), [1]), Stage::Expired), None);
    let second = Some(Duration::from_secs(1));
    assert_eq!(ticks(phones(on(), [1]), Stage::Pairing), second);
}

#[gpui::test]
fn the_time_of_a_code_counts_down(cx: &mut TestAppContext) {
    let mut ui = Ui::with(cx, phones(on(), []));
    ui.pair(now() + 300_000);
    let drawn = Rc::new(Cell::new(0));
    let (count, view) = (drawn.clone(), ui.view.clone());
    let _watch = ui
        .cx
        .update(|_, cx| cx.observe(&view, move |_, _| count.set(count.get() + 1)));
    for second in 1..=3 {
        ui.cx.executor().advance_clock(Duration::from_secs(1));
        ui.cx.run_until_parked();
        assert_eq!(drawn.get(), second);
    }
}

#[test]
fn when_a_phone_was_here() {
    let phone = |paired, seen, here| Phone {
        id: PhoneId(1),
        name: "iPhone".into(),
        paired,
        seen,
        here,
    };
    let now = 10_000_000;
    for (phone, says) in [
        (phone(5, 5, false), "Never connected"),
        (phone(5, 5, true), "Connected now"),
        (phone(5, now - 59_999, false), "Last here just now"),
        (phone(5, now + 99, false), "Last here just now"),
        (phone(5, now - 300_000, false), "Last here 5m ago"),
    ] {
        assert_eq!(seen(&phone, now), says);
    }
}

/// What a camera would read, out of the same squares that the window paints.
#[test]
fn another_program_reads_the_code() {
    for url in [URL, LONG_URL] {
        let text = format!("{url}/#7KQ2-MX4P");
        let qr = Qr::new(&text).unwrap();
        let square = 4;
        let side = usize::try_from(qr.side * square).unwrap();
        let mut picture = vec![255; side * side];
        for run in &qr.dark {
            for y in run.y * square..(run.y + 1) * square {
                for x in run.x * square..(run.x + run.length) * square {
                    picture[y as usize * side + x as usize] = 0;
                }
            }
        }
        let mut picture =
            rqrr::PreparedImage::prepare_from_greyscale(side, side, |x, y| picture[y * side + x]);
        let grids = picture.detect_grids();
        let [grid] = &grids[..] else {
            panic!("{} codes", grids.len())
        };
        assert_eq!(grid.decode().unwrap().1, text);
    }
    assert!(Qr::new(&"x".repeat(5_000)).is_none());
}
