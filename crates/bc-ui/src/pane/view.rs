use super::{
    Local, Pane, Setting, Showing,
    message::composing,
    now,
    settings::{Efforts, efforts, limit, model},
};
use crate::format::short_path;
use crate::keys::{self, context};
use crate::theme::{BAR, CARD, COLUMN, HEIGHT, Themed as _};
use crate::widgets::{Look, Type as _, avatar, button, chip, field as frame, icon, input, popover};
use bc_proto::{Call, Place, ProjectId};
use gpui::{
    Anchor, AnyView, Context, Div, Focusable as _, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Backspace, Enter, Escape, MoveUp, Paste};

/// The most that the name of a project takes from the title of a thread.
const PROJECT: f32 = 180.;
/// With less than this a path says nothing.
const PATH: f32 = 80.;

impl Pane {
    fn header(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let store = self.store.read(cx);
        let header = div()
            .h(px(BAR))
            .px(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(p.line);
        let Some(Showing::Thread(id)) = self.showing else {
            return header;
        };
        let Some(thread) = store.thread(id) else {
            return header;
        };
        let project = store.project(thread.project);
        let title = div()
            .h_full()
            .min_w_0()
            .max_w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .when_some(project, |d, project| {
                d.child(avatar(&project.name, store.tint(project.id), 24., cx))
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(PROJECT))
                            .cut()
                            .t13()
                            .medium()
                            .text_color(p.text_2)
                            .child(project.name.clone()),
                    )
                    .child(icon("icons/chevron-right.svg", 14., p.text_3))
            })
            .child(
                div()
                    .debug_selector(|| "title".into())
                    .cut()
                    .t14()
                    .bold()
                    .child(thread.title.clone()),
            );
        // It has a second line, out of sight, for the path when there is no room for it.
        let names = div()
            .w_full()
            .h(px(24.))
            .overflow_hidden()
            .flex()
            .flex_wrap()
            .gap_x(px(12.))
            .child(title)
            .children(project.map(|project| {
                div()
                    .debug_selector(|| "path".into())
                    .h_full()
                    .flex_1()
                    .min_w(px(PATH))
                    .flex()
                    .items_center()
                    .justify_end()
                    .t12()
                    .text_color(p.text_3)
                    .child(div().cut().child(short_path(&project.path)))
            }));
        header.child(names)
    }

    fn new_thread(&self, id: ProjectId, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let Some(project) = store.project(id) else {
            return div();
        };
        let p = cx.palette();
        let empty = !store.threads().any(|t| t.project == id);
        let path = div()
            .t13()
            .text_color(p.text_3)
            .cut()
            .child(short_path(&project.path));
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap(px(8.))
            .px(px(16.))
            .child(avatar(&project.name, store.tint(id), 48., cx))
            .child(
                div()
                    .heading()
                    .max_w_full()
                    .cut()
                    .child(project.name.clone()),
            )
            .child(path)
            .when(empty, |d| {
                d.child(
                    button("remove", "Remove this project", Look::Ghost, cx)
                        .debug_selector(|| "remove".into())
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_project(id, cx))),
                )
            })
            .when_some(
                self.current().and_then(|s| s.removal_error.clone()),
                |d, error| d.child(div().text_color(p.fault).child(error)),
            )
    }

    fn remove_project(&self, project: ProjectId, cx: &mut Context<Self>) {
        let reply = self.call(Call::RemoveProject { project }, cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = reply.await {
                let _ = this.update(cx, |this, cx| {
                    this.local
                        .entry(Place::NewIn(project))
                        .or_default()
                        .removal_error = Some(error.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn setting(&self, what: Setting, label: String, quiet: bool, cx: &Context<Self>) -> Div {
        let id = match what {
            Setting::Account => "account",
            Setting::Model => "model",
            Setting::Effort => "effort",
        };
        let menu = self.menu.as_ref().filter(|m| m.what == what);
        let open = menu.is_some();
        let control = chip(id, label, what == Setting::Account, cx)
            .debug_selector(move || id.into())
            .min_w_0()
            .max_w_full()
            .overflow_hidden()
            .whitespace_nowrap()
            .when(quiet, |d| d.text_color(cx.palette().text_3))
            .when(open, |d| d.bg(cx.palette().selected))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| {
                    // The picker's outside mouse down closes it before this click arrives.
                    this.closing = open.then_some(what);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.closing.take() == Some(what) {
                    this.focus_composer(window, cx);
                } else {
                    this.pick(what, window, cx);
                }
            }));
        div()
            .relative()
            .min_w_0()
            .child(control)
            .when_some(menu, |d, menu| {
                d.child(div().absolute().top(px(-8.)).left_0().child(popover(
                    Anchor::BottomLeft,
                    menu.picker.clone(),
                    cx,
                )))
            })
    }

    /// Quiet while it would do nothing.
    pub(super) fn send_look(&self) -> Look {
        let ready = |s: &Local| !s.draft.is_blank() && !s.draft.locked() && !s.configuring;
        if self.current().is_some_and(ready) {
            Look::Primary
        } else {
            Look::Off
        }
    }

    fn deck(&self, window: &Window, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let store = self.store.read(cx);
        let config = self.config(cx);
        let account = config.as_ref().and_then(|c| store.account(c.account));
        let name = match account {
            Some(a) if let Some(time) = limit(a, now()) => format!("{}, {time}", store.label(a)),
            Some(a) => store.label(a),
            None => "Choose an account".into(),
        };
        let model = config
            .as_ref()
            .and_then(|c| {
                c.model.as_ref().map(|id| {
                    account
                        .and_then(|a| model(a, c))
                        .map_or(id, |m| &m.name)
                        .clone()
                })
            })
            .unwrap_or_else(|| "Default model".into());
        let efforts = match (account, &config) {
            (Some(account), Some(config)) => efforts(account, config),
            _ => Efforts::Offered,
        };
        let later = efforts == Efforts::Later;
        let effort = config.and_then(|c| c.effort).unwrap_or_else(|| {
            let default = if later {
                "Default effort for now"
            } else {
                "Default effort"
            };
            default.into()
        });
        let look = self.send_look();
        let ink = if look == Look::Primary {
            p.on_primary
        } else {
            p.text_3
        };
        let controls = div()
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.setting(Setting::Account, name, false, cx))
            .child(self.setting(Setting::Model, model, false, cx))
            .when(efforts != Efforts::None, |d| {
                d.child(self.setting(Setting::Effort, effort, later, cx))
            })
            .child(
                button("send", "Send", look, cx)
                    .child(icon("icons/arrow-up.svg", 16., ink))
                    .ml_auto()
                    .debug_selector(|| "send".into())
                    .when(look != Look::Off, |d| {
                        d.on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
                    }),
            );
        let sending = self.current().is_some_and(|s| s.draft.locked());
        let field = div()
            .key_context(context::COMPOSER)
            .min_h(px(40.))
            .px(px(4.))
            .debug_selector(|| "field".into())
            .capture_action(cx.listener(|this, key: &Enter, window, cx| {
                if !key.shift {
                    cx.stop_propagation();
                    this.send(window, cx);
                }
            }))
            .capture_action(
                cx.listener(|this, _: &MoveUp, window, cx| this.focus_tiles(true, window, cx)),
            )
            .capture_action(
                cx.listener(|this, _: &Backspace, window, cx| this.focus_tiles(false, window, cx)),
            )
            .capture_action(cx.listener(|this, _: &Paste, window, cx| this.paste(window, cx)))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if let Some(place) = this.place()
                    && this
                        .local
                        .entry(place)
                        .or_default()
                        .draft
                        .hold
                        .take()
                        .is_some()
                {
                    cx.stop_propagation();
                    cx.notify();
                } else if composing(&this.field, window, cx) {
                    this.restore_field(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.menu.is_some() {
                    this.focus_composer(window, cx);
                } else if this.field.read(cx).text().len() == 0
                    && this.current().is_some_and(|s| s.draft.tiles.is_empty())
                    && this
                        .conversation(cx)
                        .is_some_and(|t| t.live.asks.is_empty())
                    && this.running(cx)
                {
                    if !keys::held(cx) {
                        this.stop_turn(cx);
                    }
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &keys::PageUp, _, cx| {
                this.transcript.update(cx, |t, cx| t.page(false, cx))
            }))
            .on_action(cx.listener(|this, _: &keys::PageDown, _, cx| {
                this.transcript.update(cx, |t, cx| t.page(true, cx))
            }))
            .child(input(&self.field, sending, cx).prose());
        let error = self.refusal(cx).or_else(|| self.current()?.draft.fault()).or_else(|| {
            (self.current()?.draft.pending() && *store.link() != crate::store::Link::Online)
                .then(|| "There is no connection to the daemon. Pictures will be saved when it returns.".into())
        });
        let focused = self.field.focus_handle(cx).is_focused(window);
        let content = frame(focused, cx)
            .w_full()
            .max_w(px(COLUMN))
            .min_w_0()
            .p(px(12.))
            .bg(p.raised)
            .rounded(px(CARD))
            .t14()
            .when_some(error, |d, error| {
                d.child(div().t13().text_color(p.fault).pb(px(4.)).child(error))
            })
            .children(self.strip(window, cx))
            .child(field)
            .child(div().h(px(8.)))
            .child(controls);
        div()
            .flex_none()
            .flex()
            .justify_center()
            .px(px(16.))
            .pt(px(8.))
            .pb(px(16.))
            .child(content)
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.previews.update(cx, |cache, cx| {
            cache.begin(crate::previews::View::Composer, window, cx)
        });
        let tiles = self.current().is_some_and(|s| !s.draft.tiles.is_empty());
        if self.status.read(cx).tiles != tiles {
            self.status.update(cx, |status, _| status.tiles = tiles);
        }
        crate::widgets::reveal_caret(self.reveal.take(), window, cx);
        let Some(showing) = self.showing else {
            return div();
        };
        let area = div().flex_1().min_h_0().overflow_hidden();
        let pane = div().size_full().flex().flex_col().t13();
        let pane = match showing {
            Showing::New(id) => pane.child(area.child(self.new_thread(id, cx))),
            Showing::Thread(_) => {
                let transcript = AnyView::from(self.transcript.clone())
                    .cached(StyleRefinement::default().size_full());
                pane.child(self.header(cx)).child(
                    area.debug_selector(|| "transcript".into())
                        .child(transcript),
                )
            }
        };
        pane.when_some(self.current().and_then(|s| s.card.as_ref()), |d, card| {
            d.child(self.render_card(card, window, cx))
        })
        .child(self.status.clone())
        .child(self.deck(window, cx))
    }
}
