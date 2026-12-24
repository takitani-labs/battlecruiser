use gpui::{
    App, BorderStyle, Bounds, Hsla, IntoElement, Pixels, SharedString, Styled as _,
    TransformationMatrix, canvas, fill, point, px, quad, size, transparent_black,
};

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
