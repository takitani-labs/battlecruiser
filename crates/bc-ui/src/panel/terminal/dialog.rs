//! The CLI owns the wording and selection. Reflow the visible rows for the chat,
//! without inferring commands or deciding which option a key will choose.

use super::{Call, State, Terminal, inks};
use crate::keys;
use crate::theme::{CONTROL, GUTTER, Themed as _, Type as _};
use crate::widgets::{Look, action, button, icon, keycap, keycap_on_primary};
use bc_proto::RequestId;
use bc_proto::terminal::{Key, PromptKind, Row};
use gpui::{
    App, Context, Div, ElementInputHandler, FontStyle, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledText, canvas, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::scroll::Scrollbar;

// Codex paints the menu as a solid surface over the transcript. Its edge colour
// survives the highlight on the current row. With no surface, keep the whole view.
fn surface(rows: &[Row]) -> Option<&[Row]> {
    let edge = |row: &Row| row.runs.first().and_then(|run| run.style.back);
    let end = rows.iter().rposition(|row| !row.runs.is_empty())?;
    let rows = &rows[..=end];
    if let Some(back) = edge(&rows[end]) {
        let start = rows
            .iter()
            .rposition(|row| edge(row) != Some(back))
            .map_or(0, |n| n + 1);
        if end >= start + 2 {
            return Some(&rows[start..]);
        }
    }
    None
}

fn line(row: &Row, cx: &App) -> Option<(Div, bool)> {
    let p = cx.palette();
    let back = row.runs.first().and_then(|run| run.style.back);
    let selected = row.runs.iter().any(|r| {
        (r.style.inverse || r.style.back != back) && !r.style.hidden && !r.text.trim().is_empty()
    });
    let ground = if selected { p.selected } else { p.panel };
    let mut text = String::new();
    let mut spans = vec![];
    for run in &row.runs {
        let style = &run.style;
        let start = text.len();
        if style.hidden {
            text.extend(std::iter::repeat_n(' ', usize::from(run.columns)));
            continue;
        }
        text.push_str(&run.text);
        spans.push((
            start..text.len(),
            HighlightStyle {
                color: Some(if style.inverse || style.back != back {
                    p.focus
                } else {
                    inks::readable(inks::inks(style, p).ink, ground.into()).into()
                }),
                font_weight: style.bold.then_some(FontWeight::SEMIBOLD),
                font_style: style.italic.then_some(FontStyle::Italic),
                ..Default::default()
            },
        ));
    }
    if text.trim().is_empty() {
        return None;
    }
    text.truncate(text.trim_end().len());
    spans.retain_mut(|(range, _)| {
        range.end = range.end.min(text.len());
        range.start < range.end
    });
    let dim = row
        .runs
        .iter()
        .all(|r| r.style.dim || r.text.trim().is_empty());
    Some((
        div()
            .w_full()
            .flex_none()
            .px(px(4.))
            .read14()
            .when(text.trim().contains("  "), |d| {
                d.font_family(crate::theme::code_font()).read13()
            })
            .when(selected, |d| d.bg(ground).rounded(px(CONTROL)))
            .when(dim, |d| d.read12())
            .child(StyledText::new(text).with_highlights(spans)),
        selected,
    ))
}

impl Terminal {
    fn asking(&self) -> bool {
        self.inline == Some(PromptKind::Question)
    }

    pub(super) fn reset_dialog(&mut self) {
        self.dialog_selection = None;
        self.dialog_scroll = Default::default();
        if surface(&self.screen.rows).is_none() {
            self.dialog_scroll.scroll_to_bottom();
        }
    }

    pub(super) fn dialog(&self) -> Option<RequestId> {
        if self.inline.is_none() || self.state != State::Up {
            return None;
        }
        self.screen.frame.dialog
    }

    pub(crate) fn dialog_key(&mut self, key: Key, cx: &mut Context<Self>) -> bool {
        let Some(dialog) = self.dialog() else {
            return false;
        };
        if !keys::held(cx) || matches!(key, Key::Up | Key::Down | Key::Left | Key::Right) {
            self.tell_key(Call::DialogKey { dialog, key }, cx);
        }
        true
    }

    pub(super) fn dialog_body(&mut self, cx: &Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let mut body = div()
            .id("hybrid dialog")
            .debug_selector(|| "hybrid question".into())
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.dialog_scroll)
            .py(px(8.))
            .pl(px(10.))
            .pr(px(GUTTER))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.focus.focus(window, cx)),
            );
        let mut gap = 0.;
        let mut selected = None;
        let mut index = 0;
        let rows = &self.screen.rows;
        let panel = surface(rows);
        for row in panel.unwrap_or(rows) {
            if let Some((line, highlighted)) = line(row, cx) {
                // In Claude the highlight is a tab above the options.
                if highlighted && panel.is_some() {
                    selected = Some(index);
                }
                body = body.child(line.mt(px(gap)));
                gap = 4.;
                index += 1;
            } else if index > 0 {
                gap = 10.;
            }
        }
        if self.asking()
            && panel.is_none()
            && -self.dialog_scroll.offset().y >= self.dialog_scroll.max_offset().y
        {
            self.dialog_scroll.scroll_to_bottom();
        }
        if selected != self.dialog_selection {
            self.dialog_selection = selected;
            if let Some(row) = selected {
                self.dialog_scroll.scroll_to_item(row);
            }
        }
        let view = cx.entity();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .bg(p.panel)
            .child(body)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::vertical(&self.dialog_scroll)),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        window.handle_input(
                            &view.read(cx).focus,
                            ElementInputHandler::new(bounds, view.clone()),
                            cx,
                        );
                    },
                )
                .absolute()
                .inset_0(),
            )
    }

    pub(super) fn dialog_controls(
        &self,
        dialog: RequestId,
        active: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = cx.palette();
        let press = |key| {
            cx.listener(move |this, _: &gpui::ClickEvent, w, cx| {
                if this.dialog() == Some(dialog) {
                    this.focus.focus(w, cx);
                    this.dialog_key(key, cx);
                }
            })
        };
        let arrow = |id: &'static str, name, key| {
            action(id, Look::Secondary, cx)
                .debug_selector(move || id.into())
                .px(px(8.))
                .child(icon(name, 16., p.text))
                .on_click(press(key))
        };
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .border_t_1()
            .border_color(p.line)
            .bg(p.panel)
            .p(px(8.))
            .child(arrow("previous option", "icons/chevron-up.svg", Key::Up))
            .child(arrow("next option", "icons/chevron-down.svg", Key::Down))
            .when(self.asking(), |d| {
                d.child(arrow(
                    "previous question",
                    "icons/chevron-left.svg",
                    Key::Left,
                ))
                .child(arrow(
                    "next question",
                    "icons/chevron-right.svg",
                    Key::Right,
                ))
            })
            .child(
                button("cancel request", "Cancel", Look::Ghost, cx)
                    .ml_auto()
                    .debug_selector(|| "cancel request".into())
                    .child(keycap("Esc", cx))
                    .on_click(press(Key::Escape)),
            )
            .child(
                button(
                    "submit request",
                    if self.asking() { "Select" } else { "Submit" },
                    Look::Primary,
                    cx,
                )
                .debug_selector(|| "submit request".into())
                .child(keycap_on_primary("Enter", active, cx))
                .on_click(press(Key::Enter)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bc_proto::terminal::{Color, Run, Style};

    fn row(back: Option<Color>) -> Row {
        Row {
            runs: vec![Run {
                columns: 1,
                text: "x".into(),
                style: Style {
                    back,
                    ..Style::default()
                },
                wide: false,
            }],
            ..Row::default()
        }
    }

    #[test]
    fn the_highlight_does_not_split_the_question_from_its_answers() {
        let panel = Some(Color::Palette(8));
        let mut answer = row(panel);
        answer.runs.extend(row(Some(Color::Palette(4))).runs);
        let screen = [row(None), row(panel), answer, row(panel), Row::default()];
        assert_eq!(surface(&screen), Some(&screen[1..4]));
    }

    #[test]
    fn keep_the_whole_view_when_there_is_no_distinct_panel() {
        assert_eq!(surface(&[Row::default()]), None);
        let screen = [
            row(None),
            row(None),
            row(None),
            row(Some(Color::Palette(7))),
        ];
        assert_eq!(surface(&screen), None);
    }
}
