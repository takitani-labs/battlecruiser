use crate::theme::{CONTROL, Themed as _};
use gpui::{App, Bounds, IntoElement, Pixels, Styled as _, canvas, fill, point, px, size};
use qrcodegen::{QrCode, QrCodeEcc};

/// A camera needs this much light around it.
const MARGIN: i32 = 4;

/// The dark squares of a QR code, those that touch each other in a row as one.
#[derive(Clone, PartialEq)]
pub(super) struct Qr {
    /// With the light around it, in squares.
    pub side: i32,
    pub dark: Vec<Run>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Run {
    pub x: i32,
    pub y: i32,
    pub length: i32,
}

impl Qr {
    /// `None` when that is more than one can hold.
    pub fn new(text: &str) -> Option<Self> {
        let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
        let mut dark: Vec<Run> = vec![];
        for y in 0..code.size() {
            for x in 0..code.size() {
                if !code.get_module(x, y) {
                    continue;
                }
                let (x, y) = (x + MARGIN, y + MARGIN);
                match dark.last_mut() {
                    Some(run) if run.y == y && run.x + run.length == x => run.length += 1,
                    _ => dark.push(Run { x, y, length: 1 }),
                }
            }
        }
        let side = code.size() + 2 * MARGIN;
        Some(Self { side, dark })
    }

    /// `square` is the width of one, a whole number of pixels of the screen.
    pub fn draw(&self, square: Pixels, cx: &App) -> impl IntoElement + use<> {
        let p = cx.palette();
        let (ink, ground) = (p.scan, p.scan_ground);
        let dark = self.dark.clone();
        let side = square * self.side as f32;
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                window.paint_quad(fill(bounds, ground).corner_radii(px(CONTROL)));
                for run in &dark {
                    let at = point(square * run.x as f32, square * run.y as f32);
                    let area = size(square * run.length as f32, square);
                    window.paint_quad(fill(Bounds::new(bounds.origin + at, area), ink));
                }
            },
        )
        .size(side)
        .flex_none()
    }
}
