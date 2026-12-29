use super::*;
use crate::theme::{Palette, SMALL, is_omarchy};
use gpui::{Hsla, relative};

pub(super) const COLUMNS: usize = 3;

impl Settings {
    pub(super) fn themes(&self, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id("themes")
            .flex()
            .flex_col()
            .debug_selector(|| "themes".into())
            .key_context(context::THEMES)
            .track_scroll(&self.scroll)
            .pr(px(GUTTER))
            .children(
                Scheme::ALL
                    .chunks(COLUMNS)
                    .enumerate()
                    .map(|(row, choices)| {
                        div()
                            .flex()
                            .min_h(px(112.))
                            .gap(px(8.))
                            .py(px(4.))
                            .children(choices.iter().enumerate().map(|(column, &scheme)| {
                                self.choice(row * COLUMNS + column, scheme, cx)
                            }))
                            // The last row can have gaps, and what is in it is no wider for that.
                            .children((choices.len()..COLUMNS).map(|_| div().flex_1().p(px(6.))))
                    }),
            )
    }

    fn choice(&self, at: usize, scheme: Scheme, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.palette();
        let name = scheme.name();
        let selected = scheme == p.scheme;
        let hover = p.fill;
        let preview = div()
            .flex()
            .h(px(96.))
            .min_h_0()
            .rounded(px(SMALL))
            .overflow_hidden()
            .border_1()
            .border_color(p.line);
        let preview = if scheme == Scheme::System && !is_omarchy() {
            preview.children([Scheme::Light, Scheme::Dark].map(|half| {
                div().relative().flex_1().h_full().overflow_hidden().child(
                    sample(&half.palette(p.desktop))
                        .absolute()
                        .w(relative(2.))
                        .when(half == Scheme::Dark, |d| d.right_0()),
                )
            }))
        } else {
            preview.child(sample(&scheme.palette(p.desktop)))
        };
        div()
            .id(("theme", at))
            .debug_selector(|| format!("theme {name}"))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .p(px(6.))
            .rounded(px(CONTROL))
            .focus_stop(cx)
            .track_focus(&self.rows[at])
            .cursor_pointer()
            .when(selected, |d| d.bg(p.selected))
            .when(!selected, |d| d.hover(move |style| style.bg(hover)))
            .child(preview)
            .child(
                div()
                    .flex_none()
                    .pt(px(6.))
                    .px(px(2.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().medium().child(name))
                    .when(scheme == Scheme::System, |d| {
                        d.child(
                            div()
                                .t12()
                                .text_color(p.text_3)
                                .child(match p.desktop.is_dark() {
                                    _ if is_omarchy() => "Omarchy",
                                    true => "Dark",
                                    false => "Light",
                                }),
                        )
                    })
                    .child(div().flex_1())
                    .when(selected, |d| {
                        d.child(
                            div()
                                .debug_selector(|| format!("selected theme {name}"))
                                .size(px(18.))
                                .rounded_full()
                                .bg(p.primary)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("icons/check.svg", 14., p.on_primary)),
                        )
                    }),
            )
            .on_click(cx.listener(move |s, _, w, cx| {
                s.rows[at].focus(w, cx);
                scheme.select(w, cx);
                let _ = s.shell.update(cx, |shell, cx| {
                    shell.save_view_now(w, cx);
                    cx.notify();
                });
                cx.notify();
            }))
            .on_action(cx.listener(move |s, _: &keys::Left, w, cx| {
                s.rows[at.saturating_sub(1)].focus(w, cx)
            }))
            .on_action(cx.listener(move |s, _: &keys::Right, w, cx| {
                s.rows[(at + 1).min(Scheme::ALL.len() - 1)].focus(w, cx)
            }))
            .on_action(cx.listener(move |s, _: &keys::Up, w, cx| {
                if at >= COLUMNS {
                    s.rows[at - COLUMNS].focus(w, cx);
                }
            }))
            .on_action(cx.listener(move |s, _: &keys::Down, w, cx| {
                if at + COLUMNS < Scheme::ALL.len() {
                    s.rows[at + COLUMNS].focus(w, cx);
                }
            }))
            .on_action(cx.listener(|s, _: &keys::First, w, cx| s.rows[0].focus(w, cx)))
            .on_action(
                cx.listener(|s, _: &keys::Last, w, cx| s.rows[Scheme::ALL.len() - 1].focus(w, cx)),
            )
    }
}

fn sample(p: &Palette) -> Div {
    let bar = |width, ink| div().w(px(width)).h(px(3.)).rounded_full().bg(ink);
    let side = div()
        .w(px(42.))
        .h_full()
        .bg(p.sidebar)
        .px(px(4.))
        .pt(px(9.))
        .child(div().pl(px(4.)).pb(px(7.)).child(bar(24., p.thumb)))
        .children([0, 3, 2].map(|i| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(4.))
                .h(px(17.))
                .rounded(px(3.))
                .when(i == 0, |d| d.bg(p.selected))
                .child(div().size(px(5.)).rounded(px(1.)).bg(p.project(i).0))
                .child(bar(if i == 2 { 12. } else { 16. }, p.thumb))
        }));
    let tab = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(18.))
        .bg(p.well)
        .child(
            div()
                .flex()
                .items_center()
                .h_full()
                .px(px(8.))
                .bg(p.display)
                .border_t_2()
                .border_color(p.primary)
                .child(bar(25., p.text_2)),
        )
        .child(bar(18., p.thumb));
    let token = |word: &'static str, color: Hsla| div().text_color(color).child(word);
    let code = div()
        .flex_1()
        .flex()
        .flex_col()
        .justify_center()
        .mono()
        .line_height(px(16.))
        .px(px(10.))
        .text_color(p.text)
        .child(
            div()
                .flex()
                .child(token("fn ", p.title))
                .child(token("main", p.link))
                .child("() {"),
        )
        .child(
            div()
                .flex()
                .pl(px(14.))
                .child(token("log", p.link))
                .child("(")
                .child(token("\"Hi\"", p.name))
                .child(");"),
        )
        .child("}");
    div()
        .flex()
        .w_full()
        .h_full()
        .bg(p.display)
        .child(side)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(tab)
                .child(code),
        )
}
