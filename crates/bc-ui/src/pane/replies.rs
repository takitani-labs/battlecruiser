use super::{Pane, Showing, message::composing};
use crate::features;
use crate::keys;
use crate::theme::{Themed as _, Type as _, column};
use crate::widgets::{keycap, open_menu, pill, unless_covered};
use bc_proto::{Call, Feature, ProjectId, QuickReplyAction, Reply, Suggestion, ThreadId};
use gpui::{
    Action, App, Context, Div, Focusable as _, InteractiveElement as _, MouseButton,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::Rope;
use gpui_component::native_menu::NativeMenu;
use gpui_component::tooltip::Tooltip;

#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = bc, no_json)]
pub(super) struct ChangeReply(String, QuickReplyAction);

impl Pane {
    pub(super) fn reply_scope(&self, cx: &App) -> Option<(Option<ProjectId>, bool)> {
        let Showing::Thread(id) = self.showing? else {
            return None;
        };
        let store = self.store.read(cx);
        Some((
            store.thread(id).map(|t| t.project),
            store.has(Feature::QuickReplies),
        ))
    }

    pub(super) fn fetch_replies(&mut self, cx: &mut Context<Self>) {
        self.fetching_replies = None;
        let scope = self.reply_scope(cx);
        if self.quick_replies_for != scope {
            self.quick_replies.clear();
        }
        self.quick_replies_for = scope;
        let Some((project, true)) = scope else {
            return;
        };
        let answer = self.call(Call::QuickReplies { project }, cx);
        self.fetching_replies = Some(cx.spawn(async move |this, cx| {
            if let Ok(Reply::QuickReplies(replies)) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.quick_replies = replies;
                    cx.notify();
                });
            }
        }));
    }

    fn empty_composer(&self, cx: &App) -> Option<ThreadId> {
        let Showing::Thread(id) = self.showing? else {
            return None;
        };
        let local = self.current()?;
        (local.card.is_none()
            && local.draft.loaded
            && local.draft.is_empty()
            && !local.draft.locked()
            && self.can_compose(cx)
            && !self.dictates_here()
            && !self.running(cx))
        .then_some(id)
    }

    pub(super) fn suggestion<'a>(&self, cx: &'a App) -> Option<&'a Suggestion> {
        let store = self.store.read(cx);
        let id = self.empty_composer(cx)?;
        let s = store.thread(id)?.suggestion.as_ref()?;
        (store.has(Feature::NextPrompt)
            && !self.dismissed.contains(&(id, s.turn))
            && !self.can_restore_clear())
        .then_some(s)
    }

    pub(super) fn dismiss_suggestion(&mut self, cx: &mut Context<Self>) -> bool {
        let (Some(Showing::Thread(id)), Some(s)) = (self.showing, self.suggestion(cx)) else {
            return false;
        };
        self.dismissed.insert((id, s.turn));
        cx.notify();
        true
    }

    fn insert_reply(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(place) = self.place() else {
            return false;
        };
        if composing(&self.field, window, cx) || self.field.read(cx).text().len() != 0 {
            return false;
        }
        self.focus_composer(window, cx);
        self.put_text(self.field.clone(), text, 0, window, cx);
        self.edit(place, Rope::from(text), window, cx);
        true
    }

    pub(super) fn accept_suggestion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(text) = self.suggestion(cx).map(|s| s.text.clone()) else {
            return false;
        };
        self.insert_reply(&text, window, cx)
    }

    pub(super) fn suggestion_badge(&self, cx: &Context<Self>) -> Stateful<Div> {
        let badge = keycap("Tab", cx)
            .id("next-prompt")
            .debug_selector(|| "next prompt".into())
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.accept_suggestion(window, cx);
            }))
            .tooltip(unless_covered(|w, cx| {
                Tooltip::new("Insert suggestion. Esc dismisses it.").build(w, cx)
            }));
        features::menu(badge, Feature::NextPrompt)
    }

    fn can_reply(&self, cx: &App) -> bool {
        self.store.read(cx).has(Feature::QuickReplies)
            && self.empty_composer(cx).is_some()
            && self.current().is_some_and(|s| !s.configuring)
    }

    pub(super) fn change_reply(
        &mut self,
        change: &ChangeReply,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.store.read(cx).has(Feature::QuickReplies) {
            drop(self.call(
                Call::QuickReply {
                    norm: change.0.clone(),
                    action: change.1,
                },
                cx,
            ));
        }
    }

    pub(super) fn reply_buttons(&self, cx: &Context<Self>) -> Option<Div> {
        if self.quick_replies.is_empty() || !self.can_reply(cx) {
            return None;
        }
        let chips = self.quick_replies.iter().enumerate().map(|(i, r)| {
            let text = r.text.clone();
            let norm = r.norm.clone();
            let pinned = r.pinned;
            let focus = self.field.focus_handle(cx);
            pill(SharedString::from(format!("reply:{}", r.norm)), pinned, cx)
                .debug_selector(move || format!("quick reply {i}"))
                .rounded_full()
                .px(px(12.))
                .max_w_full()
                .when(pinned, |d| {
                    d.bg(cx.palette().mine).text_color(cx.palette().link)
                })
                .child(div().cut().child(text.clone()))
                .tooltip(unless_covered(|w, cx| {
                    Tooltip::new("Click to send. Shift+click to edit. Right-click for options.")
                        .build(w, cx)
                }))
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        if this.can_reply(cx)
                            && this.insert_reply(&text, window, cx)
                            && !event.modifiers().shift
                        {
                            this.send(window, cx);
                        }
                    }),
                )
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    let change = |action| Box::new(ChangeReply(norm.clone(), action));
                    let menu = NativeMenu::new()
                        .menu(
                            if pinned { "Unpin" } else { "Pin" },
                            change(if pinned {
                                QuickReplyAction::Unpin
                            } else {
                                QuickReplyAction::Pin
                            }),
                        )
                        .menu("Hide", change(QuickReplyAction::Hide))
                        .separator()
                        .menu(
                            "Turn off Quick replies",
                            Box::new(keys::TurnOff(Feature::QuickReplies)),
                        )
                        .menu("Features", Box::new(keys::ShowFeatures));
                    open_menu(menu, &focus, event.position, window, cx);
                })
        });
        Some(
            div()
                .w_full()
                .max_w(px(column(cx)))
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(chips),
        )
    }
}
