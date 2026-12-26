//! The pictures of a closed call: beside the pointer that rests on it, or below it while the keyboard is on it.

use super::Transcript;
use super::draw::room;
use super::rows::{Key, Kind};
use crate::format::count;
use crate::previews::{View, words};
use crate::widgets::{Type as _, floating};
use gpui::{
    App, Bounds, Context, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _,
    Pixels, Point, Size, Styled as _, Task, Window, div, point, px, size,
};
use std::time::Duration;

/// Whoever only crosses the conversation sees nothing pop up. From one row to the next there is no wait.
const REST: Duration = Duration::from_millis(150);
const MARGIN: Pixels = px(8.);
/// The line below the first of several, and the words in the place of one that is not kept.
const MORE: f32 = 24.;
const WORDS: (f32, f32) = (240., 80.);

pub(super) struct Peek {
    key: Key,
    by: By,
    shown: bool,
    _rest: Option<Task<()>>,
}

#[derive(Clone, Copy, PartialEq)]
enum By {
    /// Where it came onto the row.
    Pointer(Point<Pixels>),
    Keyboard(Bounds<Pixels>),
}

impl By {
    /// It covers neither the pointer nor the row.
    fn place(self, of: Size<Pixels>, window: Size<Pixels>) -> Point<Pixels> {
        let end = window - of - size(MARGIN, MARGIN);
        let (x, y) = match self {
            Self::Pointer(at) => {
                let (right, left) = (at.x + px(20.), at.x - px(20.) - of.width);
                let x = if right <= end.width { right } else { left };
                (x, at.y - of.height / 2.)
            }
            Self::Keyboard(row) => {
                let (below, above) = (row.bottom() + px(4.), row.top() - px(4.) - of.height);
                let y = if below <= end.height { below } else { above };
                (row.left() + px(40.), y)
            }
        };
        point(x.min(end.width).max(MARGIN), y.min(end.height).max(MARGIN))
    }
}

impl Transcript {
    /// The row to show something of.
    fn rested_on(&self, window: &Window) -> Option<(Key, By)> {
        let keyboard = window.last_input_was_keyboard();
        let key = match keyboard {
            true => self.cursor.filter(|_| self.focus.is_focused(window))?,
            false => self.hovered?,
        };
        let ix = self.index(key)?;
        let there = matches!(&self.rows[ix].kind,
            Kind::Call { looks, inside: None, .. } if !looks.is_empty());
        let closed = !self.model.open.contains(&key);
        if !there || !closed || self.selection.is_dragged() || !window.is_window_active() {
            return None;
        }
        let by = match keyboard {
            true => By::Keyboard(self.list.bounds_for_item(ix)?),
            false => By::Pointer(window.mouse_position()),
        };
        Some((key, by))
    }

    /// After each frame and each move of the pointer.
    pub(super) fn peek(&mut self, window: &Window, cx: &mut Context<Self>) {
        let next = self.rested_on(window);
        if let (Some(peek), Some((key, by))) = (&mut self.peek, next)
            && peek.key == key
        {
            if matches!(by, By::Keyboard(_)) && peek.by != by {
                peek.by = by;
                cx.notify();
            }
            return;
        }
        let shown = self.peek.take().is_some_and(|peek| peek.shown);
        if shown {
            cx.notify();
        }
        self.peek = next.map(|(key, by)| Peek {
            key,
            by,
            shown,
            _rest: (!shown).then(|| {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(REST).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(peek) = &mut this.peek {
                            peek.shown = true;
                            cx.notify();
                        }
                    });
                })
            }),
        });
    }

    pub(super) fn peeked(&self, window: &Window, cx: &App) -> Option<impl IntoElement> {
        let peek = self.peek.as_ref().filter(|peek| peek.shown)?;
        let row = &self.rows[self.index(peek.key)?];
        let Kind::Call { looks, .. } = &row.kind else {
            return None;
        };
        let (first, others) = looks.split_first()?;
        let kept = first.kept.as_ref();
        let (width, height) = kept.map_or(WORDS, room);
        let picture = div().w(px(width)).h(px(height)).child(match kept {
            Ok(picture) => {
                let previews = self.previews.read(cx);
                previews.show(
                    View::Transcript,
                    (*picture).into(),
                    ObjectFit::ScaleDown,
                    cx,
                )
            }
            Err(why) => words(why.clone(), cx),
        });
        let more = (!others.is_empty()).then(|| {
            let more = div().h(px(MORE)).px(px(4.)).flex().items_center().t12();
            more.child(format!("and {} more", count(others.len() as u64)))
        });
        // With its padding and its border.
        let around = 10. + if more.is_some() { MORE } else { 0. };
        let all = size(px(width + 10.), px(height + around));
        let at = peek.by.place(all, window.viewport_size());
        let content = div().debug_selector(|| "peek".into()).child(picture);
        Some(floating(at, content.children(more), cx))
    }
}
