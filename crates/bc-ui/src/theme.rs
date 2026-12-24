//! Every colour and font of the window, and their mapping onto gpui-component.

use gpui::{App, FontWeight, Global, Hsla, Styled, px, rgb, transparent_black};
use gpui_component::scroll::ScrollbarShow;
use gpui_component::theme::{Theme, ThemeColor, ThemeMode};

pub(crate) const UI_FONT: &str = "Inter";
pub(crate) const MONO_FONT: &str = "JetBrains Mono NL";
pub(crate) const STEP: f32 = 4.;
pub(crate) const CONTROL: f32 = 2. * STEP;
pub(crate) const CARD: f32 = 3. * STEP;
pub(crate) const GUTTER: f32 = 4. * STEP;
pub(crate) const COLUMN: f32 = 760.;

pub trait Type: Styled + Sized {
    fn t12(self) -> Self {
        self.text_size(px(12.)).line_height(px(16.))
    }
    fn t13(self) -> Self {
        self.text_size(px(13.)).line_height(px(20.))
    }
    fn t14(self) -> Self {
        self.text_size(px(14.)).line_height(px(20.))
    }
    fn prose(self) -> Self {
        self.text_size(px(15.)).line_height(px(24.))
    }
    fn t16(self) -> Self {
        self.text_size(px(16.)).line_height(px(24.)).bold()
    }
    fn heading(self) -> Self {
        self.text_size(px(22.)).line_height(px(32.)).bold()
    }
    fn mono(self) -> Self {
        self.font_family(MONO_FONT)
            .text_size(px(12.))
            .line_height(px(18.))
    }
    fn medium(self) -> Self {
        self.font_weight(FontWeight::MEDIUM)
    }
    fn bold(self) -> Self {
        self.font_weight(FontWeight::SEMIBOLD)
    }
    fn cut(self) -> Self {
        self.min_w_0().truncate()
    }
}
impl<T: Styled> Type for T {}

pub struct Palette {
    pub display: Hsla,
    pub sidebar: Hsla,
    pub well: Hsla,
    pub panel: Hsla,
    pub panel_hover: Hsla,
    pub raised: Hsla,
    pub raised_hover: Hsla,
    pub line: Hsla,
    pub line_strong: Hsla,
    pub scrim: Hsla,
    pub text: Hsla,
    pub text_2: Hsla,
    pub text_3: Hsla,
    pub primary: Hsla,
    pub on_primary: Hsla,
    pub focus: Hsla,
    pub selected: Hsla,
    pub selection: Hsla,
    pub ask: Hsla,
    pub fault: Hsla,
    pub fault_ground: Hsla,
    pub add: Hsla,
    pub add_ground: Hsla,
    pub add_word: Hsla,
    pub del: Hsla,
    pub del_ground: Hsla,
    pub del_word: Hsla,
    projects: [(Hsla, Hsla); 8],
}

impl Global for Palette {}

impl Palette {
    fn new(mode: ThemeMode) -> Self {
        let dark = mode.is_dark();
        let pair = |night, day| Hsla::from(rgb(if dark { night } else { day }));
        let focus = pair(0x77acff, 0x185cd5);
        let fault = pair(0xff908b, 0xae2927);
        let fault_ground = pair(0x361f20, 0xffedec);
        Self {
            display: pair(0x101010, 0xffffff),
            sidebar: pair(0x161616, 0xf8f8f8),
            well: pair(0x1a1a1a, 0xf6f6f6),
            panel: pair(0x222222, 0xeeeeee),
            panel_hover: pair(0x2c2c2c, 0xe6e6e6),
            raised: pair(0x242424, 0xffffff),
            raised_hover: pair(0x323232, 0xeaeaea),
            line: pair(0x343434, 0xdedede),
            line_strong: pair(0x838383, 0x808080),
            scrim: Hsla::from(rgb(0)).opacity(if dark { 0.57 } else { 0.30 }),
            text: pair(0xeeeeee, 0x191919),
            text_2: pair(0xbcbcbc, 0x505050),
            text_3: pair(0xa2a2a2, 0x606060),
            primary: pair(0x2e6fe5, 0x205fd7),
            on_primary: rgb(0xffffff).into(),
            focus,
            selected: pair(0x1d2c43, 0xe2edff),
            selection: focus.opacity(0.28),
            ask: pair(0xf1bd61, 0x885100),
            fault,
            fault_ground,
            add: pair(0x70d7ac, 0x076945),
            add_ground: pair(0x153124, 0xe1f6eb),
            add_word: pair(0x1d4631, 0xb7e9cd),
            del: fault,
            del_ground: fault_ground,
            del_word: pair(0x50272a, 0xffc9c6),
            projects: [
                (pair(0x99cefa, 0x225179), pair(0x203347, 0xdbeeff)),
                (pair(0xaedcaa, 0x385c2c), pair(0x253826, 0xe0f3da)),
                (pair(0xf3b694, 0x7b3c17), pair(0x422c21, 0xffe7d9)),
                (pair(0xd3bbfd, 0x604294), pair(0x342b47, 0xeee6ff)),
                (pair(0x8edbd4, 0x11615d), pair(0x193937, 0xd5f4f0)),
                (pair(0xf2b6cc, 0x8a3459), pair(0x412634, 0xffe4ef)),
                (pair(0xe0ce88, 0x675517), pair(0x393522, 0xf8f0ce)),
                (pair(0xc0ccda, 0x414f61), pair(0x2c333b, 0xe3e9f0)),
            ],
        }
    }

    pub(crate) fn project(&self, name: &str) -> (Hsla, Hsla) {
        let hash = name
            .bytes()
            .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
        self.projects[(hash ^ (hash >> 16)) as usize % self.projects.len()]
    }

    fn component_colors(&self, mode: ThemeMode) -> ThemeColor {
        let mut c = if mode.is_dark() {
            *ThemeColor::dark()
        } else {
            *ThemeColor::light()
        };
        c.background = self.display;
        c.foreground = self.text;
        c.muted = self.well;
        c.muted_foreground = self.text_3;
        c.accent = self.panel;
        c.accent_foreground = self.text;
        c.popover = self.raised;
        c.popover_foreground = self.text;
        c.border = self.line;
        c.input = self.line_strong;
        c.ring = self.focus;
        c.window_border = self.line;
        c.caret = self.text;
        c.selection = self.selection;
        c.scrollbar = transparent_black();
        c.scrollbar_thumb = self.line_strong;
        c.scrollbar_thumb_hover = self.text_2;
        c
    }
}

pub trait Themed {
    fn palette(&self) -> &Palette;
}

impl Themed for App {
    fn palette(&self) -> &Palette {
        self.global::<Palette>()
    }
}

/// The only way to change the mode. `Theme::change` brings gpui-component's own colours back, so ours go in after it.
pub fn apply(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    let palette = Palette::new(mode);
    let colors = palette.component_colors(mode);
    let theme = Theme::global_mut(cx);
    theme.tokens = (&colors).into();
    theme.colors = colors;
    theme.font_family = UI_FONT.into();
    theme.mono_font_family = MONO_FONT.into();
    theme.radius = px(CONTROL);
    theme.radius_lg = px(CARD);
    theme.shadow = false;
    // The other modes fade, which repaints for a second after every scroll.
    theme.scrollbar_show = ScrollbarShow::Always;
    cx.set_global(palette);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(a: Hsla, b: Hsla, minimum: f32) {
        fn linear(c: f32) -> f32 {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        let luminance = |c| {
            let c = gpui::Rgba::from(c);
            0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b) + 0.05
        };
        let ratio = luminance(a) / luminance(b);
        assert!(ratio.max(1. / ratio) >= minimum, "{a:?} on {b:?}");
    }

    #[test]
    fn contrast_in_both_modes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let p = Palette::new(mode);
            for ground in [
                p.display,
                p.sidebar,
                p.well,
                p.panel,
                p.panel_hover,
                p.raised,
                p.raised_hover,
                p.selected,
                p.add_ground,
                p.del_ground,
            ] {
                for text in [p.text, p.text_2, p.text_3] {
                    check(text, ground, 4.5);
                }
                for mark in [p.focus, p.line_strong, p.ask, p.fault, p.add] {
                    check(mark, ground, 3.);
                }
            }
            for (ink, bg) in p.projects {
                check(ink, bg, 4.5);
            }
            for bg in [p.panel, p.well, p.selected, p.panel_hover] {
                check(p.primary, bg, 3.);
            }
            check(p.on_primary, p.primary, 4.5);
            check(p.text, p.add_word, 4.5);
            check(p.text, p.del_word, 4.5);
            check(p.add, p.add_ground, 4.5);
            check(p.del, p.del_ground, 4.5);
        }
    }
}
