use super::{Draw, now};
use crate::format::counted;
use crate::subagent::{doing, state};
use crate::theme::CONTROL;
use crate::widgets::{Type as _, icon};
use bc_proto::Subagent;
use gpui::{
    Div, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    div, px,
};

impl Draw<'_, '_> {
    /// It opens in the panel.
    pub(super) fn subagent(&self, s: &Subagent) -> Div {
        let p = self.p;
        let key = self.row.key;
        let hover = p.fill;
        let calls = (s.calls > 0).then(|| {
            let calls = counted(s.calls.into(), "call");
            div().t12().figures().text_color(p.text_3).child(calls)
        });
        let words = div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .cut()
                    .t14()
                    .medium()
                    .text_color(p.text)
                    .child(s.title.clone()),
            )
            .child(doing(s, self.cx));
        let row = div()
            .id("subagent")
            .debug_selector(|| format!("call {}", s.id.0))
            .h(px(48.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(CONTROL))
            .bg(p.panel)
            .hover(move |s| s.bg(hover))
            .on_click(
                self.cx
                    .listener(move |this, _, _, cx| this.activate(key, cx)),
            )
            .child(
                div()
                    .size(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(CONTROL))
                    .bg(p.fill_hover)
                    .child(icon("bc/branches.svg", 18., p.text_2)),
            )
            .child(words)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .children(calls)
                    .child(state(s, now(), self.cx)),
            )
            .child(icon("icons/chevron-right.svg", 16., p.text_3));
        div().py(px(4.)).child(row)
    }
}
