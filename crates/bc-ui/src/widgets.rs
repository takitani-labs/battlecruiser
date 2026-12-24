//! What the sidebar, the open thread and the dialogs are made of.

use crate::keys::context;
pub use crate::theme::Type;
use crate::theme::{CARD, CONTROL, GUTTER, Themed as _};
use gpui::{
    Anchor, App, BoxShadow, Context, Div, ElementId, Entity, Focusable as _, Global, Hsla,
    InteractiveElement, IntoElement, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Svg, Task, WeakEntity, Window, anchored, deferred, div,
    point, prelude::FluentBuilder as _, px, svg,
};
use gpui_component::WindowExt as _;
use gpui_component::input::{Copy, Cut, Input, InputState, Paste, SelectAll};
use gpui_component::native_menu::NativeMenu;
use std::time::Duration;

/// What a frame of our own surrounds. The menu that an `Input` brings along reads the whole clipboard to see whether there
/// is anything to paste, and waits for the program that holds it.
pub fn input(state: &Entity<InputState>, disabled: bool, cx: &App) -> Input {
    let none = state.read(cx).selected_range().is_empty();
    let (focus, field) = (state.focus_handle(cx), state.downgrade());
    let menu = move |menu: NativeMenu, window: &mut Window, cx: &mut App| {
        // The menu acts on what has the focus here, and then takes it. The click would move it back to the field.
        focus.focus(window, cx);
        window.prevent_default();
        cx.set_global(UnderMenu(field.clone()));
        menu.menu_with_disabled("Cut", none || disabled, Box::new(Cut))
            .menu_with_disabled("Copy", none, Box::new(Copy))
            .menu_with_disabled("Paste", disabled, Box::new(Paste))
            .separator()
            .menu("Select all", Box::new(SelectAll))
    };
    Input::new(state)
        .appearance(false)
        .p_0()
        .disabled(disabled)
        .context_menu(menu)
}

struct UnderMenu(WeakEntity<InputState>);
impl Global for UnderMenu {}

/// The library knows the field that has the focus only once it was drawn with it. A menu gives the focus back and acts at
/// once.
pub(crate) fn focused_field(window: &mut Window, cx: &mut App) -> Option<Entity<InputState>> {
    window.focused_input(cx).or_else(|| {
        let field = cx.try_global::<UnderMenu>()?.0.upgrade()?;
        field.focus_handle(cx).is_focused(window).then_some(field)
    })
}

pub fn icon(path: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(path)
        .size(px(size))
        .flex_none()
        .text_color(color)
}

pub fn keycap(label: &'static str, cx: &App) -> Div {
    let p = cx.palette();
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .h(px(20.))
        .min_w(px(20.))
        .px(px(4.))
        .rounded(px(4.))
        .border_1()
        .border_color(p.line)
        .bg(p.well)
        .text_color(p.text_2)
        .t12()
        .whitespace_nowrap()
        .child(label)
}

pub fn avatar(name: &str, size: f32, cx: &App) -> Div {
    let (ink, bg) = cx.palette().project(name);
    let mut initials: String = name
        .split(['-', '_', ' ', '/'])
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .take(2)
        .collect();
    if initials.chars().count() == 1 {
        initials.extend(
            name.chars()
                .filter(|c| c.is_alphanumeric())
                .skip(1)
                .take(1)
                .map(|c| c.to_ascii_uppercase()),
        );
    }
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size * 0.28))
        .bg(bg)
        .text_color(ink)
        .bold()
        .text_size(px(size * 0.45))
        .line_height(px(size))
        .overflow_hidden()
        .child(initials)
}

pub fn list_row(id: impl Into<ElementId>, height: f32, selected: bool, cx: &App) -> Stateful<Div> {
    let p = cx.palette();
    let hover = p.raised_hover;
    div()
        .id(id)
        .relative()
        .h(px(height))
        .w_full()
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(CONTROL))
        .t13()
        .when(selected, |d| d.bg(p.selected))
        .when(!selected, |d| d.hover(move |s| s.bg(hover)))
}

/// Makes a control reachable by Tab, with a ring that shows for keyboard users only and moves nothing.
pub trait Focusable: InteractiveElement + StatefulInteractiveElement + Sized {
    fn focus_stop(self, cx: &App) -> Self {
        self.focus_frame(cx.palette().focus, 2.)
    }

    /// The frame lies inside the control. A shadow around it would also fill a control that has no ground.
    fn focus_frame(self, color: gpui::Hsla, width: f32) -> Self {
        let frame = BoxShadow {
            color,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(width),
            inset: true,
        };
        self.key_context(context::BUTTON)
            .focusable()
            .tab_stop(true)
            // A click leaves the focus where it was.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .focus_visible(|style| style.shadow(vec![frame]))
    }
}

impl<T: InteractiveElement + StatefulInteractiveElement> Focusable for T {}

pub fn focus_ring(cx: &App) -> BoxShadow {
    BoxShadow {
        color: cx.palette().focus,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// One per surface.
    Primary,
    Secondary,
    Ghost,
    /// Does nothing. Write the reason beside it.
    Off,
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: Look,
    cx: &App,
) -> Stateful<Div> {
    action(id, look, cx).child(label.into())
}

pub fn action(id: impl Into<ElementId>, look: Look, cx: &App) -> Stateful<Div> {
    let p = cx.palette();
    let hover = p.text.opacity(0.08);
    let control = div()
        .id(id)
        .h(px(32.))
        .px(px(12.))
        .gap(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(CONTROL))
        .t13()
        .medium()
        .whitespace_nowrap();
    match look {
        Look::Primary => control
            .bg(p.primary)
            .text_color(p.on_primary)
            .hover(|s| s.underline())
            .focus_frame(p.on_primary, 2.),
        Look::Secondary => control
            .border_1()
            .border_color(p.line_strong)
            .text_color(p.text)
            .hover(move |s| s.bg(hover))
            .focus_stop(cx),
        Look::Ghost => control
            .text_color(p.text_2)
            .hover(move |s| s.bg(hover))
            .focus_stop(cx),
        Look::Off => control.bg(p.panel_hover).text_color(p.text_3),
    }
}

/// Shows a choice and opens the list to change it.
pub fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    strong: bool,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.palette();
    let hover = p.line;
    div()
        .id(id)
        .h(px(28.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(CONTROL))
        .bg(p.panel_hover)
        .t13()
        .text_color(if strong { p.text } else { p.text_2 })
        .when(strong, Type::medium)
        .hover(move |s| s.bg(hover))
        .focus_stop(cx)
        .child(div().cut().child(label.into()))
        .child(icon("icons/chevron-down.svg", 14., p.text_2))
}

/// Marks the chosen row of a list at its left edge.
pub fn bar(height: f32, cx: &App) -> Div {
    div()
        .absolute()
        .left_0()
        .top(px(6.))
        .w(px(3.))
        .rounded(px(2.))
        .h(px(height))
        .bg(cx.palette().focus)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Question,
    Approval,
    Error,
    Limit,
}

pub fn notice(kind: Notice, body: impl IntoElement, cx: &App) -> Div {
    let p = cx.palette();
    let (path, color) = match kind {
        Notice::Question => ("bc/question.svg", p.ask),
        Notice::Approval => ("bc/approval.svg", p.ask),
        Notice::Error => ("icons/circle-x.svg", p.fault),
        Notice::Limit => ("icons/pause.svg", p.ask),
    };
    div()
        .w_full()
        .flex()
        .gap(px(8.))
        .p(px(16.))
        .t14()
        .when(matches!(kind, Notice::Error | Notice::Limit), |d| {
            d.bg(p.well)
                .rounded(px(CARD))
                .border_1()
                .border_color(p.line)
        })
        .child(icon(path, 20., color))
        .child(div().flex_1().min_w_0().child(body))
}

fn surface(cx: &App) -> Div {
    let p = cx.palette();
    div()
        .rounded(px(CARD))
        .border_1()
        .border_color(p.line)
        .bg(p.raised)
}

/// The surface of a popover, placed so that `corner` lies where the element is, and moved to stay in the window.
/// gpui-component's own popover casts a shadow and cannot open by a key.
pub fn popover(corner: Anchor, content: impl IntoElement, cx: &App) -> impl IntoElement {
    let surface = surface(cx).occlude().p(px(4.)).child(content);
    let place = anchored().anchor(corner).snap_to_window_with_margin(px(8.));
    deferred(place.child(surface)).with_priority(1)
}

/// The surface of a dialog over the whole window. The caller traps focus and closes it on Escape.
pub fn dialog(width: f32, content: impl IntoElement, cx: &App) -> impl IntoElement {
    let p = cx.palette();
    let surface = surface(cx).w(px(width)).max_w_full().child(content);
    let scrim = div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .justify_center()
        .items_center()
        .px(px(GUTTER))
        .bg(p.scrim)
        .child(surface);
    deferred(scrim).with_priority(2)
}

/// Repaints its view at a fixed interval, for text that counts time. Off unless something counts.
#[derive(Default)]
pub struct Clock(Option<(Duration, Task<()>)>);

impl Clock {
    pub fn set<V: 'static>(&mut self, every: Option<Duration>, cx: &mut Context<V>) {
        if self.0.as_ref().map(|(now, _)| *now) == every {
            return;
        }
        self.0 = every.map(|every| {
            let ticks = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(every).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            });
            (every, ticks)
        });
    }
}

pub(crate) fn reveal_caret(field: Option<Entity<InputState>>, window: &Window, cx: &mut App) {
    if let Some(field) = field {
        // The input can scroll to its caret only after laying out the new text.
        window.defer(cx, move |window, cx| {
            if window.is_window_active() && field.focus_handle(cx).is_focused(window) {
                field.update(cx, |input, cx| {
                    input.set_cursor_position(input.cursor_position(), window, cx)
                });
            }
        });
    }
}
