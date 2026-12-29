use super::{Draw, now};
use crate::subagent::{badge_icon, calls, doing, is_bare, state_of};
use crate::theme::{CONTROL, tall};
use crate::widgets::{Type as _, icon};
use bc_proto::Subagent;
use gpui::{
    Div, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    div, prelude::FluentBuilder as _, px,
};

impl Draw<'_, '_> {
    /// It opens in the panel.
    pub(super) fn subagent(&self, s: &Subagent) -> Div {
        let p = self.p;
        let key = self.row.key;
        let hover = p.fill;
        let store = self.view.store.read(self.cx);
        let account = s.account.and_then(|id| store.account(id));
        let title = div()
            .h(px(tall(20.)))
            .cut()
            .read14()
            .medium()
            .text_color(p.text);
        let words = div()
            .flex_1()
            .min_w_0()
            .child(title.child(self.marked(s.title.clone().into(), 0, &[])))
            .when(!is_bare(s), |d| {
                d.child(
                    div()
                        .h(px(tall(16.)))
                        .flex()
                        .read12()
                        .children(doing(s, &s.line, self.cx)),
                )
            });
        let row = div()
            .id("subagent")
            .debug_selector(|| format!("call {}", s.id.0))
            .h(px(tall(48.)))
            .px(px(8.))
            .flex()
            .items_center()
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
                    .mr(px(8.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(CONTROL))
                    .bg(p.fill_hover)
                    .child(badge_icon(s, account, Some(store), 18., self.cx)),
            )
            .child(words)
            .children(calls(s, self.cx))
            .children(state_of(s, Some(store), now(), self.cx))
            .child(icon("icons/chevron-right.svg", 16., p.text_3).ml(px(8.)));
        div().py(px(4.)).child(row)
    }
}
