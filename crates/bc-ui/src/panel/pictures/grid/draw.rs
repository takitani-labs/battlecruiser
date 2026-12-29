use super::*;
use crate::format::{clock, now};
use crate::previews::{View, words};
use crate::theme::{CONTROL, Themed as _};
use crate::widgets::{Type as _, icon, ring, unless_covered};
use gpui::{
    Bounds, Div, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, canvas, div, prelude::FluentBuilder as _,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;

impl Grid {
    fn head(&self, turn: usize, cx: &Context<Self>) -> Option<Div> {
        let p = cx.palette();
        let (heading, _) = self.turns.get(turn)?;
        let (title, plain) = match heading.as_ref().map(|turn| turn.title.as_deref()) {
            Some(Some("")) => ("A message without words", true),
            Some(Some(title)) => (title, false),
            Some(None) => ("The agent went on by itself", true),
            None => ("Before the first message", true),
        };
        let at = heading.as_ref().filter(|turn| turn.at != 0).map(|turn| {
            div()
                .flex_none()
                .t12()
                .figures()
                .text_color(p.text_3)
                .child(clock(turn.at, now()))
        });
        let title = div()
            .debug_selector(|| format!("turn {title}"))
            .cut()
            .t13()
            .medium()
            .when(plain, |d| d.text_color(p.text_2))
            .child(title.to_owned());
        let line = div().h(px(HEAD)).flex().items_center().gap(px(8.));
        Some(line.children(at).child(title))
    }

    fn tile(&self, shown: usize, marked: bool, cx: &Context<Self>) -> Option<impl IntoElement> {
        let p = cx.palette();
        let shot = self.shots.get(*self.shown.get(shown)?)?;
        let place = shot.place.as_ref()?;
        let width = tile(self.size.width);
        let picture = match &shot.look.kept {
            Ok(picture) => {
                let previews = self.previews.read(cx);
                let fit = ObjectFit::ScaleDown;
                previews.show(View::Transcript, (*picture).into(), fit, cx)
            }
            Err(why) => words(why.clone(), cx),
        };
        let own = place.call.is_none();
        let who = own
            .then(|| icon("icons/circle-user.svg", 14., p.text).debug_selector(|| "yours".into()));
        let line = || div().h(px(16.)).flex().items_center().gap(px(4.)).t12();
        let whose = place.subagent.as_ref().map(|(_, title)| title.clone());
        let sign = whose
            .is_some()
            .then(|| icon("bc/branches.svg", 14., p.text_2));
        let whole = shot
            .look
            .file
            .clone()
            .map_or_else(|| shot.name(), Into::into);
        let name = format!("tile {} {}", place.item.0, place.index);
        let tile = div()
            .id(("tile", shown))
            .debug_selector(|| name)
            .w(width)
            .h(width * SHAPE + px(SAYS - GAP / 2.))
            .flex_none()
            .rounded(px(CONTROL))
            .cursor_pointer()
            .when(own, |d| d.bg(p.panel))
            .hover(|s| s.bg(p.fill))
            .when(marked, |d| {
                d.bg(p.selected).shadow(vec![ring(p.focus, 2., false)])
            })
            .on_click(cx.listener(move |this, _, window, cx| this.open(Some(shown), window, cx)))
            .tooltip(unless_covered(move |window, cx| {
                Tooltip::new(whole.clone()).build(window, cx)
            }))
            .child(
                div()
                    .h(width * SHAPE)
                    .rounded(px(CONTROL))
                    .overflow_hidden()
                    .child(picture),
            )
            .child(
                div()
                    .px(px(6.))
                    .pt(px(4.))
                    .child(
                        line()
                            .children(who)
                            .child(div().cut().medium().child(shot.name())),
                    )
                    .child(
                        line()
                            .text_color(p.text_2)
                            .children(sign)
                            .children(whose.map(|title| div().cut().flex_1().child(title)))
                            .when(place.at != 0, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .figures()
                                        .text_color(p.text_3)
                                        .child(clock(place.at, now())),
                                )
                            }),
                    ),
            );
        Some(tile)
    }
}

impl Render for Grid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.drawings += 1;
        }
        self.previews
            .update(cx, |cache, cx| cache.begin(View::Transcript, window, cx));
        let end = self.end();
        let at = -self.scroll.offset().y;
        // GPUI rounds the end, so the last frame can have stopped a little before it.
        let left = self.top.min(self.scroll.max_offset().y);
        if at != self.top && at != left {
            self.following = at >= end - px(1.);
        }
        self.scroll_to(if self.following { end } else { at });
        let (top, bottom) = (self.top, self.top + self.size.height);
        let first = self.lines.partition_point(|l| l.top + l.height <= top);
        let lines = self.lines[first..].iter().take_while(|l| l.top < bottom);
        let mark = self
            .mark()
            .filter(|_| self.focus.contains_focused(window, cx));
        let lines = lines.map(|line| {
            let row = div()
                .absolute()
                .top(line.top)
                .left(px(GAP))
                .right(px(GUTTER));
            match &line.what {
                What::Turn(turn) => row.children(self.head(*turn, cx)),
                What::Tiles(tiles) => {
                    let tiles = tiles.clone().map(|n| self.tile(n, mark == Some(n), cx));
                    row.flex().gap(px(GAP)).children(tiles.flatten())
                }
            }
        });
        let height = self.size.height.max(end + self.size.height);
        let lines = div().relative().w_full().h(height).children(lines);
        let (view, known) = (cx.weak_entity(), self.size);
        let measure = canvas(
            move |bounds: Bounds<Pixels>, _, cx| {
                if bounds.size != known {
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |this, cx| this.resize(bounds.size, cx));
                    });
                }
            },
            |_, _, _, _| {},
        );
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(measure.absolute().inset_0())
            .child(
                div()
                    .id("pictures")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(lines),
            )
            .vertical_scrollbar(&self.scroll)
    }
}
