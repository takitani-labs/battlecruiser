use super::Transcript;
use crate::format::count;
use crate::keys::{self, context};
use crate::theme::{GUTTER, LOW, Themed as _};
use crate::widgets::{Look, Type as _, action, field, icon, input};
use gpui::{
    Context, Div, Focusable as _, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::tooltip::Tooltip;

const WIDTH: f32 = 380.;

impl Transcript {
    pub(in crate::transcript) fn find_bar(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let find = self.find.as_ref()?;
        let p = cx.palette();
        let button = |id: &'static str, path: &'static str, says: &'static str| {
            action(id, Look::Ghost, cx)
                .debug_selector(move || id.into())
                .size(px(LOW))
                .px(px(0.))
                .child(icon(path, 16., p.text_2))
                .tooltip(move |window, cx| Tooltip::new(says).build(window, cx))
        };
        let said = self.found_words();
        let line = div()
            .h(px(36.))
            .flex()
            .items_center()
            .pl(px(12.))
            .pr(px(4.))
            .child(icon("icons/search.svg", 16., p.text_3))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .mx(px(8.))
                    .child(input(&find.field, false, cx).t13()),
            )
            .children(said.map(|said| {
                div()
                    .debug_selector(|| format!("found {said}"))
                    .flex_none()
                    .mr(px(4.))
                    .t12()
                    .figures()
                    .text_color(p.text_2)
                    .child(said.clone())
            }))
            .child(
                button(
                    "find previous",
                    "icons/chevron-up.svg",
                    "Previous (Shift+Enter)",
                )
                .on_click(cx.listener(|this, _, _, cx| this.step(false, cx))),
            )
            .child(
                button("find next", "icons/chevron-down.svg", "Next (Enter)")
                    .on_click(cx.listener(|this, _, _, cx| this.step(true, cx))),
            )
            .child(
                button("close find", "icons/close.svg", "Close (Esc)").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.close_find(window, cx);
                    },
                )),
            );
        let bar = field(find.field.focus_handle(cx).is_focused(window), cx)
            .debug_selector(|| "find".into())
            .key_context(context::FIND)
            .on_action(cx.listener(|this, _: &keys::Down, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &keys::Up, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &keys::Back, window, cx| {
                this.close_find(window, cx);
            }))
            .block_mouse_except_scroll()
            .w_full()
            .max_w(px(WIDTH))
            .bg(p.raised)
            .child(line)
            .children(self.not_found(cx).map(|why| {
                let line = div().debug_selector(|| "not found".into());
                line.px(px(12.))
                    .pb(px(8.))
                    .t12()
                    .text_color(p.text_2)
                    .child(why)
            }));
        let place = div().absolute().top(px(8.)).left_0().right_0();
        Some(place.px(px(GUTTER)).flex().justify_end().child(bar))
    }

    /// Where the person is, of how many.
    pub(in crate::transcript) fn found_words(&self) -> Option<SharedString> {
        let find = self.find.as_ref()?;
        find.needle.as_ref()?;
        let all = find.total();
        let total = count(all as u64);
        if !find.whole {
            return Some(match all {
                0 => "Searching".into(),
                _ => format!("{total} so far").into(),
            });
        }
        let here = find.number().map(|n| count(n as u64));
        (all > 0).then(|| match here {
            Some(here) => format!("{here} of {total}").into(),
            None => total.into(),
        })
    }

    /// What was not looked through, or that nothing is there.
    fn not_found(&self, cx: &Context<Self>) -> Option<&'static str> {
        let find = self.find.as_ref()?;
        find.needle.as_ref().filter(|_| find.whole)?;
        let missing = self
            .conversation()
            .is_some_and(|open| open.read(cx).missing().is_some());
        match find.total() {
            _ if missing => Some("What came before can't be shown, so it is not searched."),
            0 if self.document => Some("Nothing found."),
            0 => Some("Nothing found. Open a call to search what it printed."),
            _ => None,
        }
    }
}
