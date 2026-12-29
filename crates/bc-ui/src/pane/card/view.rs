use super::{Answer, Ask, Card, Pane, Question};
use crate::keys::{self, context};
use crate::marks::Mark;
use crate::theme::{CARD, CONTROL, GUTTER, SMALL, Themed as _, column};
use crate::widgets::{
    Look, Type as _, button, field, input, keycap, keycap_on_primary, notice, ring,
};
use gpui::{
    ClipboardItem, Context, Div, Focusable as _, HighlightStyle, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    input::{Escape, Paste},
    scroll::ScrollableElement as _,
};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Block {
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
    fn range(&self) -> Range<usize> {
        self.start.min(self.end)..self.start.max(self.end)
    }
}

impl Card {
    fn text(&self, block: Block, text: &str, cx: &Context<Pane>) -> Div {
        self.piece(block, &text.to_owned().into(), 0..text.len(), cx)
    }

    /// The part `at` of a text. Somebody can select across the parts.
    pub(super) fn piece(
        &self,
        block: Block,
        text: &SharedString,
        at: Range<usize>,
        cx: &Context<Pane>,
    ) -> Div {
        let within = |offset: usize| offset.clamp(at.start, at.end) - at.start;
        let highlight = self
            .selection
            .as_ref()
            .filter(|s| s.block == block)
            .map(|s| {
                (
                    within(s.range().start)..within(s.range().end),
                    HighlightStyle {
                        background_color: Some(cx.palette().selection),
                        ..Default::default()
                    },
                )
            });
        let value = text.clone();
        let piece = text.get(at.clone()).unwrap_or_default().to_owned();
        let element = StyledText::new(piece).with_highlights(highlight);
        let start = element.layout().clone();
        let end = start.clone();
        let from = at.start;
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
                    let offset = value.floor_char_boundary((from + offset).min(value.len()));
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
                        s.end = s
                            .text
                            .floor_char_boundary((from + offset).min(s.text.len()));
                        cx.notify();
                    }
                }),
            )
    }

    fn mono(&self, block: Block, text: &str, cx: &Context<Pane>) -> Div {
        self.text(block, text, cx)
            .code()
            .bg(cx.palette().display)
            .rounded(px(CONTROL))
            .px(px(12.))
            .py(px(4.))
            .mt(px(4.))
    }

    pub(super) fn reason(&self, cx: &Context<Pane>) -> Option<Div> {
        let Ask::Approval { reason, .. } = &self.ask else {
            return None;
        };
        let text = self
            .text(Block::Reason, reason, cx)
            .text_color(cx.palette().text_2);
        (!reason.is_empty()).then(|| {
            let reason = div().debug_selector(|| "reason".into());
            reason.read14().pb(px(8.)).child(text)
        })
    }

    fn title(&self, title: &str, cx: &Context<Pane>) -> Div {
        div()
            .flex()
            .items_baseline()
            .gap(px(12.))
            .mb(px(4.))
            .when(!title.is_empty(), |d| {
                d.child(self.text(Block::Title, title, cx).read(16., 24.).bold())
            })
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
            .border_color(if chosen { p.primary } else { p.edge })
            .when(cursor, |d| d.border_2().border_color(p.focus))
            .rounded(px(SMALL))
            .t12()
            .when(chosen, |d| {
                d.debug_selector(move || format!("marked-{row}"))
                    .bg(p.primary)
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
            .read14()
            .child(title)
            .child(
                self.text(Block::Body, &q.text, cx)
                    .max_w(px(column(cx) - 96.)),
            )
            .when(q.multi, |d| {
                d.child(
                    div()
                        .t12()
                        .text_color(p.text_2)
                        .child("Choose one or more: Space or a click marks a row."),
                )
            });
        let mut rows = vec![
            notice(Mark::Question, header, cx)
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
                            .read13()
                            .text_color(p.text_2),
                    )
                })
                .when_some(option.preview.as_deref(), |d, text| {
                    d.child(self.mono(Block::Preview(i), text, cx))
                });
            let row = div()
                .id(("choice", i))
                .debug_selector(move || format!("choice-{i}"))
                .mx(px(16.))
                .mb(px(4.))
                .px(px(12.))
                .py(px(4.))
                .rounded(px(CONTROL))
                .bg(if chosen { p.selected } else { p.display })
                .flex_none()
                .flex()
                .gap(px(12.))
                .items_start()
                .when(!chosen, |d| d.hover(|s| s.bg(p.fill)))
                .child(self.number(i, chosen, cursor(i), cx))
                .child(content)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if pane.selected().is_none() {
                        pane.choose(i, true, window, cx);
                    }
                }));
            rows.push(row.into_any_element());
        }
        if !q.choices_only {
            let own = q.choices.len();
            let name = if own == 0 {
                "Your answer"
            } else {
                "Something else"
            };
            let chosen = if q.multi {
                !response.own.trim().is_empty()
            } else {
                response.cursor == own && !response.own.is_empty()
            };
            let label = div()
                .id("own")
                .rounded(px(CONTROL))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(self.number(own, chosen, cursor(own), cx))
                .child(div().bold().debug_selector(|| name.into()).child(name))
                .on_click(
                    cx.listener(move |pane, _, window, cx| pane.choose(own, false, window, cx)),
                );
            let typing = pane.answer.focus_handle(cx).is_focused(window);
            let input = field(typing, cx)
                .when(!typing, |d| d.border_color(p.edge))
                .bg(p.display)
                .ml(px(32.))
                .mt(px(4.))
                .px(px(8.))
                .py(px(4.))
                .debug_selector(|| "own-answer".into())
                .child(input(&pane.answer, false, cx).t14());
            rows.push(
                div()
                    .flex_none()
                    .mx(px(16.))
                    .px(px(12.))
                    .py(px(4.))
                    .pb(px(8.))
                    .rounded(px(CONTROL))
                    .bg(if chosen { p.selected } else { p.display })
                    .child(label)
                    .child(input)
                    .into_any_element(),
            );
        }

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
            .px(px(16.))
            .py(px(8.))
            .child(
                button("decline", "Don't answer", Look::Ghost, cx)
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
    fn selected(&self) -> Option<&str> {
        let selection = self.current()?.card.as_ref()?.selection.as_ref()?;
        let text = selection.text.get(selection.range())?;
        Some(text).filter(|text| !text.is_empty())
    }

    /// In the card or in the conversation, and whether there is anything.
    pub fn copy_selected(&self, cx: &mut Context<Self>) -> bool {
        match self.selected() {
            Some(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                true
            }
            None => self
                .transcript
                .update(cx, |view, cx| view.copy_selected(cx)),
        }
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
            .focus_visible(|style| style.shadow(vec![ring(p.focus, 2., false)]))
            .flex_basis(px(column(cx)))
            .min_w_0()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(p.panel)
            .rounded(px(CARD))
            .read14()
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                if let Some(card) = this.card_mut()
                    && card.selection.take().is_some()
                {
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|pane, _: &keys::CopyRow, _, cx| {
                pane.copy_selected(cx);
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
            .on_action(cx.listener(|pane, _: &keys::PageUp, _, cx| pane.scroll_page(-1., cx)))
            .on_action(cx.listener(|pane, _: &keys::PageDown, _, cx| pane.scroll_page(1., cx)))
            .on_action(cx.listener(|pane, _: &keys::First, _, cx| pane.scroll_by(px(f32::MIN), cx)))
            .on_action(cx.listener(|pane, _: &keys::Last, _, cx| pane.scroll_to_end(cx)))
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
            Ask::Approval { title, subject, .. } => {
                let works = self.card_focus.contains_focused(window, cx);
                let key = |key: &'static str| {
                    keycap(key, cx).text_color(if works { p.text } else { p.text_3 })
                };
                let buttons = div()
                    .mt(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        button("allow", "Allow", Look::Primary, cx)
                            .gap(px(8.))
                            .child(keycap_on_primary("Y", works, cx))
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
                // The scrollbar has its place at the edge of the card.
                let words = div()
                    .debug_selector(|| "words".into())
                    .relative()
                    .mt(px(4.))
                    .mr(px(-GUTTER))
                    .min_h_0()
                    .flex()
                    .flex_col();
                let words = if let Some(long) = &card.long {
                    words
                        .child(long.draw(cx).min_h_0())
                        .when(long.thumb, |d| d.vertical_scrollbar(&long.list))
                } else {
                    let all = div()
                        .id("words")
                        .pr(px(GUTTER))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .children(card.reason(cx))
                        .child(card.mono(Block::Body, subject, cx).mt_0());
                    words.child(all).vertical_scrollbar(&self.scroll)
                };
                let content = div()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(card.title(title, cx).flex_none())
                    .child(words)
                    .child(buttons.flex_none());
                body.child(notice(Mark::Approval, content, cx).min_h_0())
            }
            Ask::Questions(q) => {
                let body = body.overflow_y_scroll().track_scroll(&self.scroll);
                match q.get(card.page) {
                    Some(q) => body.children(card.question_rows(q, self, window, cx)),
                    None => body.child(
                        button("decline", "Don't answer", Look::Ghost, cx).on_click(cx.listener(
                            |pane, _, window, cx| pane.respond(Answer::Deny, window, cx),
                        )),
                    ),
                }
            }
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
