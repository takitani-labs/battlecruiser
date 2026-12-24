use super::{Answer, Ask, Card, Pane, Question};
use crate::keys::{self, context};
use crate::theme::Themed as _;
use crate::widgets::{Look, Notice, Type as _, button, focus_ring, input, keycap, notice};
use gpui::{
    ClipboardItem, Context, Div, Focusable as _, HighlightStyle, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::input::{Escape, Paste};

#[derive(Clone, Copy, PartialEq)]
enum Block {
    Title,
    Body,
    Reason,
    Label(usize),
    Description(usize),
    Preview(usize),
}

pub(super) struct Selection {
    block: Block,
    text: SharedString,
    start: usize,
    end: usize,
}

impl Selection {
    fn range(&self) -> std::ops::Range<usize> {
        self.start.min(self.end)..self.start.max(self.end)
    }
}

impl Card {
    fn text(&self, block: Block, text: &str, cx: &Context<Pane>) -> Div {
        let highlight = self
            .selection
            .as_ref()
            .filter(|s| s.block == block)
            .map(|s| {
                (
                    s.range(),
                    HighlightStyle {
                        background_color: Some(cx.palette().selection),
                        ..Default::default()
                    },
                )
            });
        let value: SharedString = text.to_owned().into();
        let element = StyledText::new(value.clone()).with_highlights(highlight);
        let start = element.layout().clone();
        let end = start.clone();
        div()
            .min_w_0()
            .cursor_text()
            .child(element)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |pane, event: &gpui::MouseDownEvent, _, _| {
                    let Some(card) = pane.card_mut() else { return };
                    let offset = start
                        .index_for_position(event.position)
                        .unwrap_or_else(|i| i);
                    let offset = value.floor_char_boundary(offset.min(value.len()));
                    card.selection = Some(Selection {
                        block,
                        text: value.clone(),
                        start: offset,
                        end: offset,
                    });
                }),
            )
            .on_mouse_move(
                cx.listener(move |pane, event: &gpui::MouseMoveEvent, _, cx| {
                    if event.dragging()
                        && let Some(s) = pane.card_mut().and_then(|c| c.selection.as_mut())
                        && s.block == block
                    {
                        let offset = end.index_for_position(event.position).unwrap_or_else(|i| i);
                        s.end = s.text.floor_char_boundary(offset.min(s.text.len()));
                        cx.notify();
                    }
                }),
            )
    }

    fn mono(&self, block: Block, text: &str, cx: &Context<Pane>) -> Div {
        self.text(block, text, cx)
            .mono()
            .bg(cx.palette().display)
            .rounded(px(crate::theme::CONTROL))
            .px(px(12.))
            .py(px(8.))
            .mt(px(8.))
    }

    fn title(&self, title: &str, cx: &Context<Pane>) -> Div {
        div()
            .flex()
            .items_baseline()
            .gap(px(12.))
            .mb(px(4.))
            .child(self.text(Block::Title, title, cx).t16())
            .when(self.count > 1, |d| {
                d.child(
                    div()
                        .ml_auto()
                        .flex_none()
                        .t12()
                        .text_color(cx.palette().text_2)
                        .child(format!("1 of {}", self.count)),
                )
            })
    }

    fn number(&self, row: usize, chosen: bool, cursor: bool, cx: &Context<Pane>) -> Div {
        let p = cx.palette();
        div()
            .size(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(if cursor { p.focus } else { p.line_strong })
            .rounded(px(4.))
            .t12()
            .when(chosen, |d| {
                d.debug_selector(move || format!("marked-{row}"))
                    .bg(p.primary)
                    .border_color(p.primary)
                    .text_color(p.on_primary)
                    .bold()
            })
            .child((row + 1).to_string())
    }

    fn question_rows(
        &self,
        q: &Question,
        pane: &Pane,
        window: &Window,
        cx: &Context<Pane>,
    ) -> Vec<gpui::AnyElement> {
        let Some(response) = self.responses.get(self.page) else {
            return vec![];
        };
        let p = cx.palette();
        let compact = window.viewport_size().height < px(800.) || q.choices.len() > 2;
        let pad = if compact { 4. } else { 8. };
        let title = self
            .title(&q.header, cx)
            .when(self.responses.len() > 1, |d| {
                d.child(div().flex_none().t12().text_color(p.text_2).child(format!(
                    "Question {} of {}",
                    self.page + 1,
                    self.responses.len()
                )))
            });
        let header = div()
            .child(title)
            .child(self.text(Block::Body, &q.text, cx).max_w(px(664.)))
            .when(q.multi, |d| {
                d.child(
                    div()
                        .t12()
                        .text_color(p.text_2)
                        .child("Choose one or more: Space or a click marks a row."),
                )
            });
        let mut rows = vec![
            notice(Notice::Question, header, cx)
                .when(compact, |d| d.py(px(12.)))
                .flex_none()
                .into_any_element(),
        ];
        let cursor = |i| response.cursor == i && pane.card_focus.contains_focused(window, cx);
        for (i, option) in q.choices.iter().enumerate() {
            let chosen = if q.multi {
                response.marked.contains(&i)
            } else {
                i == response.cursor
            };
            let content = div()
                .flex_1()
                .min_w_0()
                .child(
                    self.text(Block::Label(i), &option.label, cx)
                        .debug_selector(move || format!("label-{i}"))
                        .bold(),
                )
                .when(!option.text.is_empty(), |d| {
                    d.child(
                        self.text(Block::Description(i), &option.text, cx)
                            .t13()
                            .text_color(p.text_2),
                    )
                })
                .when_some(option.preview.as_deref(), |d, text| {
                    d.child(
                        self.mono(Block::Preview(i), text, cx)
                            .py(px(pad))
                            .mt(px(pad)),
                    )
                });
            let row = div()
                .id(("choice", i))
                .debug_selector(move || format!("choice-{i}"))
                .mx(px(16.))
                .mb(px(4.))
                .px(px(12.))
                .py(px(pad))
                .rounded(px(crate::theme::CONTROL))
                .bg(if chosen { p.selected } else { p.panel })
                .border_1()
                .border_color(if cursor(i) {
                    p.focus
                } else {
                    gpui::transparent_black()
                })
                .flex_none()
                .flex()
                .gap(px(12.))
                .items_start()
                .hover(|s| s.bg(p.panel_hover))
                .child(self.number(i, chosen, cursor(i), cx))
                .child(content)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if !pane.has_selection() {
                        pane.choose(i, true, window, cx);
                    }
                }));
            rows.push(row.into_any_element());
        }
        let own = q.choices.len();
        let label = div()
            .id("own")
            .rounded(px(crate::theme::CONTROL))
            .hover(|s| s.bg(p.panel_hover))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(self.number(
                own,
                if q.multi {
                    !response.own.trim().is_empty()
                } else {
                    response.cursor == own && !response.own.is_empty()
                },
                cursor(own),
                cx,
            ))
            .child(div().bold().child("Something else"))
            .on_click(cx.listener(move |pane, _, window, cx| pane.choose(own, false, window, cx)));
        let input = div()
            .ml(px(32.))
            .mt(px(4.))
            .bg(p.display)
            .border_1()
            .rounded(px(crate::theme::CONTROL))
            .border_color(if pane.answer.focus_handle(cx).is_focused(window) {
                p.focus
            } else {
                p.line_strong
            })
            .px(px(10.))
            .py(px(5.))
            .debug_selector(|| "own-answer".into())
            .child(input(&pane.answer, false, cx).t14().line_height(px(20.)));
        rows.push(
            div()
                .flex_none()
                .mx(px(16.))
                .px(px(12.))
                .py(px(pad))
                .rounded(px(crate::theme::CONTROL))
                .bg(p.panel)
                .border_1()
                .border_color(if cursor(own) {
                    p.focus
                } else {
                    gpui::transparent_black()
                })
                .child(label)
                .child(input)
                .into_any_element(),
        );

        let next = if self.page + 1 < self.responses.len() {
            "Next"
        } else {
            "Answer"
        };
        let enabled = !response.labels(q).is_empty();
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .pl(px(29.))
            .pr(px(16.))
            .py(px(pad + 4.))
            .child(
                button("decline", "Don't answer", Look::Ghost, cx)
                    .ml(px(-14.))
                    .px(px(14.))
                    .debug_selector(|| "decline".into())
                    .on_click(
                        cx.listener(|pane, _, window, cx| pane.respond(Answer::Deny, window, cx)),
                    ),
            )
            .child(div().ml_auto())
            .when(self.page > 0, |d| {
                d.child(
                    button("back", "Back", Look::Secondary, cx)
                        .debug_selector(|| "back".into())
                        .on_click(
                            cx.listener(|pane, _, window, cx| pane.advance(true, window, cx)),
                        ),
                )
            })
            .child(
                button(
                    "next",
                    next,
                    if enabled { Look::Primary } else { Look::Off },
                    cx,
                )
                .debug_selector(|| "next".into())
                .when(enabled, |d| {
                    d.on_click(cx.listener(|pane, _, window, cx| pane.advance(false, window, cx)))
                }),
            );
        rows.push(actions.into_any_element());
        rows
    }
}

impl Pane {
    fn has_selection(&self) -> bool {
        self.current()
            .and_then(|s| s.card.as_ref())
            .and_then(|c| c.selection.as_ref())
            .is_some_and(|s| !s.range().is_empty())
    }

    pub(in crate::pane) fn render_card(
        &self,
        card: &Card,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = cx.palette();
        let body = div()
            .id(("ask", card.id.0 as u64))
            .debug_selector(|| "card".into())
            .key_context(context::CARD)
            .track_focus(&self.card_focus)
            .focus_visible(|style| style.shadow(vec![focus_ring(cx)]))
            .flex_basis(px(crate::theme::COLUMN))
            .min_w_0()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(p.well)
            .rounded(px(crate::theme::CARD))
            .border_1()
            .border_color(p.line)
            .t14()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                if let Some(card) = this.card_mut()
                    && card.selection.take().is_some()
                {
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.modifiers.control
                    && event.keystroke.key == "c"
                    && let Some(s) = this.card_mut().and_then(|c| c.selection.as_ref())
                    && let Some(text) = s.text.get(s.range()).filter(|s| !s.is_empty())
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                    cx.stop_propagation();
                }
            }))
            .on_action(
                cx.listener(|pane, _: &keys::Back, window, cx| pane.focus_composer(window, cx)),
            )
            .on_action(cx.listener(|pane, _: &Escape, window, cx| pane.focus_composer(window, cx)))
            .capture_action(cx.listener(|pane, _: &Paste, window, cx| pane.paste(window, cx)))
            .on_action(cx.listener(|pane, _: &keys::Up, window, cx| {
                // In an own answer of several rows the caret goes up first.
                let own = pane.answer.read(cx);
                let row = |at: usize| own.range_to_bounds(&(at..at)).map(|b| b.top());
                if pane.answer.focus_handle(cx).is_focused(window)
                    && (own.cursor_position().line > 0 || row(own.cursor()) != row(0))
                {
                    return cx.propagate();
                }
                pane.move_cursor(-1, window, cx)
            }))
            .on_action(
                cx.listener(|pane, _: &keys::Down, window, cx| pane.move_cursor(1, window, cx)),
            )
            .on_action(cx.listener(|pane, action: &keys::Choose, window, cx| {
                if !keys::held(cx) {
                    pane.choose(action.0, true, window, cx)
                }
            }))
            .on_action(cx.listener(|pane, _: &keys::Toggle, window, cx| {
                if !keys::held(cx) {
                    pane.move_cursor(0, window, cx)
                }
            }))
            .on_action(cx.listener(|pane, _: &keys::Pick, window, cx| {
                if !keys::held(cx) {
                    pane.advance(false, window, cx)
                }
            }))
            .on_action(cx.listener(|pane, _: &keys::Allow, window, cx| {
                pane.approval(Answer::Allow, window, cx)
            }))
            .on_action(cx.listener(|pane, _: &keys::Deny, window, cx| {
                pane.approval(Answer::Deny, window, cx)
            }));
        let body = match &card.ask {
            Ask::Approval {
                title,
                subject,
                reason,
            } => {
                let works = self.card_focus.contains_focused(window, cx);
                let key = |key: &'static str| {
                    keycap(key, cx).text_color(if works { p.text } else { p.text_3 })
                };
                let buttons = div()
                    .mt(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        button("allow", "Allow", Look::Primary, cx)
                            .gap(px(8.))
                            .child(
                                key("Y")
                                    .bg(p.primary)
                                    .text_color(p.on_primary)
                                    .border_color(p.on_primary.opacity(0.5)),
                            )
                            .debug_selector(|| "allow".into())
                            .on_click(cx.listener(|pane, _, window, cx| {
                                pane.approval(Answer::Allow, window, cx)
                            })),
                    )
                    .child(
                        button("deny", "Deny", Look::Secondary, cx)
                            .gap(px(8.))
                            .child(key("N"))
                            .debug_selector(|| "deny".into())
                            .on_click(cx.listener(|pane, _, window, cx| {
                                pane.approval(Answer::Deny, window, cx)
                            })),
                    );
                let content = div()
                    .child(card.title(title, cx))
                    .child(card.mono(Block::Body, subject, cx))
                    .when(!reason.is_empty(), |d| {
                        d.child(
                            card.text(Block::Reason, reason, cx)
                                .mt(px(8.))
                                .text_color(p.text_2),
                        )
                    })
                    .child(buttons);
                body.child(notice(Notice::Approval, content, cx).flex_none())
            }
            Ask::Questions(q) => match q.get(card.page) {
                Some(q) => body.children(card.question_rows(q, self, window, cx)),
                None => body.child(button("decline", "Don't answer", Look::Ghost, cx).on_click(
                    cx.listener(|pane, _, window, cx| pane.respond(Answer::Deny, window, cx)),
                )),
            },
        };
        div()
            .w_full()
            .max_h(relative(0.55))
            .min_h_0()
            .px(px(16.))
            .flex()
            .justify_center()
            .child(body)
    }
}
