use crate::theme::{Palette, Themed as _};
use bc_proto::{Ask, Status};
use gpui::{
    AnyElement, App, BorderStyle, Bounds, Hsla, IntoElement as _, Styled as _, canvas, fill, point,
    px, quad, size, svg, transparent_black,
};

/// What a thread, a call or the daemon is up to. Each has one sign and one colour, wherever it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Approval,
    Question,
    Working,
    /// Something in the background.
    Background,
    /// Finished and not seen.
    Done,
    /// Held by a limit.
    Limit,
    Failed,
}

impl Mark {
    /// What went well or was stopped has none.
    pub fn of(status: Status) -> Option<Self> {
        match status {
            Status::Running => Some(Self::Working),
            Status::Failed => Some(Self::Failed),
            Status::Done | Status::Stopped => None,
        }
    }

    pub fn asks(ask: &Ask) -> Self {
        match ask {
            Ask::Approval { .. } => Self::Approval,
            Ask::Questions(_) => Self::Question,
        }
    }

    pub fn color(self, p: &Palette) -> Hsla {
        match self {
            Self::Approval | Self::Question => p.ask,
            Self::Working => p.working,
            Self::Background => p.background,
            Self::Done => p.done,
            Self::Limit => p.limit,
            Self::Failed => p.fault,
        }
    }
}

/// 14 px, and always beside a word.
pub fn mark(mark: Mark, cx: &App) -> AnyElement {
    let color = mark.color(cx.palette());
    let path = match mark {
        Mark::Approval => "bc/approval.svg",
        Mark::Question => "bc/question.svg",
        Mark::Failed => "bc/cross.svg",
        _ => return drawn(mark, color),
    };
    svg()
        .path(path)
        .size(px(14.))
        .flex_none()
        .text_color(color)
        .into_any_element()
}

fn drawn(mark: Mark, color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let part = |x: f32, y: f32, w: f32, h: f32| {
                Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h)))
            };
            let ring = |by: f32, stroke: f32| {
                let side = 14. - 2. * by;
                let (area, none) = (part(by, by, side, side), transparent_black());
                quad(
                    area,
                    px(side / 2.),
                    none,
                    px(stroke),
                    color,
                    BorderStyle::Solid,
                )
            };
            match mark {
                Mark::Working => window.paint_quad(ring(2., 2.)),
                Mark::Background => window.paint_quad(ring(3., 1.)),
                Mark::Limit => {
                    window.paint_quad(fill(part(4., 3., 2., 8.), color));
                    window.paint_quad(fill(part(8., 3., 2., 8.), color));
                }
                _ => window.paint_quad(fill(part(3., 3., 8., 8.), color).corner_radii(px(4.))),
            }
        },
    )
    .size(px(14.))
    .flex_none()
    .into_any_element()
}
