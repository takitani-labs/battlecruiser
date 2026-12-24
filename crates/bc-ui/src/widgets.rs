//! What the sidebar, the open thread and the dialogs are made of.

use crate::keys::context;
use crate::marks::{Mark, flag, mark};
use crate::theme::{MONO_FONT, Themed as _};
use bc_proto::AccountId;
use gpui::{
    Anchor, AnyElement, App, BoxShadow, Context, Div, ElementId, Entity, Focusable as _,
    FontWeight, Global, InteractiveElement, IntoElement, ParentElement as _, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Task, WeakEntity, Window, anchored, deferred,
    div, point, prelude::FluentBuilder as _, px, svg,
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

/// The type scale: size and line height always go together.
pub trait Type: Styled + Sized {
    fn t12(self) -> Self {
        self.text_size(px(12.)).line_height(px(18.))
    }
    fn t13(self) -> Self {
        self.text_size(px(13.)).line_height(px(20.))
    }
    fn t14(self) -> Self {
        self.text_size(px(14.)).line_height(px(21.))
    }
    fn t16(self) -> Self {
        self.text_size(px(16.)).line_height(px(24.)).bold()
    }
    fn mono(self) -> Self {
        self.font_family(MONO_FONT)
            .text_size(px(12.))
            .line_height(px(18.))
    }
    /// The only weight above regular: the font has no other.
    fn bold(self) -> Self {
        self.font_weight(FontWeight::BOLD)
    }
    /// One line that ends in an ellipsis when there is no room.
    fn cut(self) -> Self {
        self.min_w_0().truncate()
    }
}

impl<T: Styled> Type for T {}

/// Makes a control reachable by Tab, with a ring that shows for keyboard users only and moves nothing.
pub trait Focusable: InteractiveElement + StatefulInteractiveElement + Sized {
    fn focus_stop(self, cx: &App) -> Self {
        self.focus_frame(cx.palette().text, 2.)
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
        color: cx.palette().text,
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
    /// Filled with the account's colour: only the button that sends.
    Account(AccountId),
    /// Does nothing. Write the reason beside it.
    Off,
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: Look,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.palette();
    let filled = |d: Stateful<Div>, ground, ink| {
        d.bg(ground)
            .border_color(ground)
            .text_color(ink)
            .bold()
            .hover(|s| s.opacity(0.92))
            .active(|s| s.opacity(0.84))
    };
    let hover = p.text.opacity(0.08);
    div()
        .id(id)
        .h(px(28.))
        .px(px(13.))
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(2.))
        .border_1()
        .t13()
        .map(|d| match look {
            Look::Primary => filled(d, p.text, p.display),
            Look::Account(account) => {
                let tone = p.tone(account);
                filled(d, tone.solid, tone.ink)
            }
            Look::Secondary => d
                .border_color(p.line_strong)
                .text_color(p.text)
                .hover(move |s| s.bg(hover)),
            Look::Ghost => d
                .border_color(gpui::transparent_black())
                .text_color(p.text_2)
                .hover(move |s| s.bg(hover)),
            Look::Off => d
                .bg(p.panel_press)
                .border_color(p.panel_press)
                .text_color(p.text_3),
        })
        .map(|d| match look {
            Look::Off => d,
            Look::Primary => d.focus_frame(p.display, 3.),
            Look::Account(account) => d.focus_frame(p.tone(account).ink, 3.),
            Look::Secondary | Look::Ghost => d.focus_stop(cx),
        })
        .child(label.into())
}

/// Shows a choice and opens the list to change it.
pub fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    strong: bool,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.palette();
    let hover = p.panel_hover;
    div()
        .id(id)
        .h(px(28.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .rounded(px(2.))
        .t13()
        .text_color(if strong { p.text } else { p.text_2 })
        .when(strong, Type::bold)
        .hover(move |s| s.bg(hover))
        .focus_stop(cx)
        .child(div().cut().child(label.into()))
        .child(
            svg()
                .path("bc/chev-down.svg")
                // It gives way before the words do.
                .min_w_0()
                .flex_shrink(1000.)
                .size(px(12.))
                .text_color(p.text_3),
        )
}

/// The left edge of the person's messages and of the composer: the flag of the account, then its tint.
pub fn hoist(account: AccountId, cx: &App) -> Div {
    div()
        .w(px(32.))
        .flex_none()
        .bg(cx.palette().tone(account).tint)
        .child(flag(account, px(32.), cx))
}

/// Marks the chosen row of a list at its left edge.
pub fn bar(height: f32, cx: &App) -> Div {
    div()
        .absolute()
        .left_0()
        .top(px(6.))
        .w(px(2.))
        .h(px(height))
        .bg(cx.palette().text)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Question,
    Approval,
    Error,
    Limit,
}

/// A block that needs to be noticed: a 32 px signal at its corner, the text from x 44.
pub fn notice(kind: Notice, body: impl IntoElement, cx: &App) -> Div {
    let p = cx.palette();
    let letter = |text: &'static str| {
        div()
            .t16()
            .text_color(p.ask_ink)
            .child(text)
            .into_any_element()
    };
    let (cell, cell_ground, ground): (AnyElement, _, _) = match kind {
        Notice::Question => (letter("?"), p.ask, p.ask_ground),
        Notice::Approval => (letter("!"), p.ask, p.ask_ground),
        Notice::Error => {
            let cross = mark(Mark::Cross, p.display).into_any_element();
            (cross, p.fault, p.fault_ground)
        }
        Notice::Limit => {
            let bars = mark(Mark::Bars, p.display).into_any_element();
            (bars, p.text_2, p.panel)
        }
    };
    let cell = div()
        .size(px(32.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .bg(cell_ground)
        .child(cell);
    let body = div()
        .flex_1()
        .min_w_0()
        .px(px(12.))
        .pt(px(5.))
        .pb(px(10.))
        .t14()
        .child(body);
    div().w_full().flex().bg(ground).child(cell).child(body)
}

/// The surface of a popover, placed so that `corner` lies where the element is, and moved to stay in the window.
/// gpui-component's own popover casts a shadow and cannot open by a key.
pub fn popover(corner: Anchor, content: impl IntoElement, cx: &App) -> impl IntoElement {
    let p = cx.palette();
    let surface = div()
        .occlude()
        .rounded(px(4.))
        .border_1()
        .border_color(p.line_strong)
        .bg(p.raised)
        .p(px(3.))
        .child(content);
    let place = anchored().anchor(corner).snap_to_window_with_margin(px(8.));
    deferred(place.child(surface)).with_priority(1)
}

/// The surface of a dialog over the whole window. The caller traps focus and closes it on Escape.
pub fn dialog(width: f32, content: impl IntoElement, cx: &App) -> impl IntoElement {
    let p = cx.palette();
    let surface = div()
        .mt(px(96.))
        .w(px(width))
        .max_w_full()
        .rounded(px(4.))
        .border_1()
        .border_color(p.line_strong)
        .bg(p.raised)
        .child(content);
    let scrim = div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .justify_center()
        .items_start()
        .px(px(16.))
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
