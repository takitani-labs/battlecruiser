//! What a tab lists of the thread, below the field that filters it.

use crate::format::count;
use crate::theme::{HEIGHT, Themed as _};
use crate::widgets::{Type as _, field, icon, input, waiting};
use gpui::{
    AnyView, App, Div, Entity, Focusable as _, InteractiveElement as _, ParentElement as _,
    SharedString, StyleRefinement, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::InputState;

#[derive(Clone, PartialEq)]
pub enum There {
    Loading,
    Failed(String),
    Nothing,
    Some,
}

pub struct Listed<'a> {
    pub there: &'a There,
    /// The list is still loading.
    pub waits: bool,
    /// The sentence for a thread that has nothing of it.
    pub nothing: &'static str,
    /// What does not match when the filter leaves nothing.
    pub no_one: &'static str,
    pub filter: &'a Entity<InputState>,
    /// How many the filter leaves of how many.
    pub count: (usize, usize),
    pub list: AnyView,
}

impl Listed<'_> {
    /// The list with its field, or why there is none.
    pub fn draw(self, window: &Window, cx: &App) -> Div {
        let p = cx.palette();
        let place = |name: SharedString| {
            div()
                .debug_selector(move || name.to_string())
                .px(px(20.))
                .pt(px(16.))
                .t13()
                .text_color(p.text_2)
        };
        let words = |text: SharedString| place(text.clone()).child(text);
        let page = div().flex_1().min_h_0().flex().flex_col();
        match self.there {
            There::Loading if self.waits => return page,
            There::Loading => {
                let text = "Loading the conversation";
                return page.child(place(text.into()).child(waiting(text)));
            }
            There::Failed(why) => return page.child(words(why.clone().into())),
            There::Nothing => return page.child(words(self.nothing.into())),
            There::Some => {}
        }
        let query = self.filter.read(cx).value();
        let (shown, all) = self.count;
        let filter = field(self.filter.focus_handle(cx).is_focused(window), cx)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(HEIGHT))
            .px(px(8.))
            .bg(p.display)
            .child(icon("icons/search.svg", 16., p.text_3))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(input(self.filter, false, cx).t13()),
            )
            .when(!query.is_empty(), |d| {
                let of = format!("{} of {}", count(shown as u64), count(all as u64));
                d.child(
                    div()
                        .flex_none()
                        .t12()
                        .figures()
                        .text_color(p.text_2)
                        .child(of),
                )
            });
        let list = self.list.cached(StyleRefinement::default().size_full());
        page.child(div().flex_none().px(px(12.)).py(px(8.)).child(filter))
            .child(match shown {
                0 if self.waits => div(),
                0 => words(format!("{} matches \"{query}\".", self.no_one).into()),
                _ => div().flex_1().min_h_0().child(list),
            })
    }
}
