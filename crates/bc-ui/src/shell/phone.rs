//! The dialog "Phone". It shows what the daemon says about phones, and is told of every change while it is open.

mod qr;
#[cfg(test)]
mod tests;
mod view;

use super::dialog::Dialog;
use super::threads::Move;
use super::*;
use crate::format::now;
use crate::store::{CallFailed, Link, StoreEvent};
use crate::widgets::Clock;
use bc_proto::{Access, Call, ErrorCode, Millis, PairingCode, PhoneCall, PhoneId, Phones, Reply};
use gpui::{DismissEvent, EventEmitter, Pixels, ScrollStrategy, UniformListScrollHandle};
use qr::Qr;

pub(super) struct PhoneView {
    store: Entity<Store>,
    /// Of the dialog around it.
    around: Option<(FocusHandle, Subscription)>,
    /// The button that goes on from here, whichever that is.
    main: FocusHandle,
    list: FocusHandle,
    phones: Option<Phones>,
    pairing: Option<Pairing>,
    /// It came while this was open.
    new: Option<PhoneId>,
    cursor: Option<PhoneId>,
    scroll: UniformListScrollHandle,
    error: Option<String>,
    watching: Task<()>,
    asking: Option<Task<()>>,
    clock: Clock,
    _link: Subscription,
}

struct Pairing {
    code: PairingCode,
    qr: Option<Qr>,
    /// The newest phone before that.
    last: Option<PhoneId>,
}

#[derive(Debug, PartialEq)]
enum Stage {
    /// The daemon said nothing yet.
    Waiting,
    Offline,
    Off,
    Opening,
    Blocked(String),
    On,
    Pairing,
    /// The code is too old, or a newer one took its place.
    Expired,
}

impl EventEmitter<DismissEvent> for PhoneView {}

impl Shell {
    pub(super) fn phone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| PhoneView::new(self.store.clone(), window, cx));
        let closed = cx.subscribe_in(&view, window, |s, _, _: &DismissEvent, w, cx| {
            s.dismiss(w, cx)
        });
        self.present(Dialog::Phone(view, closed), window, cx);
    }
}

/// Where the dialog starts, so that its title stays where it is.
pub(super) fn top(window: &Window) -> Pixels {
    let height = window.viewport_size().height;
    let spare = ((height - px(400.)) / 2.).max(px(16.));
    (height / 8.).min(px(160.)).min(spare)
}

impl PhoneView {
    fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let link = cx.subscribe_in(&store, window, |this, store, event, window, cx| {
            if *event == StoreEvent::Link {
                if *store.read(cx).link() == Link::Online {
                    this.watch(window, cx);
                    this.go_on(window, cx);
                }
                cx.notify();
            }
        });
        let mut view = Self {
            store,
            around: None,
            main: cx.focus_handle().tab_stop(true),
            list: cx.focus_handle().tab_stop(true),
            phones: None,
            pairing: None,
            new: None,
            cursor: None,
            scroll: UniformListScrollHandle::new(),
            error: None,
            watching: Task::ready(()),
            asking: None,
            clock: Clock::default(),
            _link: link,
        };
        view.watch(window, cx);
        view
    }

    /// The dialog gets the focus when what had it is gone, and passes it on.
    pub fn focus(&mut self, around: FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        let back = cx.on_focus(&around, window, |_, w, cx| {
            cx.defer_in(w, |this, w, cx| this.go_on(w, cx))
        });
        around.focus(window, cx);
        self.around = Some((around, back));
        self.go_on(window, cx);
    }

    fn go_on(&self, window: &mut Window, cx: &mut Context<Self>) {
        let waits = matches!(
            self.stage(now(), cx),
            Stage::Waiting | Stage::Offline | Stage::Opening
        );
        let free = (self.around.as_ref()).is_some_and(|(around, _)| around.is_focused(window));
        if free && !waits {
            self.main.focus(window, cx);
        }
    }

    fn stage(&self, now: Millis, cx: &App) -> Stage {
        if *self.store.read(cx).link() != Link::Online {
            return Stage::Offline;
        }
        let Some(phones) = &self.phones else {
            return Stage::Waiting;
        };
        match (&phones.access, &self.pairing) {
            (Access::Off, _) => Stage::Off,
            (Access::Opening, _) => Stage::Opening,
            (Access::Blocked { why }, _) => Stage::Blocked(why.clone()),
            (Access::On { .. }, None) => Stage::On,
            (Access::On { .. }, Some(pairing)) => {
                let until = pairing.code.until;
                if phones.code == Some(until) && until > now {
                    Stage::Pairing
                } else {
                    Stage::Expired
                }
            }
        }
    }

    /// The daemon answers when something is different from what is known here.
    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let known = self.phones.clone();
        let call = Call::Phone {
            call: PhoneCall::Watch { known },
        };
        let answer = self.store.update(cx, |store, _| store.call(call));
        self.watching = cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(Reply::Phones(phones)) => {
                        this.take(phones);
                        this.watch(window, cx);
                    }
                    Err(CallFailed::Refused(error)) => this.error = Some(error.message),
                    // The connection says when it is back.
                    _ => {}
                }
                this.go_on(window, cx);
                cx.notify();
            });
        });
    }

    fn take(&mut self, phones: Phones) {
        let paired = &phones.paired;
        if let Some(pairing) = &self.pairing {
            let new = paired.last().map(|phone| phone.id);
            if new > pairing.last {
                self.new = new;
                self.cursor = new;
                self.scroll
                    .scroll_to_item(paired.len() - 1, ScrollStrategy::Nearest);
            }
            if new > pairing.last || !matches!(phones.access, Access::On { .. }) {
                self.pairing = None;
            }
        }
        let row = |phones: &Phones| {
            let mut all = phones.paired.iter();
            all.position(|phone| Some(phone.id) == self.cursor)
        };
        if row(&phones).is_none() {
            // The one that took its place.
            let was = self.phones.as_ref().and_then(row).unwrap_or(0);
            let next = paired.get(was).or(paired.last());
            self.cursor = next.map(|phone| phone.id);
        }
        self.phones = Some(phones);
    }

    fn ask(&mut self, call: PhoneCall, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking.is_some() {
            return;
        }
        self.error = None;
        let call = Call::Phone { call };
        let answer = self.store.update(cx, |store, _| store.call(call));
        self.asking = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.asking = None;
                match answer {
                    Ok(Reply::PairingCode(code)) => this.pair(code),
                    Err(CallFailed::Refused(error))
                        // Somebody else was first, and the daemon tells what is the case now.
                        if !matches!(error.code, ErrorCode::Gone | ErrorCode::NotFound) =>
                    {
                        this.error = Some(error.message);
                    }
                    _ => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn pair(&mut self, code: PairingCode) {
        let Some(phones) = &mut self.phones else {
            return;
        };
        let Access::On { url } = &phones.access else {
            return;
        };
        let qr = Qr::new(&format!("{url}/#{}", code.code));
        phones.code = Some(code.until);
        self.new = None;
        self.pairing = Some(Pairing {
            qr,
            last: phones.paired.last().map(|phone| phone.id),
            code,
        });
    }

    fn forget(&mut self, phone: PhoneId, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(PhoneCall::Forget { phone }, window, cx);
    }

    fn move_cursor(&mut self, to: Move, page: usize, cx: &mut Context<Self>) {
        let Some(phones) = &self.phones else { return };
        let mut all = phones.paired.iter();
        let at = all.position(|phone| Some(phone.id) == self.cursor);
        let last = phones.paired.len().saturating_sub(1);
        let row = to.row(at.unwrap_or(0), page, last);
        self.cursor = phones.paired.get(row).map(|phone| phone.id);
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
    }
}
