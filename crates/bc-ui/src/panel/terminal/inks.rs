//! With which colours a cell is drawn.

use crate::theme::Palette;
use bc_proto::terminal::{Color, Style};
use gpui::{Hsla, Rgba, rgb};
use std::sync::LazyLock;

/// Programs choose their colours for a ground that they do not know. This much contrast every text gets.
const LEAST: f32 = 3.;

pub struct Inks {
    pub ink: Rgba,
    /// `None` is that of the panel.
    pub ground: Option<Rgba>,
    pub line: Option<Rgba>,
}

pub fn inks(style: &Style, p: &Palette) -> Inks {
    let color = |color: Color, own: &[Hsla; 16]| match color {
        Color::Palette(n) => own
            .get(usize::from(n))
            .map_or_else(|| fixed(n), |c| (*c).into()),
        Color::Rgb(r, g, b) => exact([r, g, b]),
    };
    let mut ink = style.fore.map_or(p.text.into(), |c| color(c, &p.inks));
    let mut ground = style.back.map(|c| color(c, &p.grounds));
    if style.inverse {
        (ink, ground) = (ground.unwrap_or(p.display.into()), Some(ink));
    }
    if style.dim {
        ink = mix(ink, ground.unwrap_or(p.display.into()), 0.35);
    }
    let line = style.underline.and_then(|line| line.color);
    Inks {
        ink,
        ground,
        line: line.map(|c| color(c, &p.inks)),
    }
}

/// Red, green and blue.
pub fn bytes(color: Hsla) -> [u8; 3] {
    let color = Rgba::from(color);
    [color.r, color.g, color.b].map(|part| (part * 255.).round() as u8)
}

pub fn exact([r, g, b]: [u8; 3]) -> Rgba {
    rgb(u32::from_be_bytes([0, r, g, b]))
}

/// Those that are the same in every terminal: a cube of 6 by 6 by 6, and 24 greys.
fn fixed(n: u8) -> Rgba {
    let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
    exact(match n {
        232.. => [8 + 10 * (n - 232); 3],
        _ => {
            let n = n.saturating_sub(16);
            [level(n / 36), level(n / 6 % 6), level(n % 6)]
        }
    })
}

fn mix(a: Rgba, b: Rgba, much: f32) -> Rgba {
    let mix = |a: f32, b: f32| a + (b - a) * much;
    Rgba {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
        a: 1.,
    }
}

/// As light as people see it.
fn light(c: Rgba) -> f32 {
    static LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let linear = |c: f32| LINEAR[usize::from((c * 255. + 0.5) as u8)];
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b) + 0.05
}

/// The ink, or one like it that is far enough from the ground.
pub fn readable(ink: Rgba, ground: Rgba) -> Rgba {
    let behind = light(ground);
    let enough = |ink: &Rgba| {
        let ratio = light(*ink) / behind;
        ratio.max(1. / ratio) >= LEAST
    };
    // Black and white are equally far from this one.
    let away = if behind > 0.229 {
        rgb(0)
    } else {
        rgb(0xffffff)
    };
    let steps = (0..10).map(|step| mix(ink, away, step as f32 / 10.));
    steps.into_iter().find(enough).unwrap_or(away)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_component::theme::ThemeMode;

    fn ratio(a: Rgba, b: Rgba) -> f32 {
        let ratio = light(a) / light(b);
        ratio.max(1. / ratio)
    }

    fn style(fore: Option<Color>, back: Option<Color>) -> Style {
        Style {
            fore,
            back,
            ..Style::default()
        }
    }

    #[test]
    fn colours_are_those_of_xterm() {
        for (n, color) in [
            (16, 0x000000),
            (21, 0x0000ff),
            (67, 0x5f87af),
            (196, 0xff0000),
        ] {
            assert_eq!(fixed(n), rgb(color), "{n}");
        }
        for (n, color) in [
            (231, 0xffffff),
            (232, 0x080808),
            (244, 0x808080),
            (255, 0xeeeeee),
        ] {
            assert_eq!(fixed(n), rgb(color), "{n}");
        }
        let p = Palette::new(ThemeMode::Dark);
        let orange = inks(&style(Some(Color::Rgb(255, 128, 1)), None), &p);
        assert_eq!((orange.ink, orange.ground), (rgb(0xff8001), None));
    }

    #[test]
    fn every_text_can_be_read_on_every_ground() {
        let some = |n| Some(Color::Palette(n));
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let p = Palette::new(mode);
            let display = Rgba::from(p.display);
            for back in std::iter::once(None).chain((0..=255).map(some)) {
                for fore in std::iter::once(None).chain((0..=255).map(some)) {
                    for (dim, inverse) in [(false, false), (true, false), (false, true)] {
                        let inks = inks(
                            &Style {
                                dim,
                                inverse,
                                ..style(fore, back)
                            },
                            &p,
                        );
                        let ground = inks.ground.unwrap_or(display);
                        let ink = readable(inks.ink, ground);
                        assert!(ratio(ink, ground) >= LEAST, "{fore:?} on {back:?}");
                    }
                }
            }
            // What can be read already stays as it is.
            for n in 0..16 {
                let ink = inks(&style(some(n), None), &p).ink;
                assert_eq!(readable(ink, display), ink);
            }
        }
    }

    #[test]
    fn inverse_exchanges_the_two_and_dim_is_between_them() {
        let p = Palette::new(ThemeMode::Dark);
        let (text, display) = (Rgba::from(p.text), Rgba::from(p.display));
        let inverse = Style {
            inverse: true,
            ..Style::default()
        };
        let plain = inks(&inverse, &p);
        assert_eq!((plain.ink, plain.ground), (display, Some(text)));
        let both = Style {
            inverse: true,
            ..style(Some(Color::Palette(2)), Some(Color::Rgb(1, 2, 3)))
        };
        let both = inks(&both, &p);
        assert_eq!(
            (both.ink, both.ground),
            (rgb(0x010203), Some(p.inks[2].into()))
        );
        let dim = inks(
            &Style {
                dim: true,
                ..Style::default()
            },
            &p,
        )
        .ink;
        assert!(light(display) < light(dim) && light(dim) < light(text));
    }
}
