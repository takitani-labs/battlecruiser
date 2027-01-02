//! What the sidebar, the open thread and the dialogs are made of.

use crate::keys::{self, context, in_part};
use crate::marks::Mark;
use crate::names::initials;
use crate::store::Unplugged;
pub use crate::theme::Type;
use crate::theme::{CARD, CONTROL, GUTTER, HEIGHT, LOW, SMALL, Themed as _};
use gpui::{
    Anchor, AnyElement, AnyView, App, AppContext as _, AvailableSpace, Bounds, BoxShadow, Context,
    Deferred, Div, ElementId, EmptyView, Entity, FocusHandle, Focusable as _, Global, Hsla, Img,
    InteractiveElement, IntoElement, ParentElement as _, Pixels, Point, RenderOnce, ScrollStrategy,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Svg, Task, Transformation,
    UniformListScrollHandle, WeakEntity, Window, anchored, canvas, deferred, div, img, percentage,
    point, prelude::FluentBuilder as _, px, size, svg,
};
use gpui_component::WindowExt as _;
use gpui_component::input::{Copy, Cut, Input, InputState, Paste, SelectAll};
use gpui_component::native_menu::NativeMenu;
use std::time::{Duration, Instant};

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

/// The menu acts on what has the focus here. The click would take it away again.
pub fn open_menu(
    menu: NativeMenu,
    focus: &FocusHandle,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    focus.focus(window, cx);
    window.prevent_default();
    window.defer(cx, move |window, cx| menu.show(at, window, cx));
}

/// For a button that opens a menu or a dialog. GPUI shows a tooltip that was due before the press over it.
pub fn unless_covered(
    tooltip: impl Fn(&mut Window, &mut App) -> AnyView,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let tooltip = unless_menu(tooltip);
    move |window, cx| {
        if in_part(window, context::COVERED) {
            cx.new(|_| EmptyView).into()
        } else {
            tooltip(window, cx)
        }
    }
}

/// For something in a dialog, which only a menu can cover.
pub fn unless_menu(
    tooltip: impl Fn(&mut Window, &mut App) -> AnyView,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| {
        if in_part(window, "PopupMenu") {
            cx.new(|_| EmptyView).into()
        } else {
            tooltip(window, cx)
        }
    }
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

/// The logo, which has colours of its own.
pub fn ship(size: f32) -> Img {
    img("bc/icon.png").size(px(size)).flex_none()
}

/// The logo for places where the other one is too fine to read.
pub fn small_ship(size: f32) -> Img {
    img("bc/icon-small.png").size(px(size)).flex_none()
}

/// An icon whose upper right corner can have a dot: what it stands for is on. The dot takes no room.
pub fn dotted(icon: Svg, on: bool, cx: &App) -> Div {
    let dot = div()
        .debug_selector(|| "dot".into())
        .absolute()
        .top(px(-1.))
        .right(px(-3.))
        .size(px(6.))
        .rounded_full()
        .bg(Mark::Done.color(cx.palette()));
    let place = div().relative().flex_none();
    place.child(icon).when(on, |d| d.child(dot))
}

pub fn keycap(label: &'static str, cx: &App) -> Div {
    keycap_exact(keys::called(label), cx)
}

pub fn keycap_exact(label: impl Into<SharedString>, cx: &App) -> Div {
    let p = cx.palette();
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .h(px(20.))
        .min_w(px(20.))
        .px(px(4.))
        .rounded(px(SMALL))
        .border_1()
        .border_color(p.line)
        .bg(p.well)
        .text_color(p.text_2)
        .t12()
        .whitespace_nowrap()
        .child(label.into())
}

/// A key cap in a main button, drawn in the button's own ink. Quiet while the key does nothing.
pub fn keycap_on_primary(label: &'static str, works: bool, cx: &App) -> Div {
    let p = cx.palette();
    let (ground, ink, edge) = if works {
        (p.primary, p.on_primary, p.on_primary.opacity(0.5))
    } else {
        (p.primary_press, p.on_primary_2, p.primary_press)
    };
    keycap(label, cx)
        .bg(ground)
        .text_color(ink)
        .border_color(edge)
}

/// The tile of a project. `tint` comes from `Store::tint`.
pub fn avatar(name: &str, tint: usize, size: f32, cx: &App) -> Div {
    let (ink, ground) = cx.palette().project(tint);
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px((size * 0.25).max(SMALL)))
        .bg(ground)
        .text_color(ink)
        .bold()
        .text_size(px((size * 0.45).max(11.)))
        .line_height(px(size))
        .child(initials(name))
}

/// An icon that stands where another row has a tile, and is as wide.
pub fn row_icon(path: &'static str, cx: &App) -> Div {
    row_icon_colored(path, cx.palette().text_3)
}

pub fn row_icon_colored(path: &'static str, color: Hsla) -> Div {
    div()
        .w(px(20.))
        .flex_none()
        .flex()
        .justify_center()
        .child(icon(path, 16., color))
}

/// The height of a row in a list that opens over the window.
pub const ROW: f32 = HEIGHT;

/// One that cannot be picked does not answer the pointer.
pub fn list_row(id: impl Into<ElementId>, selected: bool, off: bool, cx: &App) -> Stateful<Div> {
    let p = cx.palette();
    let hover = p.fill;
    div()
        .id(id)
        .relative()
        .h(px(ROW))
        .w_full()
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(CONTROL))
        .t13()
        .when(selected, |d| d.bg(p.selected))
        .when(!selected && !off, |d| d.hover(move |s| s.bg(hover)))
}

/// Where a key takes the cursor of a list.
#[derive(Clone, Copy)]
pub enum Move {
    First,
    Last,
    Up,
    Down,
    PageUp,
    PageDown,
}

impl Move {
    /// From the row `at` of so many that are `height` high. The one it leads to comes into sight.
    pub fn go(self, at: usize, rows: usize, height: f32, list: &UniformListScrollHandle) -> usize {
        let last = rows.saturating_sub(1);
        let seen = list.0.borrow().base_handle.bounds().size.height;
        let page = ((seen / px(height)) as usize).max(1);
        let row = match self {
            Self::First => 0,
            Self::Last => last,
            Self::Up => at.saturating_sub(1),
            Self::Down => at.saturating_add(1).min(last),
            Self::PageUp => at.saturating_sub(page),
            Self::PageDown => at.saturating_add(page).min(last),
        };
        list.scroll_to_item(row, ScrollStrategy::Nearest);
        row
    }
}

/// Makes a control reachable by Tab, with a ring that shows for keyboard users only and moves nothing.
pub trait Focusable: InteractiveElement + StatefulInteractiveElement + Sized {
    fn focus_stop(self, cx: &App) -> Self {
        self.focus_frame(vec![ring(cx.palette().focus, 2., true)])
    }

    /// The frame lies inside the control. A shadow around it would also fill a control that has no ground.
    fn focus_frame(self, frame: Vec<BoxShadow>) -> Self {
        self.key_context(context::BUTTON)
            .focusable()
            .tab_stop(true)
            // A click leaves the focus where it was.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .focus_visible(|style| style.shadow(frame))
    }
}

impl<T: InteractiveElement + StatefulInteractiveElement> Focusable for T {}

/// A line around a box that takes no room.
pub fn ring(color: Hsla, width: f32, inset: bool) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(width),
        inset,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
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
    let (hover, press) = (p.fill, p.fill_hover);
    let control = div()
        .id(id)
        .h(px(HEIGHT))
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
        Look::Primary => {
            let (hover, press) = (p.primary_hover, p.primary_press);
            control
                .bg(p.primary)
                .text_color(p.on_primary)
                .hover(move |s| s.bg(hover))
                .active(move |s| s.bg(press))
                // White alone is not seen on a white ground.
                .focus_frame(vec![
                    ring(p.on_primary, 3., true),
                    ring(p.primary, 1., true),
                ])
        }
        Look::Secondary => control
            .border_1()
            .border_color(p.edge)
            .text_color(p.text)
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(press))
            .focus_stop(cx),
        Look::Ghost => control
            .text_color(p.text_2)
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(press))
            .focus_stop(cx),
        Look::Off => control.bg(p.fill).text_color(p.text_3),
    }
}

/// Shows a choice and opens the list to change it.
pub fn chip(
    id: impl Into<ElementId>,
    sign: Option<&'static str>,
    label: impl Into<SharedString>,
    strong: bool,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.palette();
    pill(id, strong, cx)
        .children(sign.map(|path| icon(path, 14., p.agent(path).unwrap_or(p.text_2))))
        .child(div().cut().child(label.into()))
        .child(icon("icons/chevron-down.svg", 14., p.text_2))
}

/// The ground of a choice, for one that has no list.
pub fn pill(id: impl Into<ElementId>, strong: bool, cx: &App) -> Stateful<Div> {
    let p = cx.palette();
    let hover = p.fill_hover;
    div()
        .id(id)
        .h(px(LOW))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(CONTROL))
        .bg(p.fill)
        .t13()
        .text_color(if strong { p.text } else { p.text_2 })
        .when(strong, Type::medium)
        .hover(move |s| s.bg(hover))
        .focus_stop(cx)
}

/// Takes what the others in its row leave. `make` draws controls that are `LOW`: whole at step 0, and with less at every
/// other one. The first that has room is shown, or else the `last`. `told` hears with every frame which one it is.
pub fn fitted(
    last: u8,
    told: impl Fn(u8, &mut App) + 'static,
    make: impl Fn(u8, &mut App) -> Div + 'static,
) -> Div {
    let place = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let free = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
        let mut fits = |step: &u8| {
            let mut row = make(*step, cx).into_any_element();
            row.layout_as_root(free, window, cx).width <= bounds.size.width
        };
        let step = (0..last).find(&mut fits).unwrap_or(last);
        told(step, cx);
        let mut row = make(step, cx).size_full().into_any_element();
        row.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
        row
    };
    let paint = |_, mut row: AnyElement, window: &mut Window, cx: &mut App| row.paint(window, cx);
    div()
        .flex_grow_1()
        .flex_basis(px(0.))
        .h(px(LOW))
        .child(canvas(place, paint).size_full())
}

/// What needs the person or went wrong: its sign, and beside it all there is to say.
pub fn notice(mark: Mark, body: impl IntoElement, cx: &App) -> Div {
    let path = match mark {
        Mark::Question => "bc/question.svg",
        Mark::Approval => "bc/approval.svg",
        Mark::Limit => "icons/pause.svg",
        _ => "bc/cross.svg",
    };
    div()
        .w_full()
        .flex()
        .gap(px(12.))
        .px(px(16.))
        .py(px(12.))
        .t14()
        .child(icon(path, 20., mark.color(cx.palette())))
        .child(div().flex_1().min_w_0().flex().flex_col().child(body))
}

/// A field for text. `Input` itself brings no frame.
pub fn field(focused: bool, cx: &App) -> Div {
    let p = cx.palette();
    div()
        .rounded(px(CONTROL))
        .border_1()
        .border_color(if focused { p.focus } else { p.line })
        .when(focused, |d| d.shadow(vec![ring(p.focus, 1., false)]))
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

/// The surface of what shows for as long as the pointer or the keyboard is on something. It takes no click.
pub fn floating(at: Point<Pixels>, content: impl IntoElement, cx: &App) -> Deferred {
    let surface = surface(cx).p(px(4.)).child(content);
    deferred(anchored().position(at).child(surface)).with_priority(1)
}

/// The surface of a dialog over the whole window. The caller traps focus and closes it on Escape. One whose height changes
/// while somebody types has a fixed `top`, or its field would move.
pub fn dialog(
    width: f32,
    top: Option<Pixels>,
    content: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let p = cx.palette();
    let surface = surface(cx).w(px(width)).max_w_full().child(content);
    let scrim = div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .justify_center()
        .map(|d| match top {
            Some(top) => d.items_start().pt(top),
            None => d.items_center(),
        })
        .px(px(GUTTER))
        .bg(p.scrim)
        .child(surface);
    deferred(scrim).with_priority(2)
}

/// When the first clock began. Those that count whole seconds tick together from then on, and share a frame.
struct Start(Instant);
impl Global for Start {}

/// Repaints its view at a fixed interval, for text that counts time. Off unless something counts.
#[derive(Default)]
pub struct Clock(Option<(Duration, Task<()>)>);

impl Clock {
    pub fn runs(&self) -> bool {
        self.0.is_some()
    }

    pub fn set<V: 'static>(&mut self, every: Option<Duration>, cx: &mut Context<V>) {
        self.set_from(every, None, cx);
    }

    pub fn seconds_since<V: 'static>(&mut self, start: Instant, cx: &mut Context<V>) {
        self.set_from(Some(Duration::from_secs(1)), Some(start), cx);
    }

    fn set_from<V: 'static>(
        &mut self,
        every: Option<Duration>,
        start: Option<Instant>,
        cx: &mut Context<V>,
    ) {
        if self.0.as_ref().map(|(now, _)| *now) == every {
            return;
        }
        self.0 = every.map(|every| {
            let now = cx.background_executor().now();
            if !cx.has_global::<Start>() {
                cx.set_global(Start(now));
            }
            let start = start.unwrap_or_else(|| cx.global::<Start>().0);
            let ticks = cx.spawn(async move |this, cx| {
                loop {
                    let past = cx.background_executor().now().duration_since(start);
                    let early = match every.subsec_nanos() {
                        0 => past.subsec_nanos(),
                        _ => 0,
                    };
                    let wait = every.saturating_sub(Duration::from_nanos(early.into()));
                    cx.background_executor().timer(wait).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            });
            (every, ticks)
        });
    }
}

const STEP: Duration = Duration::from_millis(80);
const STEPS: u128 = 12;

/// Turns while the window waits for the daemon. It goes in steps, because a smooth one would paint every frame of the
/// screen. Out of sight, or without a daemon, its clock ends.
#[derive(IntoElement)]
pub struct Spinner;

struct Turning {
    since: Instant,
    _clock: Clock,
}

impl RenderOnce for Spinner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = cx.background_executor().now();
        let cut = cx.try_global::<Unplugged>().is_some_and(|cut| cut.0);
        let turning = (!cut).then(|| {
            window.use_keyed_state("spinner", cx, |_, cx| {
                let mut clock = Clock::default();
                clock.set(Some(STEP), cx);
                Turning {
                    since: now,
                    _clock: clock,
                }
            })
        });
        let past = turning.map_or(Duration::ZERO, |t| now.duration_since(t.read(cx).since));
        let step = past.as_millis() / STEP.as_millis() % STEPS;
        icon("icons/loader-circle.svg", 16., cx.palette().text_2)
            .debug_selector(|| "spinner".into())
            .with_transformation(Transformation::rotate(percentage(
                step as f32 / STEPS as f32,
            )))
    }
}

/// What the window waits for, beside a spinner.
pub fn waiting(text: impl Into<SharedString>) -> Div {
    let text = div().min_w_0().child(text.into());
    let line = div().flex().items_center().gap(px(8.));
    line.child(Spinner).child(text)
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Render, TestAppContext};

    struct Page {
        waits: bool,
        draws: usize,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.draws += 1;
            div().when(self.waits, |d| d.child(waiting("A while")))
        }
    }

    #[gpui::test]
    fn a_spinner_paints_in_steps_and_only_while_it_shows(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::apply(gpui_component::ThemeMode::Dark, cx);
        });
        let (page, cx) = cx.add_window_view(|_, _| Page {
            waits: true,
            draws: 0,
        });
        let second = |cx: &mut gpui::VisualTestContext| {
            let before = page.read_with(cx, |page, _| page.draws);
            for _ in 0..100 {
                cx.executor().advance_clock(Duration::from_millis(10));
                cx.run_until_parked();
            }
            page.read_with(cx, |page, _| page.draws) - before
        };
        cx.run_until_parked();
        assert_eq!(second(cx), 12);
        cx.update(|_, cx| cx.set_global(Unplugged(true)));
        second(cx);
        assert!(cx.debug_bounds("spinner").is_some());
        assert_eq!(second(cx), 0);
        cx.update(|_, cx| cx.set_global(Unplugged(false)));
        page.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(second(cx), 12);
        page.update(cx, |page, cx| {
            page.waits = false;
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("spinner").is_none());
        assert_eq!(second(cx), 0);
    }
}
