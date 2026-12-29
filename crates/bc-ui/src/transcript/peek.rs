//! Links under the pointer and pictures of closed calls.

use super::Transcript;
use super::draw::room;
use super::links::Link;
use super::rows::{Key, Kind};
use crate::format::count;
use crate::previews::{View, words};
use crate::theme::{code_advance, code_line};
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
    Address(usize, Bounds<Pixels>),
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
            Self::Address(_, row) | Self::Keyboard(row) => {
                let (below, above) = (row.bottom() + px(4.), row.top() - px(4.) - of.height);
                let y = if below <= end.height { below } else { above };
                let x = if matches!(self, Self::Keyboard(_)) {
                    row.left() + px(40.)
                } else {
                    row.left()
                };
                (x, y)
            }
        };
        point(x.min(end.width).max(MARGIN), y.min(end.height).max(MARGIN))
    }
}

impl Transcript {
    /// The row to show something of.
    fn rested_on(&self, window: &Window) -> Option<(Key, By)> {
        if let Some(hit) = &self.link {
            return Some((hit.key, By::Address(hit.start, hit.lines?)));
        }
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
            && !matches!((peek.by, by), (By::Address(i, _), By::Address(j, _)) if i != j)
        {
            if !matches!(by, By::Pointer(_)) && peek.by != by {
                peek.by = by;
                if peek.shown {
                    cx.notify();
                }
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
        if let By::Address(_, line) = peek.by {
            let hit = self.link.as_ref()?;
            let address = match &hit.link {
                Link::Web(url) => url.clone(),
                Link::File(named) => {
                    let mut path = crate::format::short_path(&named.path);
                    if let Some((first, last)) = named.lines {
                        path.push_str(&format!(":{first}"));
                        if last != first {
                            path.push_str(&format!("-{last}"));
                        }
                    }
                    path.into()
                }
                Link::Picture(_) => return None,
            };
            let window_size = window.viewport_size();
            let width = (window_size.width - MARGIN * 2.).min(px(480.));
            let room = ((width - px(10.)) / px(code_advance())) as usize;
            let height = line.top().max(window_size.height - line.bottom()) - MARGIN - px(14.);
            let rows = (height / px(code_line())) as usize;
            let (label, columns, lines) = wrap(&address, room.max(1), rows.max(1));
            let all = size(
                px(columns as f32 * code_advance() + 10.),
                px(lines as f32 * code_line() + 10.),
            );
            let at = peek.by.place(all, window_size);
            let content = div()
                .debug_selector(|| format!("link {address}"))
                .code()
                .max_w(width - px(10.))
                .whitespace_nowrap()
                .child(label);
            let address = floating(at, content, cx);
            // The notes of a version are in a dialog, which would cover it.
            return Some(if self.web_only {
                address.with_priority(3)
            } else {
                address
            });
        }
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

fn wrap(address: &str, room: usize, rows: usize) -> (String, usize, usize) {
    use unicode_width::UnicodeWidthChar as _;
    let mut label = String::new();
    let (mut column, mut widest, mut lines) = (0, 0, 1);
    let total = address.chars().count();
    let mut shown = 0;
    for c in address.chars().take(1000) {
        let width = c.width().unwrap_or(0);
        if column > 0 && column + width > room {
            if lines == rows {
                break;
            }
            label.push('\n');
            lines += 1;
            column = 0;
        }
        label.push(c);
        shown += 1;
        column += width;
        widest = widest.max(column);
    }
    if shown < total {
        if lines < rows {
            label.push('\n');
            lines += 1;
            column = 0;
        }
        // On a small window the line under the pointer can leave less room than 1,000 characters need.
        loop {
            let n = total - shown;
            let more = if n == 1 {
                "... (1 more character)".to_owned()
            } else {
                format!("... ({n} more characters)")
            };
            if column + more.len() <= room || column == 0 {
                widest = widest.max(column + more.len());
                label.push_str(&more);
                break;
            }
            let Some(last) = label.pop() else { break };
            column -= last.width().unwrap_or(0);
            shown -= 1;
        }
    }
    (label, widest, lines)
}

#[test]
fn long_destinations_wrap_and_count_the_omitted_characters() {
    let address = "界ab".repeat(400);
    let (label, width, lines) = wrap(&address, 65, 40);
    assert!(width <= 65 && lines > 1);
    assert_eq!(label.lines().count(), lines);
    let shown = address.chars().take(1000).collect::<String>();
    assert_eq!(
        label.replace('\n', ""),
        format!("{shown}... (200 more characters)")
    );
}

#[test]
fn the_box_fits_above_or_below_all_visible_lines_and_stays_inside_the_edges() {
    let window = size(px(500.), px(400.));
    let of = size(px(478.), px(100.));
    for y in [10., 240.] {
        let line = Bounds::new(point(px(499.), px(y)), size(px(0.), px(96.)));
        let at = By::Address(0, line).place(of, window);
        let b = Bounds::new(at, of);
        assert!(b.left() >= MARGIN && b.right() <= window.width - MARGIN);
        assert!(b.top() >= MARGIN && b.bottom() <= window.height - MARGIN);
        if y < 50. {
            assert_eq!(b.top(), line.bottom() + px(4.));
        } else {
            assert_eq!(b.bottom(), line.top() - px(4.));
        }
    }
    let (label, width, lines) = wrap(&"x".repeat(1000), 60, 6);
    assert!(width <= 60 && lines <= 6);
    let shown = label.matches('x').count();
    assert!(label.ends_with(&format!("({} more characters)", 1000 - shown)));
}
