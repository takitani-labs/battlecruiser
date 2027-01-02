use super::{
    Local, Pane, Setting, Showing,
    interactive::AgentView,
    message::composing,
    now,
    settings::{Efforts, effort_label, efforts, limit, mode, model_label},
};
use crate::format::short_path;
use crate::keys::{self, context};
use crate::names::logo;
use crate::theme::{CARD, CONTROL, HEIGHT, LOW, NEW_COLUMN, Palette, Themed as _, column};
use crate::widgets::{
    Focusable as _, Look, Type as _, avatar, button, chip, field as frame, fitted, icon, input,
    popover,
};
use bc_proto::{Account, Call, Config, Feature, Mode, Place, ProjectId};
use gpui::{
    Anchor, AnyView, App, Context, Div, Focusable as _, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Backspace, Enter, Escape, MoveDown, MoveUp, Paste, Undo};
use gpui_component::tooltip::Tooltip;

fn setting_ink(what: Setting, quiet: bool, p: &Palette) -> Option<gpui::Hsla> {
    match what {
        _ if quiet => Some(p.text_3),
        Setting::Model => Some(p.sort),
        Setting::Effort => Some(p.title),
        Setting::Account | Setting::Mode => None,
    }
}

/// What the agent may do, in words or as an icon.
fn mode_sign(agent: &str, mode: Mode) -> impl Fn(bool, &App) -> Stateful<Div> + use<> {
    let Mode { name, full } = mode;
    let (path, does) = if full {
        let does = "changes files and runs commands, and hardly ever asks before";
        ("bc/unlocked.svg", does)
    } else {
        let does = "has no full access: it may stop to ask you, or be kept from something";
        ("bc/approval.svg", does)
    };
    let told = format!("Mode: {name}. {agent} {does}.");
    let (name, told) = (SharedString::from(name), SharedString::from(told));
    move |whole: bool, cx: &App| {
        let (ink, told) = (cx.palette().text_3, told.clone());
        let words = || {
            div()
                .debug_selector(|| "mode words".into())
                .child(name.clone())
        };
        div()
            .id("mode")
            .debug_selector(|| "mode".into())
            .h(px(LOW))
            .px(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .t13()
            .text_color(ink)
            .whitespace_nowrap()
            .child(icon(path, 14., ink))
            .children(whole.then(words))
            .tooltip(move |window, cx| Tooltip::new(told.clone()).build(window, cx))
    }
}

impl Pane {
    #[cfg(unix)]
    fn picker(&self, cx: &App) -> Option<WeakEntity<crate::shell::machines::Fleet>> {
        let fleet = self.fleet.as_ref()?;
        (fleet.upgrade()?.read(cx).configured(cx) || self.needs_placement()).then(|| fleet.clone())
    }

    pub(crate) fn machine_badge(&self, cx: &App) -> Option<Stateful<Div>> {
        let store = self.store.read(cx);
        if !store.has(Feature::Machines) {
            return None;
        }
        let (config, thread) = match self.showing? {
            Showing::New(_) => (self.current()?.chosen.as_ref(), None),
            Showing::Thread(id) => (Some(&store.thread(id)?.config), Some(id)),
        };
        let tools = config.and_then(|c| c.teleport.as_ref());
        #[cfg(unix)]
        let picker = if tools.is_some() {
            self.fleet.clone()
        } else {
            self.picker(cx)
        };
        #[cfg(unix)]
        let selectable = picker.is_some();
        #[cfg(not(unix))]
        let selectable = false;
        let remote = store.remote_label();
        let running = thread.and_then(|id| store.running_checks(id));
        let last = thread.and_then(|id| store.last_check(id));
        if !selectable && remote.is_none() && tools.is_none() && running.is_none() && last.is_none()
        {
            return None;
        }
        let host = remote.unwrap_or("this PC");
        let agent = match tools {
            Some(route) => format!("Tools on {}", route.machine),
            None if thread.is_none() => format!("Start on {host}"),
            None => format!("Agent on {host}"),
        };
        let (label, detail) = if let Some(names) = &running {
            (format!("Checks running on {names}"), Some(agent))
        } else {
            (
                agent,
                last.map(|name| format!("Last remote check on {name}"))
                    .or_else(|| tools.map(|_| format!("Codex on {host}"))),
            )
        };
        let mut tip = if let Some(route) = tools {
            format!(
                "Codex runs on {host}. Teleport runs its tools on {}.",
                route.machine
            )
        } else {
            format!("The agent and its files are on {host}.")
        };
        if let Some(names) = &running {
            tip.push_str(&format!(" Running remote checks on {names}."));
        } else if let Some(name) = last {
            tip.push_str(&format!(" The last remote check ran on {name}."));
        }
        if selectable {
            tip.push_str(" Click to choose a machine.");
        }
        let p = cx.palette();
        let (bg, ink, sub) = if running.is_some() {
            (p.primary, p.on_primary, p.on_primary_2)
        } else if remote.is_some() || tools.is_some() {
            (p.selected, p.point, p.text_2)
        } else {
            (p.fill, p.text_2, p.point)
        };
        let badge = div()
            .id("thread-machine")
            .h(px(if detail.is_some() { 40. } else { 30. }))
            .flex_none()
            .max_w(px(260.))
            .when(thread.is_none(), |d| d.min_w(px(176.)))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(9.))
            .rounded(px(CONTROL))
            .bg(bg)
            .text_color(ink)
            .child(icon(
                if remote.is_some() || tools.is_some() || running.is_some() {
                    "icons/network.svg"
                } else {
                    "icons/cpu.svg"
                },
                16.,
                ink,
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_grow_1()
                    .flex()
                    .flex_col()
                    .child(div().t13().bold().cut().child(label.clone()))
                    .when_some(detail, |d, detail| {
                        d.child(
                            div()
                                .t12()
                                .text_color(sub)
                                .cut()
                                .child(detail.clone())
                                .debug_selector(move || format!("machine detail {detail}")),
                        )
                    }),
            )
            .debug_selector(move || format!("thread machine {label}"))
            .tooltip(crate::widgets::unless_covered(move |w, cx| {
                Tooltip::new(tip.clone()).build(w, cx)
            }));
        #[cfg(unix)]
        let badge = badge.when_some(picker, |d, fleet| {
            let hover = if running.is_some() {
                p.primary_hover
            } else {
                p.fill_hover
            };
            d.child(icon("icons/chevron-down.svg", 13., ink))
                .map(|d| crate::features::menu(d, Feature::Machines))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(move |event, w, cx| {
                    let _ = fleet.update(cx, |f, cx| f.open_picker(event, w, cx));
                })
        });
        Some(badge)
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
            .debug_selector(|| "new project".into())
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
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
            .child(
                div()
                    .flex()
                    .max_w_full()
                    .items_center()
                    .gap(px(4.))
                    .child(path)
                    .children(self.agent_button(cx.weak_entity(), false, cx)),
            )
            .when_some(self.machine_badge(cx), |d, badge| {
                let row = div().w_full().flex().justify_center().items_center().gap(px(6.)).child(badge);
                #[cfg(unix)]
                let row = row.when_some(self.picker(cx), |d, fleet| {
                    d.child(button("auto-place", "Auto", Look::Secondary, cx)
                        .debug_selector(|| "auto place".into())
                        .map(|d| crate::features::menu(d, Feature::Machines))
                        .tooltip(|w, cx| Tooltip::new("Choose a machine for this thread using available CPU and memory. Click before typing.").build(w, cx))
                        .on_click(move |_, w, cx| {
                            let _ = fleet.update(cx, |f, cx| f.auto(w, cx));
                        }))
                });
                d.child(row)
            })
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
            Setting::Mode => "mode",
        };
        let menu = self.menu.as_ref().filter(|m| m.what == what);
        let open = menu.is_some();
        let sign = (what == Setting::Account).then(|| {
            let store = self.store.read(cx);
            logo(store.account(self.config(cx)?.account)?)
        });
        let control = chip(id, sign.flatten(), label, what == Setting::Account, cx)
            .debug_selector(move || id.into())
            .min_w_0()
            .max_w_full()
            .overflow_hidden()
            .whitespace_nowrap()
            .when_some(setting_ink(what, quiet, cx.palette()), |d, ink| {
                d.text_color(ink)
            })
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
        let fresh = matches!(self.showing, Some(Showing::New(_)));
        div()
            .relative()
            .min_w_0()
            .child(control)
            .when_some(menu, |d, menu| {
                // On a new thread the card sits in the middle of the window, so the picker opens below its border.
                let (top, corner) = if fresh {
                    (LOW + 26., Anchor::TopLeft)
                } else {
                    (-8., Anchor::BottomLeft)
                };
                d.child(div().absolute().top(px(top)).left_0().child(popover(
                    corner,
                    menu.picker.clone(),
                    cx,
                )))
            })
    }

    /// Where the next message runs, and the mode of the agent, which loses its words first.
    fn beside_settings(
        &self,
        account: Option<&Account>,
        config: Option<&Config>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let set = account.zip(config);
        let reported = self.conversation(cx).and_then(|t| t.live.mode.clone());
        let mode = reported
            .or_else(|| set.and_then(|(a, c)| mode(a, c)))
            .or_else(|| account?.mode.clone());
        let start = self.start(cx);
        let skill = self.skill(cx);
        let mode = account.zip(mode).map(|(a, m)| mode_sign(&a.agent, m));
        let offers = set.is_some_and(|(a, _)| !a.modes.is_empty());
        let menu = self.menu.as_ref().filter(|m| m.what == Setting::Mode);
        let open = menu.is_some();
        let (starts, some) = (start.is_some(), mode.is_some());
        let signs = u8::from(starts) + u8::from(some) + u8::from(skill.is_some());
        if signs == 0 {
            return None;
        }
        let least = 38. * f32::from(signs) - 8.;
        let pane = cx.weak_entity();
        let picks = pane.clone();
        let told = move |step, cx: &mut App| {
            if starts {
                Self::cut_start(&pane, step == 2, cx);
            }
        };
        let row = move |step, cx: &mut App| {
            div()
                .flex()
                .gap(px(8.))
                .children(start.as_ref().map(|start| start(step < 2, cx)))
                .children(skill.as_ref().map(|skill| skill(step < 2, cx)))
                .children(mode.as_ref().map(|mode| {
                    let sign = mode(step < 1, cx).ml_auto();
                    if offers {
                        Self::picks_mode(sign, open, step < 1, picks.clone(), cx)
                    } else {
                        sign
                    }
                }))
        };
        let corner = if matches!(self.showing, Some(Showing::New(_))) {
            (LOW + 26., Anchor::TopRight)
        } else {
            (-8., Anchor::BottomRight)
        };
        let row = fitted(2, told, row).min_w(px(least)).relative();
        Some(row.when_some(menu, |d, menu| {
            let (top, corner) = corner;
            let picker = popover(corner, menu.picker.clone(), cx);
            d.child(div().absolute().top(px(top)).right_0().child(picker))
        }))
    }

    fn picks_mode(
        sign: Stateful<Div>,
        open: bool,
        whole: bool,
        pane: WeakEntity<Self>,
        cx: &App,
    ) -> Stateful<Div> {
        let p = cx.palette();
        let hover = p.fill_hover;
        let closes = pane.clone();
        sign.rounded(px(CONTROL))
            .bg(if open { p.selected } else { p.fill })
            .text_color(p.text_2)
            .hover(move |s| s.bg(hover))
            .focus_stop(cx)
            .when(whole, |d| {
                d.child(icon("icons/chevron-down.svg", 14., p.text_2))
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                // As in `setting`.
                let _ = closes.update(cx, |this, _| {
                    this.closing = open.then_some(Setting::Mode);
                });
            })
            .on_click(move |_, window, cx| {
                let _ = pane.update(cx, |this, cx| {
                    if this.closing.take() == Some(Setting::Mode) {
                        this.focus_composer(window, cx);
                    } else {
                        this.pick(Setting::Mode, window, cx);
                    }
                });
            })
    }

    /// Quiet while it would do nothing.
    pub(super) fn send_look(&self) -> Look {
        let ready = |s: &Local| !s.draft.is_blank() && !s.draft.locked() && !s.configuring;
        if self.current().is_some_and(ready) && !self.waits_for_words() && !self.translates_here() {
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
        let model = model_label(account, config.as_ref());
        let efforts =
            (account.zip(config.as_ref())).map_or(Efforts::Offered, |(a, c)| efforts(a, c));
        let later = efforts == Efforts::Later;
        let effort = effort_label(account, config.as_ref());
        let hybrid = self.hybrid(cx);
        let look = if hybrid && !self.can_submit(cx) {
            Look::Off
        } else {
            self.send_look()
        };
        let ink = if look == Look::Primary {
            p.on_primary
        } else {
            p.text_3
        };
        let controls = div()
            .min_h(px(HEIGHT))
            .when(hybrid, |d| d.flex_wrap())
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.setting(Setting::Account, name, false, cx))
            .child(self.setting(Setting::Model, model, false, cx))
            .when(efforts != Efforts::None, |d| {
                d.child(self.setting(Setting::Effort, effort, later, cx))
            })
            .children(self.beside_settings(account, config.as_ref(), cx))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(8.))
                    .ml_auto()
                    .when(hybrid, |d| {
                        d.children(self.agent_button(cx.weak_entity(), true, cx))
                    })
                    .children(self.translator(cx))
                    .children(self.microphone(cx))
                    .child(
                        button("send", "Send", look, cx)
                            .child(icon("icons/arrow-up.svg", 16., ink))
                            .debug_selector(|| "send".into())
                            .when(look != Look::Off, |d| {
                                d.on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
                            }),
                    ),
            );
        let fresh = matches!(self.showing, Some(Showing::New(_)));
        let (width, padding, gap, field_min_h) = if fresh {
            (NEW_COLUMN, 16., 12., 108.)
        } else {
            (column(cx), 12., 8., 40.)
        };
        let sending = self
            .current()
            .is_some_and(|s| s.draft.locked() || s.submitting);
        let offered = self.suggestion(cx).is_some();
        let field = div()
            .key_context(if offered {
                "Composer NextPrompt"
            } else if self.offers_commands(window, cx) {
                "Composer Slash"
            } else {
                context::COMPOSER
            })
            .on_action(cx.listener(|this, _: &keys::AcceptSuggestion, window, cx| {
                if !this.pick_command(window, cx) && !this.accept_suggestion(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(Self::change_reply))
            .min_h(px(field_min_h))
            .px(px(4.))
            .debug_selector(|| "field".into())
            .capture_action(cx.listener(|this, key: &Enter, window, cx| {
                if !key.shift {
                    cx.stop_propagation();
                    if !keys::held(cx)
                        && (composing(&this.field, window, cx) || !this.pick_command(window, cx))
                    {
                        this.send(window, cx);
                    }
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| this.up(window, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| this.down(window, cx)))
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
                } else if this.leave_commands(window, cx) {
                    keys::stepped(cx);
                    cx.stop_propagation();
                } else if this.leaves_dictation(cx) || this.leaves_translation(cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Undo, window, cx| this.undo_clear(window, cx)))
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                let closed = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    (this.transcript).update(cx, |view, cx| view.close_find(window, cx))
                };
                if this.menu.is_some() {
                    this.focus_composer(window, cx);
                } else if closed(this, window, cx)
                    || this.dialog_key(bc_proto::terminal::Key::Escape, window, cx)
                    || this.clear_at_second(window, cx)
                {
                    keys::stepped(cx);
                } else if this.dismiss_suggestion(cx) {
                    keys::stepped(cx);
                    cx.stop_propagation();
                } else if !this.hybrid(cx)
                    && this.current().is_some_and(|s| s.draft.is_empty())
                    && this
                        .conversation(cx)
                        .is_some_and(|t| t.live.asks.is_empty())
                    && this.running(cx)
                {
                    if !keys::held(cx) && keys::leaving(cx).is_none() {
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
            .child(
                input(&self.field, sending, cx)
                    .prose()
                    .min_h(px(field_min_h))
                    .items_start(),
            );
        let error = self.refusal(cx).or_else(|| self.current()?.draft.fault()).or_else(|| {
            (self.current()?.draft.pending() && *store.link() != crate::store::Link::Online)
                .then(|| "There is no connection to the daemon. Pictures will be saved when it returns.".into())
        });
        let focused = self.field.focus_handle(cx).is_focused(window);
        let content = frame(focused, cx)
            .debug_selector(|| "composer".into())
            .w_full()
            .max_w(px(width))
            .min_w_0()
            .p(px(padding))
            .bg(p.raised)
            .rounded(px(CARD))
            .t14()
            .when_some(error, |d, error| {
                d.child(div().t13().text_color(p.fault).pb(px(4.)).child(error))
            })
            .children(self.strip(window, cx))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(field.flex_1().min_w_0())
                    .when(offered, |d| d.child(self.suggestion_badge(cx))),
            )
            .child(div().h(px(gap)))
            .child(controls);
        let (top, bottom) = if fresh { (24., 8.) } else { (8., 16.) };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .px(px(16.))
            .pt(px(top))
            .pb(px(bottom))
            .children(self.reply_buttons(cx))
            .children(self.recording_bar(width, cx))
            .child(
                div()
                    .relative()
                    .w_full()
                    .max_w(px(width))
                    .child(content)
                    .children(self.commands(fresh, window, cx)),
            )
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.previews.update(cx, |cache, cx| {
            cache.begin(crate::previews::View::Composer, window, cx)
        });
        self.sync_placeholder(window, cx);
        let tiles = self.current().is_some_and(|s| !s.draft.tiles.is_empty());
        let taken = tiles || self.dictates_here();
        let width = if matches!(self.showing, Some(Showing::New(_))) {
            NEW_COLUMN
        } else {
            column(cx)
        };
        if self.status.read(cx).taken != taken || self.status.read(cx).width != width {
            self.status.update(cx, |status, _| {
                status.taken = taken;
                status.width = width;
            });
        }
        crate::widgets::reveal_caret(self.reveal.take(), window, cx);
        let Some(showing) = self.showing else {
            return div();
        };
        let pane = div().size_full().flex().flex_col().t13();
        match showing {
            Showing::New(id) => pane.child(
                div()
                    .id("new-thread")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .child(div().flex_1().min_h(px(16.)))
                    .child(self.new_thread(id, cx))
                    .children(self.transition(cx))
                    .child(self.deck(window, cx))
                    .child(
                        div()
                            .w_full()
                            .h(px(40.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .child(self.status.clone()),
                    )
                    .child(div().flex_1()),
            ),
            Showing::Thread(_) => {
                let area = div().relative().flex_1().min_h_0().overflow_hidden();
                let transcript = AnyView::from(self.transcript.clone())
                    .cached(StyleRefinement::default().size_full());
                let rail = self.transcript.read(cx).rail_overlay();
                let pane = pane.children(self.transition(cx));
                if let Some(owner) = self.owner(cx) {
                    let split = self.agent_view(cx) == AgentView::Split;
                    let why = self
                        .current()
                        .and_then(|l| l.terminal_error.as_ref())
                        .map(|(text, _)| text.clone());
                    let paused = owner.detached && self.hybrid(cx);
                    let status = if paused {
                        Some(
                            "Transcript paused. Use the terminal to continue with this agent."
                                .to_owned(),
                        )
                    } else if owner.detached {
                        Some("Transcript paused. Exit the agent in its terminal to resume the original saved session.".to_owned())
                    } else {
                        why
                    };
                    let pane = pane.when_some(status, |d, text| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .px(px(12.))
                                .t12()
                                .text_color(cx.palette().fault)
                                .debug_selector(|| "transcript status".into())
                                .child(text)
                                .when(paused, |d| {
                                    d.child(
                                        button("show-agent", "Open terminal", Look::Secondary, cx)
                                            .debug_selector(|| "open paused terminal".into())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.choose_view(AgentView::Terminal, window, cx)
                                            })),
                                    )
                                }),
                        )
                    });
                    if self.hybrid(cx) {
                        return pane
                            .child(
                                area.debug_selector(|| "transcript".into())
                                    .child(transcript)
                                    .child(rail),
                            )
                            .when(!owner.detached && owner.prompt.is_some(), |d| {
                                let lines = if owner.prompt
                                    == Some(bc_proto::terminal::PromptKind::Question)
                                {
                                    16.
                                } else {
                                    12.
                                };
                                let height = crate::theme::code_line() * lines + LOW + 72.;
                                d.child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .justify_center()
                                        .px(px(16.))
                                        .pt(px(8.))
                                        .h(px(height))
                                        .max_h(gpui::relative(0.55))
                                        .min_h_0()
                                        .child(
                                            div()
                                                .w_full()
                                                .max_w(px(width))
                                                .h_full()
                                                .min_w_0()
                                                .children(self.terminal.clone()),
                                        ),
                                )
                            })
                            .child(self.deck(window, cx));
                    }
                    let history = div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_hidden()
                        .debug_selector(|| "read-only transcript".into())
                        .child(transcript);
                    let terminal = div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_hidden()
                        .when(split, |d| d.border_l_1().border_color(cx.palette().line))
                        .children(self.terminal.clone());
                    return pane.child(
                        area.flex()
                            .when(split, |d| d.child(history))
                            .child(terminal),
                    );
                }
                pane.child(
                    area.debug_selector(|| "transcript".into())
                        .child(transcript)
                        .child(rail),
                )
                .when_some(self.current().and_then(|s| s.card.as_ref()), |d, card| {
                    d.child(self.render_card(card, window, cx))
                })
                .child(self.status.clone())
                .child(self.deck(window, cx))
            }
        }
    }
}

#[test]
fn only_live_model_and_effort_get_their_inks() {
    use gpui_component::theme::ThemeMode;
    let p = Palette::new(ThemeMode::Dark);
    assert_eq!(setting_ink(Setting::Account, false, &p), None);
    for (what, ink) in [(Setting::Model, p.sort), (Setting::Effort, p.title)] {
        assert_eq!(setting_ink(what, false, &p), Some(ink));
        assert_eq!(setting_ink(what, true, &p), Some(p.text_3));
    }
}
