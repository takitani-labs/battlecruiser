use super::*;
use crate::format::{age, clock, running};
use crate::marks::{Mark, mark};
use crate::theme::{CARD, CONTROL, GUTTER, HEIGHT};
use crate::widgets::{Look, ROW, button, icon, keycap, notice, ring};
use bc_proto::Phone;
use gpui::{AnyElement, ClickEvent, FontWeight, SharedString, Stateful, uniform_list};
use gpui_component::scroll::Scrollbar;

/// The width of a square of the QR code.
const SQUARE: f32 = 7.;

/// When it was last here.
pub(super) fn seen(phone: &Phone, now: Millis) -> String {
    let since = now.saturating_sub(phone.seen);
    if phone.here {
        "Connected now".into()
    } else if phone.seen == phone.paired {
        "Never connected".into()
    } else if since < 60_000 {
        "Last here just now".into()
    } else {
        format!("Last here {} ago", age(since))
    }
}

fn quiet(text: impl Into<SharedString>, cx: &App) -> Div {
    let p = cx.palette();
    div().t12().text_color(p.text_2).child(text.into())
}

impl PhoneView {
    /// How often the text about time changes.
    pub(super) fn ticks(&self, stage: &Stage) -> Option<Duration> {
        let paired = self.phones.as_ref().map(|phones| &phones.paired);
        match stage {
            Stage::Pairing => Some(Duration::from_secs(1)),
            Stage::Waiting | Stage::Offline | Stage::Expired => None,
            _ => paired
                .is_some_and(|all| all.iter().any(|p| !p.here && p.seen != p.paired))
                .then_some(Duration::from_secs(60)),
        }
    }

    fn main(&self, label: &'static str, call: PhoneCall, cx: &Context<Self>) -> Stateful<Div> {
        button("main", label, Look::Primary, cx)
            .debug_selector(|| "main".into())
            .track_focus(&self.main)
            .on_click(cx.listener(move |s, _, w, cx| s.ask(call.clone(), w, cx)))
    }

    fn off(&self, cx: &Context<Self>) -> Stateful<Div> {
        let call = PhoneCall::Allow { on: false };
        button("off", "Turn off", Look::Ghost, cx)
            .debug_selector(|| "off".into())
            .on_click(cx.listener(move |s, _, w, cx| s.ask(call.clone(), w, cx)))
    }

    fn body(&self, stage: &Stage, window: &Window, now: Millis, cx: &mut Context<Self>) -> Div {
        let p = cx.palette();
        let on = || PhoneCall::Allow { on: true };
        let buttons = || div().flex().items_center().justify_between().gap(px(8.));
        let body = div().flex().flex_col().gap(px(12.)).t14();
        let body = match stage {
            Stage::Waiting => return body.h(px(HEIGHT)),
            Stage::Offline => {
                return body.child(
                    "There is no connection to the daemon. This goes on by itself when it is back.",
                );
            }
            Stage::Pairing | Stage::Expired => return body.child(self.code(stage, window, now, cx)),
            Stage::Off => body
                .child(
                    "Follow and answer your threads from your phone, through your Tailscale network. \
                     Whoever has a paired phone can use your agents, which run commands on this computer without asking.",
                )
                .child(buttons().child(self.main("Turn on", on(), cx))),
            Stage::Opening => body
                .child(buttons().child("Turning on").child(self.off(cx)))
                .child(quiet(
                    "The first time, Tailscale gets a certificate for this computer, which can take a minute.",
                    cx,
                )),
            Stage::Blocked(why) => body
                .child(
                    notice(Mark::Failed, why.clone(), cx)
                        .rounded(px(CARD))
                        .bg(p.fault_ground),
                )
                .child(
                    buttons()
                        .child(self.main("Try again", on(), cx))
                        .child(self.off(cx)),
                ),
            Stage::On => body
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(div().flex_none().text_color(p.text_2).child("Address"))
                        .child(
                            div()
                                .debug_selector(|| "url".into())
                                .flex_1()
                                .min_w_0()
                                .medium()
                                .child(self.url()),
                        ),
                )
                .child(
                    buttons()
                        .child(self.main("Pair a phone", PhoneCall::Pair, cx))
                        .child(self.off(cx)),
                ),
        };
        let paired = self.phones.as_ref().map_or(0, |phones| phones.paired.len());
        body.children(self.arrived(cx))
            .when(paired > 0, |d| d.child(self.paired(paired, window, now, cx)))
            .when(*stage == Stage::On, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .when(paired == 0, |d| {
                            d.child(quiet("No phone is paired yet.", cx))
                        })
                        .child(quiet(
                            "Install the page from the menu of the phone's browser: it then has an icon of its own and \
                             opens like an app. Its bell turns on notifications for when nobody is at this computer.",
                            cx,
                        ))
                        .child(quiet(
                            "A message that you write without a connection goes out when you next open the page, \
                             even hours later.",
                            cx,
                        )),
                )
            })
    }

    fn url(&self) -> SharedString {
        match self.phones.as_ref().map(|phones| &phones.access) {
            Some(Access::On { url }) => url.clone().into(),
            _ => "".into(),
        }
    }

    fn arrived(&self, cx: &App) -> Option<Div> {
        let all = &self.phones.as_ref()?.paired;
        let phone = all.iter().find(|phone| Some(phone.id) == self.new)?;
        let text = format!("{} is paired and can use your agents.", phone.name);
        Some(
            div()
                .debug_selector(|| "arrived".into())
                .flex()
                .items_center()
                .gap(px(8.))
                .child(mark(Mark::Done, cx))
                .child(text),
        )
    }

    fn code(&self, stage: &Stage, window: &Window, now: Millis, cx: &Context<Self>) -> AnyElement {
        let p = cx.palette();
        let Some(Pairing { code, qr, .. }) = &self.pairing else {
            return div().into_any_element();
        };
        let back = |look| {
            button("back", "Back", look, cx)
                .debug_selector(|| "back".into())
                .on_click(cx.listener(|s, _, _, cx| {
                    s.pairing = None;
                    cx.notify();
                }))
        };
        if *stage == Stage::Expired {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child("This code does not work any more. Ask for a new one.")
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(self.main("New code", PhoneCall::Pair, cx))
                        .child(back(Look::Ghost)),
                )
                .into_any_element();
        }
        let url = self.url();
        let port = url.rsplit(':').next().unwrap_or_default();
        let firewall = format!(
            "If the page does not open, check that the phone uses Tailscale's DNS, and allow TCP port {port} on the \
             Tailscale interface in the firewall of this computer."
        );
        let reached = self.phones.as_ref().is_some_and(|phones| phones.reached);
        let left = running(code.until.saturating_sub(now).saturating_add(999));
        let square = qr.as_ref().map_or(px(SQUARE), |qr| {
            let room = (window.viewport_size().height - super::top(window) - px(200.))
                .clamp(px(160.), px(288.));
            let side = (room / qr.side as f32).floor().clamp(px(4.), px(SQUARE));
            window.pixel_snap(side)
        });
        let both = div()
            .flex()
            .items_start()
            .gap(px(GUTTER))
            .children(qr.as_ref().map(|qr| {
                let qr = qr.draw(square, cx);
                div().flex_none().debug_selector(|| "qr".into()).child(qr)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        "Turn on Tailscale on the phone and scan this. Or open the address there and type the code.",
                    )
                    .child(
                        div()
                            .child(
                                div()
                                    .flex()
                                    .mono()
                                    .heading()
                                    .font_weight(FontWeight::BOLD)
                                    .child(
                                        div()
                                            .debug_selector(|| "code".into())
                                            .child(code.code.clone()),
                                    ),
                            )
                            .child(div().t12().figures().text_color(p.text_2).child(format!("Good for {left}"))),
                    )
                    .child("The phone then shows up here by itself.")
                    .child(div().flex().child(back(Look::Secondary).track_focus(&self.main))),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(both)
            .child(
                div()
                    .debug_selector(|| "url".into())
                    .t12()
                    .medium()
                    .child(url),
            )
            .when(!reached, |d| {
                d.child(quiet(firewall, cx).debug_selector(|| "firewall".into()))
            })
            .into_any_element()
    }

    fn paired(&self, count: usize, window: &Window, now: Millis, cx: &mut Context<Self>) -> Div {
        let p = cx.palette();
        let room = window.viewport_size().height - super::top(window) - px(340.);
        let page = ((room / px(ROW)) as usize).clamp(1, 8);
        let rows = uniform_list(
            "phones",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let focused = this.list.is_focused(window);
                range
                    .filter_map(|row| this.row(row, focused, now, cx))
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        div()
            .pt(px(8.))
            .border_t_1()
            .border_color(p.line)
            .child(
                div()
                    .h(px(HEIGHT))
                    .flex()
                    .items_center()
                    .t13()
                    .medium()
                    .text_color(p.text_2)
                    .child("Paired phones"),
            )
            .child(
                div()
                    .id("paired")
                    .debug_selector(|| "paired".into())
                    .key_context(context::PHONES)
                    .track_focus(&self.list)
                    .on_action(cx.listener(|s, _: &keys::Up, _, cx| s.move_cursor(Move::Up, cx)))
                    .on_action(
                        cx.listener(|s, _: &keys::Down, _, cx| s.move_cursor(Move::Down, cx)),
                    )
                    .on_action(
                        cx.listener(|s, _: &keys::PageUp, _, cx| s.move_cursor(Move::PageUp, cx)),
                    )
                    .on_action(
                        cx.listener(|s, _: &keys::PageDown, _, cx| {
                            s.move_cursor(Move::PageDown, cx)
                        }),
                    )
                    .on_action(
                        cx.listener(|s, _: &keys::First, _, cx| s.move_cursor(Move::First, cx)),
                    )
                    .on_action(
                        cx.listener(|s, _: &keys::Last, _, cx| s.move_cursor(Move::Last, cx)),
                    )
                    .on_action(cx.listener(|s, _: &keys::Remove, w, cx| {
                        if let Some(phone) = s.cursor
                            && !keys::held(cx)
                        {
                            s.forget(phone, w, cx);
                        }
                    }))
                    .relative()
                    .pr(px(GUTTER))
                    .h(px(ROW * count.min(page) as f32))
                    .child(rows)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(Scrollbar::vertical(&self.scroll)),
                    ),
            )
    }

    fn row(
        &self,
        row: usize,
        focused: bool,
        now: Millis,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let p = cx.palette();
        let phone = self.phones.as_ref()?.paired.get(row)?;
        let id = phone.id;
        let chosen = focused && self.cursor == Some(id);
        let forget = button(("forget", id.0 as u64), "Forget", Look::Ghost, cx)
            .debug_selector(move || format!("forget {}", id.0))
            // The list is one stop for Tab.
            .tab_stop(false)
            .h(px(24.))
            .px(px(8.))
            .when(chosen, |d| d.child(keycap("Delete", cx)))
            .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                // The next phone is there when the second click of two comes.
                if click.click_count() < 2 {
                    s.forget(id, w, cx);
                }
            }));
        Some(
            div()
                .h(px(ROW))
                .w_full()
                .pl(px(8.))
                .pr(px(4.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(CONTROL))
                .t13()
                .when(chosen, |d| d.shadow(vec![ring(p.focus, 2., true)]))
                .child(icon("bc/phone.svg", 16., p.text_3))
                .child(div().flex_1().cut().child(phone.name.clone()))
                .child(
                    div()
                        .flex_none()
                        .w(px(120.))
                        .text_color(if phone.here { p.text } else { p.text_2 })
                        .child(seen(phone, now)),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(120.))
                        .t12()
                        .text_color(p.text_3)
                        .child(format!("Paired {}", clock(phone.paired, now))),
                )
                // As wide as with the key, so that nothing moves when it is chosen.
                .child(
                    div()
                        .flex_none()
                        .w(px(108.))
                        .flex()
                        .justify_end()
                        .child(forget),
                ),
        )
    }
}

impl Render for PhoneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now();
        let stage = self.stage(now, cx);
        self.clock.set(self.ticks(&stage), cx);
        let p = cx.palette();
        let (ink, fault) = (p.text_2, p.fault);
        let title = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(icon("bc/phone.svg", 20., ink))
            .child(div().flex_1().t16().child("Phone"))
            .child(
                button("close", "Close", Look::Ghost, cx)
                    .px(px(6.))
                    .child(keycap("Esc", cx))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
            );
        let body = self.body(&stage, window, now, cx);
        let error = self.error.as_ref().filter(|_| stage != Stage::Offline);
        div()
            .debug_selector(|| "phones".into())
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(title)
            .child(body)
            .children(error.map(|error| {
                div()
                    .debug_selector(|| "error".into())
                    .t14()
                    .text_color(fault)
                    .child(error.clone())
            }))
    }
}
