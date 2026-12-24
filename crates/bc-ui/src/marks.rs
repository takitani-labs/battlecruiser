//! Account flags and state marks. Each is one element made of quads or one sprite: a path would split the render pass.

use crate::theme::Themed as _;
use bc_proto::AccountId;
use gpui::{
    App, BorderStyle, Bounds, Hsla, IntoElement, Pixels, SharedString, Styled as _,
    TransformationMatrix, canvas, fill, point, px, quad, size, transparent_black,
};

/// In sixteenths of the side: x, y, width, height.
type Quads = &'static [(f32, f32, f32, f32)];

enum Pattern {
    Quads(Quads),
    Sprite(&'static str),
}

/// None of these can be read as a control or as a thread state.
const PATTERNS: [Pattern; 12] = [
    Pattern::Quads(&[(0., 0., 8., 16.)]),
    Pattern::Sprite("bc/flag-diagonal.svg"),
    Pattern::Quads(&[(0., 0., 8., 8.), (8., 8., 8., 8.)]),
    Pattern::Quads(&[(0., 5., 16., 6.)]),
    Pattern::Quads(&[(6., 0., 4., 16.), (0., 6., 6., 4.), (10., 6., 6., 4.)]),
    Pattern::Quads(&[(5., 0., 6., 16.)]),
    Pattern::Quads(&[(0., 0., 8., 8.)]),
    Pattern::Quads(&[(0., 0., 16., 8.)]),
    Pattern::Sprite("bc/flag-chequer.svg"),
    Pattern::Quads(&[(0., 0., 16., 5.), (0., 5., 5., 11.)]),
    Pattern::Sprite("bc/flag-sinister.svg"),
    Pattern::Quads(&[(0., 2., 16., 4.), (0., 10., 16., 4.)]),
];

/// Seven hues and twelve patterns have no common factor, so 84 accounts pass before a flag repeats.
pub(crate) fn slot(account: AccountId) -> usize {
    usize::try_from(account.0.saturating_sub(1)).unwrap_or(0)
}

/// 16 px in lists. 32 px where it stands on its own tint, or the second tone is lost.
pub fn flag(account: AccountId, side: Pixels, cx: &App) -> impl IntoElement + use<> {
    let tone = cx.palette().tone(account);
    let pattern = &PATTERNS[slot(account) % PATTERNS.len()];
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            window.paint_quad(fill(bounds, tone.tint));
            match pattern {
                Pattern::Quads(quads) => {
                    let unit = bounds.size.width / 16.;
                    for (x, y, w, h) in *quads {
                        let at = bounds.origin + point(unit * *x, unit * *y);
                        let area = Bounds::new(at, size(unit * *w, unit * *h));
                        window.paint_quad(fill(area, tone.solid));
                    }
                }
                Pattern::Sprite(path) => sprite(path, bounds, tone.solid, window, cx),
            }
        },
    )
    .size(side)
    .flex_none()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Working.
    Ring,
    /// Something in the background.
    ThinRing,
    /// Finished and not seen.
    Disc,
    /// Held by a limit.
    Bars,
    /// Failed.
    Cross,
}

/// 12 px, and always beside a word.
pub fn mark(mark: Mark, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let inset = |by: f32| {
                let side = px(12. - 2. * by);
                Bounds::new(bounds.origin + point(px(by), px(by)), size(side, side))
            };
            let ring = |by: f32, stroke: f32| {
                let radius = px(6. - by);
                let none = transparent_black();
                quad(
                    inset(by),
                    radius,
                    none,
                    px(stroke),
                    color,
                    BorderStyle::Solid,
                )
            };
            match mark {
                Mark::Ring => window.paint_quad(ring(1., 2.)),
                Mark::ThinRing => window.paint_quad(ring(2., 1.)),
                Mark::Disc => window.paint_quad(fill(inset(2.), color).corner_radii(px(4.))),
                Mark::Bars => {
                    for x in [3., 7.] {
                        let at = bounds.origin + point(px(x), px(2.));
                        window.paint_quad(fill(Bounds::new(at, size(px(2.), px(8.))), color));
                    }
                }
                Mark::Cross => sprite("bc/cross.svg", bounds, color, window, cx),
            }
        },
    )
    .size(px(12.))
    .flex_none()
}

fn sprite(
    path: &'static str,
    at: Bounds<Pixels>,
    color: Hsla,
    window: &mut gpui::Window,
    cx: &App,
) {
    let path = SharedString::from(path);
    // It fails only while the device is lost, and then the next frame paints it.
    let _ = window.paint_svg(at, path, None, TransformationMatrix::unit(), color, cx);
}
