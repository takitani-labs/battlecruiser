//! GPUI draws a view again with whatever changes inside it, and everything is inside the shell. So its bars, which are
//! dear and seldom change, are views of their own. They stay as they are until the shell notifies or the window refreshes,
//! so whatever changes what they show has to notify the shell.

use super::Shell;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, Entity, IntoElement,
    ParentElement as _, Render, StyleRefinement, Styled as _, Subscription, WeakEntity, Window,
    div, px,
};

type Draw = fn(&Shell, &Window, &Context<Shell>) -> Option<Div>;

/// None of them has a text field. A field notifies whenever it is drawn, so what is around one is never kept.
pub struct Bars {
    pub strip: Entity<Kept>,
    pub header: Entity<Kept>,
    pub tabs: Entity<Kept>,
    pub heading: Entity<Kept>,
    pub footer: Entity<Kept>,
}

impl Bars {
    pub fn new(cx: &mut Context<Shell>) -> Self {
        Self {
            strip: Kept::new(Shell::thread_tabs, cx),
            header: Kept::new(|s, _, cx| s.header(cx), cx),
            tabs: Kept::new(Shell::tab_row, cx),
            heading: Kept::new(|s, _, cx| Some(s.heading(cx)), cx),
            footer: Kept::new(|s, _, cx| Some(s.footer(cx)), cx),
        }
    }
}

pub struct Kept {
    shell: WeakEntity<Shell>,
    draw: Draw,
    _told: Subscription,
}

impl Kept {
    fn new(draw: Draw, cx: &mut Context<Shell>) -> Entity<Self> {
        let shell = cx.entity();
        cx.new(|cx| Self {
            shell: shell.downgrade(),
            draw,
            _told: cx.observe(&shell, |_, _, cx| cx.notify()),
        })
    }
}

impl Render for Kept {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draw = self.draw;
        let drawn = self.shell.update(cx, |shell, cx| draw(shell, window, cx));
        let column = div().size_full().flex().flex_col();
        column.children(drawn.ok().flatten())
    }
}

/// As wide as the column it stands in.
pub fn kept(bar: &Entity<Kept>, height: f32, cx: &App) -> AnyElement {
    let size = StyleRefinement::default()
        .flex_none()
        .w_full()
        .h(px(height));
    let view = AnyView::from(bar.clone());
    if keeps(cx) {
        return view.cached(size).into_any_element();
    }
    let mut fresh = div().child(view);
    *fresh.style() = size;
    fresh.into_any_element()
}

#[cfg(not(test))]
fn keeps(_: &App) -> bool {
    true
}

/// GPUI has no debug bounds for what it keeps, so only a test that is about this keeps anything.
#[cfg(test)]
fn keeps(cx: &App) -> bool {
    cx.has_global::<super::tests::Keep>()
}
