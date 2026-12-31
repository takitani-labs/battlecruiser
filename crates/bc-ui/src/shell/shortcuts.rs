//! Settings tab for customizing shortcuts with live OS and internal conflict checks.

use super::*;
use crate::conflicts::{self, SystemBind};
use crate::shortcuts::{Captured, Command, CustomShortcuts, capture_keystroke, key_of};
use crate::theme::{CONTROL, GUTTER};
use crate::widgets::{Focusable as _, button, keycap_exact};
use gpui::{KeyDownEvent, ScrollHandle, Stateful, WeakEntity};
use gpui_component::scroll::ScrollableElement as _;

struct Pending {
    cmd: Command,
    display: String,
    message: String,
    swap_with: Option<Command>,
    can_force: bool,
}

pub(super) struct Shortcuts {
    shell: WeakEntity<Shell>,
    store: Entity<Store>,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    focused: Option<usize>,
    system: Vec<SystemBind>,
    _loading: Option<Task<()>>,
    capturing: Option<Command>,
    capture_focus: FocusHandle,
    pending: Option<Pending>,
}

impl Shortcuts {
    pub(super) fn new(
        shell: WeakEntity<Shell>,
        store: Entity<Store>,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = Command::ALL
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        let capture_focus = cx.focus_handle();
        let mut view = Self {
            shell,
            store,
            rows,
            scroll: ScrollHandle::new(),
            focused: None,
            system: vec![],
            _loading: None,
            capturing: None,
            capture_focus,
            pending: None,
        };
        view.refresh_system(cx);
        view
    }

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capturing = None;
        self.pending = None;
        self.refresh_system(cx);
        if let Some(first) = self.visible_indices(cx).next() {
            self.rows[first].focus(window, cx);
        }
    }

    fn refresh_system(&mut self, cx: &mut Context<Self>) {
        let task = conflicts::system_binds_for(cx);
        self._loading = Some(cx.spawn(async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |s, cx| {
                s.system = found;
                cx.notify();
            });
        }));
    }

    fn visible_indices(&self, cx: &App) -> impl Iterator<Item = usize> + use<> {
        let off = conflicts::off_features(self.store.read(cx));
        let mut out = Vec::new();
        for &group in Command::GROUPS {
            for (i, cmd) in Command::ALL.iter().enumerate() {
                if cmd.group() == group && cmd.feature().is_none_or(|f| !off.contains(&f)) {
                    out.push(i);
                }
            }
        }
        out.into_iter()
    }

    fn begin_capture(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.capturing = Some(cmd);
        self.pending = None;
        self.capture_focus.focus(window, cx);
        cx.notify();
    }

    fn cancel_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let back = self
            .capturing
            .take()
            .and_then(|cmd| Command::ALL.iter().position(|c| *c == cmd));
        self.pending = None;
        if let Some(at) = back {
            self.rows[at].focus(window, cx);
        }
        cx.notify();
    }

    fn on_capture_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cmd) = self.capturing else {
            return;
        };
        cx.stop_propagation();
        match capture_keystroke(&event.keystroke) {
            Captured::Ignore => {}
            Captured::Cancel => self.cancel_capture(window, cx),
            Captured::Reserved(reason) => {
                self.pending = Some(Pending {
                    cmd,
                    display: String::new(),
                    message: reason.into(),
                    swap_with: None,
                    can_force: false,
                });
                cx.notify();
            }
            Captured::Ready(display) => self.evaluate(cmd, display, window, cx),
        }
    }

    fn evaluate(
        &mut self,
        cmd: Command,
        display: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let off = conflicts::off_features(self.store.read(cx));
        let custom = cx
            .try_global::<CustomShortcuts>()
            .cloned()
            .unwrap_or_default();
        let os_hit = conflicts::check_candidate(&display, &self.system);
        let internal_hit = custom.internal_conflict(cmd, &display, &off);
        if os_hit.is_none() && internal_hit.is_none() {
            self.apply(cmd, display, None, window, cx);
            return;
        }
        let message = match (os_hit, internal_hit) {
            (Some(sys), Some(other)) => format!(
                "{display} is used by {} ({}) and by \"{}\". Pick another key or click Use anyway.",
                sys.owner,
                sys.advice,
                other.label()
            ),
            (Some(sys), None) => format!(
                "{display} conflicts with {}. {} Pick another key or click Use anyway.",
                sys.owner, sys.advice
            ),
            (None, Some(other)) => format!(
                "{display} is already used by \"{}\". Pick another key or click Swap.",
                other.label()
            ),
            (None, None) => unreachable!(),
        };
        self.pending = Some(Pending {
            cmd,
            display,
            message,
            swap_with: internal_hit,
            can_force: true,
        });
        cx.notify();
    }

    fn apply(
        &mut self,
        cmd: Command,
        display: String,
        swap_with: Option<Command>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut custom = cx
            .try_global::<CustomShortcuts>()
            .cloned()
            .unwrap_or_default();
        custom.set_or_swap(cmd, display, swap_with);
        cx.set_global(custom);
        keys::rebind(cx);
        self.cancel_capture(window, cx);
    }

    fn reset(&mut self, cmd: Command, cx: &mut Context<Self>) {
        let mut custom = cx
            .try_global::<CustomShortcuts>()
            .cloned()
            .unwrap_or_default();
        custom.reset(cmd);
        cx.set_global(custom);
        keys::rebind(cx);
        cx.notify();
    }

    fn reset_all(&mut self, cx: &mut Context<Self>) {
        let mut custom = cx
            .try_global::<CustomShortcuts>()
            .cloned()
            .unwrap_or_default();
        custom.reset_all();
        cx.set_global(custom);
        keys::rebind(cx);
        cx.notify();
    }

    fn step(&self, from: usize, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let visible: Vec<usize> = self.visible_indices(cx).collect();
        let Some(pos) = visible.iter().position(|&i| i == from) else {
            return;
        };
        let next = if down {
            (pos + 1).min(visible.len().saturating_sub(1))
        } else {
            pos.saturating_sub(1)
        };
        if let Some(&target) = visible.get(next) {
            self.rows[target].focus(window, cx);
        }
    }

    fn row(&self, at: usize, cmd: Command, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.palette();
        let fill = p.fill;
        let current = key_of(cmd, cx);
        let is_custom = cx
            .try_global::<CustomShortcuts>()
            .is_some_and(|s| s.is_custom(cmd));
        let capturing = self.capturing == Some(cmd);
        let os_conflict = conflicts::check_candidate(&current, &self.system);
        let pending = self.pending.as_ref().filter(|p| p.cmd == cmd);
        let subtitle = if capturing && pending.is_none() {
            Some(("Press new shortcut… (Esc to cancel)".to_owned(), p.link))
        } else if let Some(warn) = pending {
            Some((warn.message.clone(), p.ask))
        } else if let Some(sys) = os_conflict {
            Some((
                format!("Conflicts with {}. {}", sys.owner, sys.advice),
                p.ask,
            ))
        } else {
            None
        };

        let right = if capturing {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .when_some(pending.filter(|w| w.can_force), |d, warn| {
                    let label = if warn.swap_with.is_some()
                        && conflicts::check_candidate(&warn.display, &self.system).is_none()
                    {
                        "Swap"
                    } else {
                        "Use anyway"
                    };
                    let display = warn.display.clone();
                    let swap_with = warn.swap_with;
                    d.child(
                        button(("force", at), label, Look::Secondary, cx)
                            .debug_selector(|| "use anyway".into())
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.apply(cmd, display.clone(), swap_with, w, cx);
                            })),
                    )
                })
                .child(
                    button(("cancel", at), "Cancel", Look::Ghost, cx)
                        .debug_selector(|| "cancel capture".into())
                        .on_click(cx.listener(|s, _, w, cx| s.cancel_capture(w, cx))),
                )
        } else {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .when(is_custom, |d| {
                    d.child(
                        button(("reset", at), "Reset", Look::Ghost, cx)
                            .debug_selector(|| format!("reset {}", cmd.label()))
                            .on_click(cx.listener(move |s, _, _, cx| s.reset(cmd, cx))),
                    )
                })
                .child(keycap_exact(current, cx))
        };

        div()
            .id(("shortcut", at))
            .debug_selector(|| format!("shortcut {}", cmd.label()))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(CONTROL))
            .when(capturing, |d| d.bg(p.selected))
            .when(!capturing, |d| d.hover(move |d| d.bg(fill)))
            .focus_stop(cx)
            .track_focus(&self.rows[at])
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium().child(cmd.label()))
                    .children(subtitle.map(|(text, ink)| {
                        div()
                            .t12()
                            .text_color(ink)
                            .debug_selector(|| text.clone())
                            .child(text)
                    })),
            )
            .child(right)
            .on_click(cx.listener(move |s, _, w, cx| {
                if s.capturing != Some(cmd) {
                    s.begin_capture(cmd, w, cx);
                }
            }))
            .on_action(cx.listener(move |s, _: &keys::Pick, w, cx| {
                if !keys::held(cx) {
                    s.begin_capture(cmd, w, cx);
                }
            }))
            .on_action(cx.listener(move |s, _: &keys::Up, w, cx| s.step(at, false, w, cx)))
            .on_action(cx.listener(move |s, _: &keys::Down, w, cx| s.step(at, true, w, cx)))
            .on_action(cx.listener(|s, _: &keys::First, w, cx| {
                if let Some(first) = s.visible_indices(cx).next() {
                    s.rows[first].focus(w, cx);
                }
            }))
            .on_action(cx.listener(|s, _: &keys::Last, w, cx| {
                if let Some(last) = s.visible_indices(cx).last() {
                    s.rows[last].focus(w, cx);
                }
            }))
    }
}

impl Render for Shortcuts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let visible: Vec<usize> = self.visible_indices(cx).collect();
        let mut children = Vec::new();
        let mut scroll_indices = Vec::with_capacity(visible.len());
        let mut last_group: Option<&str> = None;
        let mut first_group = true;
        for &i in &visible {
            let group = Command::ALL[i].group();
            if last_group != Some(group) {
                let heading = div()
                    .debug_selector(move || format!("shortcut group {group}"))
                    .px(px(10.))
                    .pt(px(if first_group { 4. } else { 12. }))
                    .pb(px(4.))
                    .when(!first_group, |d| {
                        d.mt(px(10.)).border_t_1().border_color(p.line)
                    })
                    .t12()
                    .bold()
                    .text_color(p.text_2)
                    .child(group);
                children.push(heading.into_any_element());
                last_group = Some(group);
                first_group = false;
            }
            scroll_indices.push(children.len() + 2);
            children.push(self.row(i, Command::ALL[i], cx).into_any_element());
        }
        let focused = visible
            .iter()
            .position(|&i| self.rows[i].is_focused(window));
        if focused != self.focused
            && let Some(pos) = focused
        {
            let target = if pos == 0 { 0 } else { scroll_indices[pos] };
            self.scroll.scroll_to_item(target);
        }
        self.focused = focused;
        let has_custom = cx
            .try_global::<CustomShortcuts>()
            .is_some_and(CustomShortcuts::has_any);
        let capturing = self.capturing.is_some();

        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pb(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(p.text_2)
                    .child("Click a shortcut or press Enter to change it. New shortcuts are checked against your system before saving."),
            )
            .when(has_custom, |d| {
                d.child(
                    button("reset-all", "Reset all", Look::Ghost, cx)
                        .debug_selector(|| "reset all shortcuts".into())
                        .on_click(cx.listener(|s, _, _, cx| s.reset_all(cx))),
                )
            });

        let tab_switch = div()
            .debug_selector(|| "shortcuts tab switch".into())
            .mb(px(8.))
            .rounded(px(CONTROL))
            .border_1()
            .border_color(p.line)
            .bg(p.sidebar)
            .child(super::settings::tab_switch_option(self.shell.clone(), cx));

        div()
            .relative()
            .min_h_0()
            .flex()
            .flex_col()
            .when(capturing, |d| {
                d.key_context(context::CAPTURE)
                    .track_focus(&self.capture_focus)
                    .on_key_down(cx.listener(Self::on_capture_key))
            })
            .child(
                div()
                    .id("shortcuts-settings")
                    .debug_selector(|| "shortcuts settings".into())
                    .key_context(context::SHORTCUTS)
                    .track_scroll(&self.scroll)
                    .min_h_0()
                    .overflow_y_scroll()
                    .pr(px(GUTTER))
                    .child(header)
                    .child(tab_switch)
                    .children(children),
            )
            .vertical_scrollbar(&self.scroll)
    }
}
