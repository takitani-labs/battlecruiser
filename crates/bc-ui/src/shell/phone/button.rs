//! What opens the dialog, and shows whether a phone is connected.

use super::*;
use crate::format::counted;
use crate::widgets::{action, dotted, icon, unless_covered};
use gpui::{SharedString, Stateful};
use gpui_component::tooltip::Tooltip;

/// Who is connected now, if anybody.
fn connected(phones: Option<&Phones>) -> Option<String> {
    let mut here = phones?.paired.iter().filter(|phone| phone.here);
    let first = here.next()?;
    Some(match here.count() {
        0 => format!("{} is connected", first.name),
        others => format!("{} are connected", counted(others as u64 + 1, "phone")),
    })
}

fn hint(phones: Option<&Phones>) -> SharedString {
    let says = connected(phones).map(|who| format!(". {who}"));
    let phone = crate::features::about(Feature::Phone);
    format!(
        "{}, {}{}",
        phone.name,
        keys::called(phone.key),
        says.unwrap_or_default()
    )
    .into()
}

impl Shell {
    pub(in crate::shell) fn phone_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let on = connected(self.store.read(cx).phones()).is_some();
        let icon = icon(
            crate::features::about(Feature::Phone).icon,
            16.,
            cx.palette().text_2,
        );
        let store = self.store.clone();
        action("phone", Look::Ghost, cx)
            .debug_selector(|| "phone".into())
            .map(|d| crate::features::menu(d, Feature::Phone))
            .px(px(6.))
            .child(dotted(icon, on, cx).debug_selector(|| "phone icon".into()))
            .tooltip(unless_covered(move |window, cx| {
                // It can stay open while a phone comes or goes.
                let store = store.clone();
                let text = move |_: &mut Window, cx: &mut App| {
                    let hint = hint(store.read(cx).phones());
                    div().debug_selector(|| hint.to_string()).child(hint)
                };
                Tooltip::element(text).build(window, cx)
            }))
            .on_click(cx.listener(|s, _, w, cx| s.phone(w, cx)))
    }
}

#[cfg(test)]
mod tests;
