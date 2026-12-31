//! A short list with a filter, for choosing one thing: an account, a model, a project.

use crate::keys::{Back, Down, PageDown, PageUp, Pick, SetDefault, Up, context};
use crate::rank::{fold, rank};
use crate::theme::{AROUND, CONTROL, GUTTER, HEIGHT, Themed as _};
use crate::widgets::{
    Look, ROW, Type as _, avatar, button, icon, input, keycap, list_row, row_icon_colored,
};
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, Focusable as _, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, UniformListScrollHandle, Window,
    div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};

const VISIBLE: usize = 16;

pub enum Symbol {
    /// The tile of a project, in this of the colours.
    Project(usize),
    Icon(&'static str),
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChoiceAction {
    Set(SharedString),
    /// Keyboard only. The Reset button lives in the footer.
    Reset,
}

pub struct DefaultsBar {
    pub label: SharedString,
    pub reset: bool,
}

pub struct Choice<T> {
    pub value: T,
    pub symbol: Symbol,
    pub label: SharedString,
    pub detail: SharedString,
    /// At the right end, for example an age.
    pub note: SharedString,
    pub action: Option<ChoiceAction>,
    pub current: bool,
    /// Cannot be picked, and `detail` says why.
    pub off: bool,
}

pub enum PickerEvent<T> {
    Picked(T),
    SetDefault(T),
    ResetDefault,
    ChooseAccounts,
    Closed,
}

/// The owner draws it in `widgets::popover` and focuses it.
pub struct Picker<T> {
    choices: Vec<Choice<T>>,
    names: Vec<String>,
    /// Indexes into `choices`, best match first.
    shown: Vec<usize>,
    /// Index into `shown`.
    cursor: usize,
    filter: Entity<InputState>,
    scroll: UniformListScrollHandle,
    width: f32,
    note: SharedString,
    unused: Option<usize>,
    defaults: Option<DefaultsBar>,
    _typing: Subscription,
}

impl<T: Clone + 'static> EventEmitter<PickerEvent<T>> for Picker<T> {}

impl<T: Clone + 'static> Picker<T> {
    pub fn new(
        title: impl Into<SharedString>,
        width: f32,
        choices: Vec<Choice<T>>,
        current: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(title));
        let typing = cx.subscribe(&filter, |this, filter, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.shown = rank(&filter.read(cx).value(), &this.names);
                this.move_to(0, cx);
            }
        });
        let name = |c: &Choice<T>| fold(&c.label);
        Self {
            names: choices.iter().map(name).collect(),
            shown: (0..choices.len()).collect(),
            cursor: current.min(choices.len().saturating_sub(1)),
            choices,
            filter,
            scroll: UniformListScrollHandle::new(),
            width,
            note: SharedString::default(),
            unused: None,
            defaults: None,
            _typing: typing,
        }
    }

    /// A line above the choices: what any of them will do, or why none can be picked.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = note.into();
        self
    }

    pub fn set_note(&mut self, note: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.note = note.into();
        cx.notify();
    }

    pub fn accounts(mut self, unused: Option<usize>) -> Self {
        self.unused = unused;
        self
    }

    pub fn defaults(mut self, defaults: Option<DefaultsBar>) -> Self {
        self.defaults = defaults;
        self
    }

    pub fn refresh_choices(
        &mut self,
        choices: Vec<Choice<T>>,
        note: SharedString,
        defaults: Option<DefaultsBar>,
        cx: &mut Context<Self>,
    ) {
        if self
            .choices
            .iter()
            .map(|c| &c.label)
            .ne(choices.iter().map(|c| &c.label))
        {
            self.replace(choices, |c| &c.label, cx);
        } else {
            self.choices = choices;
        }
        self.note = note;
        self.defaults = defaults;
        cx.notify();
    }

    /// The cursor stays on the choice with the same `key`.
    pub fn replace(
        &mut self,
        choices: Vec<Choice<T>>,
        key: impl Fn(&Choice<T>) -> &SharedString,
        cx: &mut Context<Self>,
    ) {
        let before = self
            .shown
            .get(self.cursor)
            .and_then(|i| self.choices.get(*i))
            .map(|c| key(c).clone());
        self.names = choices.iter().map(|c| fold(&c.label)).collect();
        self.shown = rank(&self.filter.read(cx).value(), &self.names);
        let cursor = before
            .and_then(|before| self.shown.iter().position(|&i| *key(&choices[i]) == before))
            .unwrap_or_default();
        self.choices = choices;
        // Otherwise a list that was scrolled with the mouse would jump back.
        if cursor != self.cursor {
            self.move_to(cursor, cx);
        }
        cx.notify();
    }

    /// Whether nothing matches what was typed.
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Center);
        // `InputState::focus` would start the caret's timer in an inactive window too, where nothing stops it.
        window.focus(&self.filter.focus_handle(cx), cx);
    }

    fn move_to(&mut self, cursor: usize, cx: &mut Context<Self>) {
        self.cursor = cursor.min(self.shown.len().saturating_sub(1));
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn pick(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(choice) = self.shown.get(row).and_then(|i| self.choices.get(*i))
            && !choice.off
        {
            cx.emit(PickerEvent::Picked(choice.value.clone()));
        }
    }

    fn act_on(&self, row: usize, cx: &mut Context<Self>) {
        let Some(choice) = self.shown.get(row).and_then(|i| self.choices.get(*i)) else {
            return;
        };
        match choice.action {
            Some(ChoiceAction::Set(_)) => cx.emit(PickerEvent::SetDefault(choice.value.clone())),
            Some(ChoiceAction::Reset) => cx.emit(PickerEvent::ResetDefault),
            None => {}
        }
    }

    fn row(&self, row: usize, cx: &mut Context<Self>) -> Option<impl IntoElement + use<T>> {
        let p = cx.palette();
        let choice = self.choices.get(*self.shown.get(row)?)?;
        let (label, rest) = if choice.off {
            (p.text_3, p.text_3)
        } else {
            (p.text, p.text_2)
        };
        let action = match &choice.action {
            Some(ChoiceAction::Set(label)) => Some(
                div()
                    .id(("set-default", row))
                    .debug_selector(move || format!("set default {row}"))
                    .flex_none()
                    .h(px(22.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .rounded(px(CONTROL))
                    .t12()
                    .text_color(p.text_2)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.fill_hover).text_color(p.text))
                    .when(row != self.cursor, |d| {
                        d.invisible().group_hover("choice", |s| s.visible())
                    })
                    .child(label.clone())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.act_on(row, cx);
                    })),
            ),
            _ => None,
        };
        Some(
            list_row(row, row == self.cursor, choice.off, cx)
                .group("choice")
                .map(|d| match choice.symbol {
                    Symbol::Project(tint) => d.child(avatar(&choice.label, tint, 20., cx)),
                    Symbol::Icon(path) => {
                        let ink = if choice.off {
                            p.text_3
                        } else {
                            p.agent(path).unwrap_or(p.text_3)
                        };
                        d.child(row_icon_colored(path, ink))
                    }
                    Symbol::None => d,
                })
                .child(
                    div()
                        .cut()
                        .medium()
                        .text_color(label)
                        .child(choice.label.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .cut()
                        .t12()
                        .text_color(rest)
                        .child(choice.detail.clone()),
                )
                .when(!choice.note.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .t12()
                            .figures()
                            .text_color(p.text_3)
                            .child(choice.note.clone()),
                    )
                })
                .when(choice.current, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .t12()
                            .text_color(rest)
                            .child(icon("icons/check.svg", 14., p.focus))
                            .child("current"),
                    )
                })
                .children(action)
                .on_click(cx.listener(move |this, _, _, cx| this.pick(row, cx))),
        )
    }
}

impl<T: Clone + 'static> Render for Picker<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut available = window.viewport_size().height - px(AROUND);
        if self.unused.is_some() {
            available -= px(44.);
        }
        if self.defaults.is_some() {
            available -= px(44.);
        }
        let page = ((available / px(ROW)) as usize).clamp(1, VISIBLE);
        let p = cx.palette();
        let field = div()
            .h(px(40.))
            .px(px(12.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(p.line)
            .t13()
            .gap(px(8.))
            .child(icon("icons/search.svg", 16., p.text_3))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(input(&self.filter, false, cx).t13()),
            );
        let note = div()
            .flex()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(p.line)
            .t12()
            .text_color(p.text)
            .child(icon("icons/info.svg", 16., p.text_2))
            .child(
                div()
                    .debug_selector(|| "note".into())
                    .flex_1()
                    .min_w_0()
                    .child(self.note.clone()),
            );
        let none = div()
            .h(px(ROW))
            .px(px(12.))
            .flex()
            .items_center()
            .t13()
            .text_color(p.text_2)
            .child("Nothing matches");
        let rows = uniform_list(
            "choices",
            self.shown.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|row| this.row(row, cx)).collect()
            }),
        )
        .track_scroll(&self.scroll)
        .h(px(ROW * self.shown.len().min(page) as f32));
        let footer = || {
            div()
                .pt(px(4.))
                .mt(px(4.))
                .px(px(8.))
                .flex()
                .items_center()
                .justify_between()
                .border_t_1()
                .border_color(p.line)
        };
        div()
            .key_context(context::PICKER)
            .debug_selector(|| "picker".into())
            .w(px(self.width))
            .max_w_full()
            .flex()
            .flex_col()
            .on_action(
                cx.listener(|this, _: &Up, _, cx| this.move_to(this.cursor.saturating_sub(1), cx)),
            )
            .on_action(cx.listener(|this, _: &Down, _, cx| this.move_to(this.cursor + 1, cx)))
            .on_action(cx.listener(move |this, _: &PageUp, _, cx| {
                this.move_to(this.cursor.saturating_sub(page), cx)
            }))
            .on_action(cx.listener(move |this, _: &PageDown, _, cx| {
                this.move_to(this.cursor.saturating_add(page), cx)
            }))
            .on_action(cx.listener(|this, _: &Pick, _, cx| this.pick(this.cursor, cx)))
            .on_action(cx.listener(|this, _: &SetDefault, _, cx| this.act_on(this.cursor, cx)))
            .on_action(cx.listener(|_, _: &Back, _, cx| cx.emit(PickerEvent::Closed)))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(PickerEvent::Closed)))
            .child(field)
            .when(!self.note.is_empty(), |d| d.child(note))
            .when(self.shown.is_empty(), |d| d.child(none))
            .child(
                div()
                    .relative()
                    .mt(px(4.))
                    .when(self.shown.len() > page, |d| d.pr(px(GUTTER)))
                    .child(rows)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(gpui_component::scroll::Scrollbar::vertical(&self.scroll)),
                    ),
            )
            .children(self.unused.map(|unused| {
                footer()
                    .child(div().t12().text_color(p.text_2).child(match unused {
                        0 => String::new(),
                        1 => "1 account is not in use".into(),
                        n => format!(
                            "{} are not in use",
                            crate::format::counted(n as u64, "account")
                        ),
                    }))
                    .child(
                        button("choose-accounts", "Choose accounts", Look::Ghost, cx)
                            .debug_selector(|| "choose accounts".into())
                            .child(keycap("Ctrl+,", cx))
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(PickerEvent::ChooseAccounts)),
                            ),
                    )
            }))
            .children(self.defaults.as_ref().map(|bar| {
                footer()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .cut()
                            .t12()
                            .text_color(if bar.reset { p.text_2 } else { p.text_3 })
                            .child(bar.label.clone()),
                    )
                    .map(|d| {
                        if bar.reset {
                            d.child(
                                button("reset-default", "Reset", Look::Ghost, cx)
                                    .debug_selector(|| "reset default".into())
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(PickerEvent::ResetDefault)
                                    })),
                            )
                        } else {
                            d.child(
                                div()
                                    .flex_none()
                                    .h(px(HEIGHT))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .t12()
                                    .text_color(p.text_3)
                                    .child(keycap("Ctrl+Enter", cx))
                                    .child("sets default"),
                            )
                        }
                    })
            }))
    }
}
