//! Every colour, font, size and radius of the window, and their mapping onto gpui-component.

mod omarchy;
mod scheme;

use gpui::{
    App, FontFeatures, FontWeight, Global, Hsla, SharedString, Styled, font, px, rgb,
    transparent_black,
};
use gpui_component::scroll::ScrollbarShow;
use gpui_component::theme::{Theme, ThemeColor, ThemeMode};
pub use omarchy::follow as follow_omarchy;
pub(crate) use omarchy::is_there as is_omarchy;
pub(crate) use scheme::Scheme;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;

pub(crate) const UI_FONT: &str = "Inter";
pub(crate) const MONO_FONT: &str = "JetBrains Mono NL";
/// The radius of a small mark in a control, of a control, and of a card.
pub(crate) const SMALL: f32 = 4.;
pub(crate) const CONTROL: f32 = 8.;
pub(crate) const CARD: f32 = 12.;
/// The height of a button, a field and a row in a list, and of what is smaller: a chip, a round button.
pub(crate) const HEIGHT: f32 = 32.;
pub(crate) const LOW: f32 = 28.;
/// What the scroll bar of a list needs beside the rows.
pub(crate) const GUTTER: f32 = 16.;
/// The bars at the top and the bottom of the window.
pub(crate) const BAR: f32 = 48.;
pub(crate) const SIDEBAR: f32 = 304.;
/// How much of the window the conversation takes at most.
#[derive(Serialize, Deserialize, Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum Width {
    #[default]
    Standard,
    Wide,
    Full,
}

impl Global for Width {}

impl Width {
    pub const ALL: [Self; 3] = [Self::Standard, Self::Wide, Self::Full];

    pub fn name(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Wide => "Wide",
            Self::Full => "Full",
        }
    }

    pub fn most(self) -> f32 {
        match self {
            Self::Standard => 760.,
            Self::Wide => 1100.,
            // More than any window has.
            Self::Full => 100_000.,
        }
    }
}

/// The width of the conversation, if there is room.
pub(crate) fn column(cx: &App) -> f32 {
    cx.try_global::<Width>().copied().unwrap_or_default().most()
}
/// How a message from the person stands in the conversation.
#[derive(Serialize, Deserialize, Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum Messages {
    #[default]
    Bubble,
    Full,
}

impl Global for Messages {}

impl Messages {
    pub const ALL: [Self; 2] = [Self::Bubble, Self::Full];

    pub fn name(self) -> &'static str {
        match self {
            Self::Bubble => "Bubble",
            Self::Full => "Full width",
        }
    }

    pub fn now(cx: &App) -> Self {
        cx.try_global().copied().unwrap_or_default()
    }
}
/// The width of the centered composer for a new thread.
pub(crate) const NEW_COLUMN: f32 = 840.;
/// In a window with less, the sidebar floats and what stands in two columns stands in one.
pub(crate) const NARROW: f32 = 860.;
/// What a list that opens over the window leaves free above and below it.
pub(crate) const AROUND: f32 = 180.;

/// The size of prose, and the least and the most that a person can choose.
pub(crate) const PROSE: u8 = 15;
const SIZES: (u8, u8) = (11, 22);

/// What the person chose. No name stands for our own font. The size is that of prose, and code follows it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct Fonts {
    pub text: Option<SharedString>,
    pub code: Option<SharedString>,
    pub size: u8,
}

impl Default for Fonts {
    fn default() -> Self {
        Self {
            text: None,
            code: None,
            size: PROSE,
        }
    }
}

impl Fonts {
    /// `None` where it ends.
    pub fn step(&self, up: bool) -> Option<u8> {
        let size = if up {
            self.size.saturating_add(1)
        } else {
            self.size.saturating_sub(1)
        };
        (SIZES.0..=SIZES.1).contains(&size).then_some(size)
    }
}

/// The fonts in use.
struct Face {
    text: SharedString,
    code: SharedString,
    scale: f32,
    /// How wide each letter of code is, as a part of its size.
    advance: f32,
    /// Goes up with every change.
    version: usize,
}

// Only the thread of the window draws. Much that needs them has no `App` at hand, like `Type` and the scroll bars.
thread_local!(static FACE: RefCell<Face> = const {
    RefCell::new(Face {
        text: SharedString::new_static(UI_FONT),
        code: SharedString::new_static(MONO_FONT),
        scale: 1.,
        advance: 0.6,
        version: 0,
    })
});

/// A font that is gone since it was chosen is as if nobody chose one. The caller refreshes the windows.
pub(crate) fn set_fonts(fonts: &mut Fonts, cx: &mut App) {
    if fonts.text.is_some() || fonts.code.is_some() {
        let names = cx.text_system().all_font_names();
        for choice in [&mut fonts.text, &mut fonts.code] {
            choice.take_if(|name| !names.iter().any(|n| n == name.as_ref()));
        }
    }
    fonts.size = fonts.size.clamp(SIZES.0, SIZES.1);
    let text = fonts.text.clone().unwrap_or(UI_FONT.into());
    let code = fonts.code.clone().unwrap_or(MONO_FONT.into());
    let advance = widths(&code, cx).map_or(0.6, |[width, _]| width);
    let theme = Theme::global_mut(cx);
    theme.font_family = text.clone();
    theme.mono_font_family = code.clone();
    FACE.with_borrow_mut(|face| {
        *face = Face {
            text,
            code,
            scale: f32::from(fonts.size) / f32::from(PROSE),
            advance,
            version: face.version + 1,
        }
    });
}

/// Of a digit and of a narrow letter, as parts of the size.
fn widths(name: &SharedString, cx: &App) -> Option<[f32; 2]> {
    let system = cx.text_system();
    let id = system.resolve_font(&font(name.clone()));
    let width = |c| Some(system.advance(id, px(1.), c).ok()?.width.into());
    Some([width('0')?, width('i')?])
}

/// Whether code can stand in columns with it.
pub(crate) fn is_even(name: &SharedString, cx: &App) -> bool {
    widths(name, cx).is_some_and(|[a, b]| a > 0. && (a - b).abs() < 0.001)
}

pub(crate) fn text_font() -> SharedString {
    FACE.with_borrow(|face| face.text.clone())
}
pub(crate) fn code_font() -> SharedString {
    FACE.with_borrow(|face| face.code.clone())
}
/// For what keeps something it measured.
pub(crate) fn fonts_version() -> usize {
    FACE.with_borrow(|face| face.version)
}
/// A size in the conversation, in code or in the terminal, which grow with the text.
pub(crate) fn scaled(size: f32) -> f32 {
    size * FACE.with_borrow(|face| face.scale)
}
/// The height of a line there. Whole pixels, so that lines below each other leave no seam.
pub(crate) fn tall(height: f32) -> f32 {
    scaled(height).round()
}
/// How wide each letter of code of this size is.
pub(crate) fn letter(size: f32) -> f32 {
    scaled(size) * FACE.with_borrow(|face| face.advance)
}
pub(crate) fn code_size() -> f32 {
    scaled(12.)
}
pub(crate) fn code_line() -> f32 {
    tall(18.)
}
pub(crate) fn code_advance() -> f32 {
    letter(12.)
}
/// The least width of an age at the end of a row, so that they stand in a column.
pub(crate) const AGE: f32 = 30.;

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
        self.read(f32::from(PROSE), 24.)
    }
    fn t16(self) -> Self {
        self.text_size(px(16.)).line_height(px(24.)).bold()
    }
    fn heading(self) -> Self {
        self.text_size(px(22.)).line_height(px(32.)).bold()
    }
    fn mono(self) -> Self {
        self.font_family(code_font())
            .text_size(px(12.))
            .line_height(px(18.))
    }
    /// Text that grows with the size that the person chose.
    fn read(self, size: f32, line: f32) -> Self {
        self.text_size(px(scaled(size))).line_height(px(tall(line)))
    }
    fn read12(self) -> Self {
        self.read(12., 16.)
    }
    fn read13(self) -> Self {
        self.read(13., 20.)
    }
    fn read14(self) -> Self {
        self.read(14., 20.)
    }
    /// `mono` that grows too.
    fn code(self) -> Self {
        self.mono().read(12., 18.)
    }
    fn medium(self) -> Self {
        self.font_weight(FontWeight::MEDIUM)
    }
    fn bold(self) -> Self {
        self.font_weight(FontWeight::SEMIBOLD)
    }
    /// For numbers that tick or stand in a column. In Inter it widens the hyphen too, so it is not for words.
    fn figures(self) -> Self {
        self.font_features(FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])))
    }
    /// One line that ends in an ellipsis when there is no room.
    fn cut(self) -> Self {
        self.min_w_0().truncate()
    }
}
impl<T: Styled> Type for T {}

pub struct Palette {
    pub(crate) scheme: Scheme,
    pub desktop: ThemeMode,
    pub sidebar: Hsla,
    /// Under the conversation.
    pub display: Hsla,
    /// Behind a block of code, output or a key cap.
    pub well: Hsla,
    /// Links, calls, programs and keys.
    pub link: Hsla,
    /// Inline code, paths and strings.
    pub name: Hsla,
    /// Strong words, numbers, constants and shell variables.
    pub strong: Hsla,
    /// Headings, keywords, the command prompt and effort.
    pub title: Hsla,
    /// List marks, shell operators and the branch.
    pub point: Hsla,
    /// Types, attributes and the model.
    pub sort: Hsla,
    /// Options of a command.
    pub option: Hsla,
    /// Behind a message from the person.
    pub mine: Hsla,
    /// A card in the conversation.
    pub panel: Hsla,
    /// What floats: the composer, popovers, dialogs.
    pub raised: Hsla,
    /// A control at rest, and a row under the pointer.
    pub fill: Hsla,
    pub fill_hover: Hsla,
    pub selected: Hsla,
    pub line: Hsla,
    /// The edge of a control that has no other sign.
    pub edge: Hsla,
    pub thumb: Hsla,
    pub scrim: Hsla,
    pub text: Hsla,
    pub text_2: Hsla,
    pub text_3: Hsla,
    pub focus: Hsla,
    pub primary: Hsla,
    pub primary_hover: Hsla,
    pub primary_press: Hsla,
    pub on_primary: Hsla,
    /// On `primary_press`, for a key that does nothing at the moment.
    pub on_primary_2: Hsla,
    /// Behind selected text.
    pub selection: Hsla,
    /// Behind the words that somebody looks for, and behind those where they are.
    pub found: Hsla,
    pub found_here: Hsla,
    pub ask: Hsla,
    pub working: Hsla,
    pub background: Hsla,
    pub done: Hsla,
    pub limit: Hsla,
    pub fault: Hsla,
    pub fault_ground: Hsla,
    pub add: Hsla,
    pub add_ground: Hsla,
    pub add_word: Hsla,
    pub del: Hsla,
    pub del_ground: Hsla,
    pub del_word: Hsla,
    /// What a camera reads. It expects dark on light, whatever the mode is.
    pub scan: Hsla,
    pub scan_ground: Hsla,
    projects: [(Hsla, Hsla); TINTS],
    /// The sixteen colours of a terminal as inks on `display`, and as grounds.
    pub inks: [Hsla; 16],
    pub grounds: [Hsla; 16],
}

/// How many colours there are for projects.
pub(crate) const TINTS: usize = 8;

impl Global for Palette {}

impl Palette {
    pub(crate) fn new(mode: ThemeMode) -> Self {
        let dark = mode.is_dark();
        let pair = |night, day| Hsla::from(rgb(if dark { night } else { day }));
        let focus = pair(0x7aa2f7, 0x185cd5);
        let text_3 = pair(0x9ca3b9, 0x5c5c5c);
        let green = pair(0x70d7ac, 0x076945);
        let red = pair(0xff908b, 0xae2927);
        Self {
            scheme: Scheme::System,
            desktop: mode,
            sidebar: pair(0x08090d, 0xf8f8f8),
            display: pair(0x0d0e13, 0xffffff),
            well: pair(0x14161d, 0xf6f6f6),
            link: pair(0x7aa2f7, 0x1550b8),
            name: pair(0xa3d78f, 0x2c651d),
            strong: pair(0xffbe98, 0x8f3f0c),
            title: pair(0xc8a9ff, 0x6a3bb0),
            point: pair(0x6fd3c3, 0x0a635b),
            sort: pair(0xe8cf85, 0x6a5200),
            option: pair(0xeaa4cf, 0x9c3056),
            mine: pair(0x15203c, 0xe8f0ff),
            panel: pair(0x1a1c25, 0xeeeeee),
            raised: pair(0x1a1c25, 0xffffff),
            fill: pair(0x252833, 0xe6e6e6),
            fill_hover: pair(0x31343f, 0xdadada),
            selected: pair(0x1a2645, 0xe2edff),
            line: pair(0x292c37, 0xdedede),
            edge: pair(0x7d8296, 0x808080),
            thumb: pair(0x686e83, 0x888888),
            scrim: pair(0x07080c, 0x000000).opacity(if dark { 0.60 } else { 0.30 }),
            text: pair(0xdde2f1, 0x191919),
            text_2: pair(0xaeb5ca, 0x505050),
            text_3,
            focus,
            primary: pair(0x3a70e2, 0x205fd7),
            primary_hover: pair(0x2f61cc, 0x1d56c2),
            primary_press: pair(0x2b59bd, 0x1a4eb0),
            on_primary: rgb(0xffffff).into(),
            on_primary_2: pair(0xccd9f8, 0xb4c8f0),
            selection: pair(0x1c3064, 0xc5ddff),
            found: pair(0x443912, 0xffdd55),
            found_here: pair(0x7a4a08, 0xffb84d),
            ask: pair(0xf1bd61, 0x885100),
            working: pair(0x7dcfff, 0x0b6280),
            background: text_3,
            done: green,
            limit: pair(0xc6afff, 0x6741a6),
            fault: red,
            fault_ground: pair(0x301b25, 0xffedec),
            add: green,
            add_ground: pair(0x0f2a24, 0xe1f6eb),
            add_word: pair(0x163f37, 0xb7e9cd),
            del: red,
            del_ground: pair(0x351c26, 0xffedec),
            del_word: pair(0x552338, 0xffc9c6),
            scan: rgb(0x000000).into(),
            scan_ground: rgb(0xffffff).into(),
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
            inks: [
                pair(0x8d92a5, 0x191919),
                pair(0xff908b, 0xae2927),
                pair(0x70d7ac, 0x076945),
                pair(0xf1bd61, 0x885100),
                pair(0x7aa2f7, 0x185cd5),
                pair(0xd9a5f3, 0x8b2f9c),
                pair(0x6fd3e3, 0x0b6280),
                pair(0xcfd3de, 0x5c5c5c),
                pair(0x9ba1b4, 0x606060),
                pair(0xffb0ac, 0xc22a28),
                pair(0x9be8c8, 0x0a7a50),
                pair(0xf9d694, 0x965a00),
                pair(0xa3bffc, 0x2a63d9),
                pair(0xe8c6fa, 0x9a3dac),
                pair(0xa4e6f1, 0x0d7093),
                pair(0xffffff, 0x3a3a3a),
            ],
            // Black and white can both be read on the six in the middle.
            grounds: [
                pair(0x08090d, 0x191919),
                pair(0xc7403d, 0xc7403d),
                pair(0x1f8056, 0x1f8056),
                pair(0x946410, 0x946410),
                pair(0x3f6fd8, 0x3f6fd8),
                pair(0x9350b8, 0x9350b8),
                pair(0x127a94, 0x127a94),
                pair(0xcfd3de, 0xdedede),
                pair(0x5d6275, 0x767676),
                pair(0xc7403d, 0xc7403d),
                pair(0x1f8056, 0x1f8056),
                pair(0x946410, 0x946410),
                pair(0x3f6fd8, 0x3f6fd8),
                pair(0x9350b8, 0x9350b8),
                pair(0x127a94, 0x127a94),
                pair(0xffffff, 0xffffff),
            ],
        }
    }

    pub(crate) fn ink(&self, token: crate::code::Token) -> Hsla {
        use crate::code::Token::*;
        match token {
            Comment => self.text_3,
            Text => self.name,
            Word => self.title,
            Number => self.strong,
            Call => self.link,
            Type => self.sort,
            Option => self.option,
            Sign => self.point,
            Added => self.add,
            Removed => self.del,
        }
    }

    /// The ink and the ground of a project's tile.
    pub(crate) fn project(&self, tint: usize) -> (Hsla, Hsla) {
        self.projects[tint % TINTS]
    }

    /// Muted palette tint for an agent's logo mark.
    pub(crate) fn agent(&self, path: &str) -> Option<Hsla> {
        Some(match path {
            "bc/agents/claude.svg" => self.strong,
            "bc/agents/codex.svg" => self.point,
            "bc/agents/gemini.svg" => self.link,
            "bc/agents/antigravity.svg" => self.title,
            "bc/agents/kimi.svg" => self.working,
            "bc/agents/grok.svg" => self.text_2,
            "bc/agents/opencode.svg" => self.name,
            "bc/agents/muse.svg" => self.option,
            _ => return None,
        })
    }

    fn component_colors(&self, mode: ThemeMode) -> ThemeColor {
        let mut c = if mode.is_dark() {
            *ThemeColor::dark()
        } else {
            *ThemeColor::light()
        };
        c.background = self.display;
        c.foreground = self.text;
        c.primary = self.primary;
        c.primary_foreground = self.on_primary;
        c.primary_hover = self.primary_hover;
        c.primary_active = self.primary_press;
        c.muted = self.well;
        c.muted_foreground = self.text_3;
        c.accent = self.fill;
        c.accent_foreground = self.text;
        c.popover = self.raised;
        c.popover_foreground = self.text;
        c.border = self.line;
        c.input = self.edge;
        c.ring = self.focus;
        c.window_border = self.line;
        c.caret = self.text;
        c.selection = self.selection;
        c.scrollbar = transparent_black();
        c.scrollbar_thumb = self.thumb;
        c.scrollbar_thumb_hover = self.text_3;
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

fn luminance(c: Hsla) -> f32 {
    let linear = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let c = gpui::Rgba::from(c);
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let ratio = (luminance(a) + 0.05) / (luminance(b) + 0.05);
    ratio.max(1. / ratio)
}

/// The desktop can change while the window has its own theme.
pub fn apply(mode: ThemeMode, cx: &mut App) {
    let scheme = cx
        .try_global::<Palette>()
        .map_or(Scheme::System, |p| p.scheme);
    install(scheme, mode, cx);
}

/// `Theme::change` brings gpui-component's own colours back, so ours go in after it.
fn install(scheme: Scheme, desktop: ThemeMode, cx: &mut App) {
    let mode = scheme.mode(desktop);
    Theme::change(mode, None, cx);
    let palette = scheme.palette(desktop);
    let colors = palette.component_colors(mode);
    let theme = Theme::global_mut(cx);
    theme.tokens = (&colors).into();
    theme.colors = colors;
    theme.font_family = text_font();
    theme.mono_font_family = code_font();
    theme.radius = px(CONTROL);
    theme.radius_lg = px(CARD);
    theme.shadow = false;
    // The other modes fade, which repaints for a second after every scroll.
    theme.scrollbar_show = ScrollbarShow::Always;
    cx.set_global(palette);
}

#[cfg(test)]
pub(crate) fn palettes() -> impl Iterator<Item = Palette> {
    Scheme::ALL
        .into_iter()
        .filter(|s| *s != Scheme::System)
        .map(|s| s.palette(ThemeMode::Dark))
        .chain(omarchy::stock().map(|(_, p)| p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(a: Hsla, b: Hsla, minimum: f32) {
        let ratio = contrast(a, b);
        assert!(ratio >= minimum, "{ratio} for {a:?} on {b:?}");
    }

    #[test]
    fn code_uses_the_same_inks_as_prose() {
        use crate::code::Token::*;
        for p in palettes() {
            let inks = [
                Comment, Text, Word, Number, Call, Type, Option, Sign, Added, Removed,
            ]
            .map(|token| p.ink(token));
            assert_eq!(
                inks,
                [
                    p.text_3, p.name, p.title, p.strong, p.link, p.sort, p.option, p.point, p.add,
                    p.del
                ]
            );
        }
    }

    fn inks(p: &Palette) -> [Hsla; 7] {
        [p.link, p.name, p.strong, p.title, p.point, p.sort, p.option]
    }

    #[test]
    fn each_ink_has_its_own_hue() {
        for p in palettes() {
            let inks = inks(&p);
            for (i, a) in inks.iter().enumerate() {
                for b in inks[..i].iter().chain([&p.fault]) {
                    let turn = (a.h - b.h).abs();
                    assert!(turn.min(1. - turn) * 360. > 15., "{a:?} and {b:?}");
                }
            }
        }
    }

    #[test]
    fn contrast_in_every_theme() {
        for p in palettes() {
            let grounds = [
                p.sidebar, p.display, p.well, p.panel, p.raised, p.fill, p.selected,
            ];
            // The states are words too, not only marks.
            let states = [p.ask, p.working, p.background, p.done, p.limit, p.fault];
            for ground in grounds {
                for text in [p.text, p.text_2, p.text_3].into_iter().chain(states) {
                    check(text, ground, 4.5);
                }
                for mark in [p.focus, p.edge] {
                    check(mark, ground, 3.);
                }
            }
            for ground in [p.sidebar, p.display, p.well, p.panel, p.raised] {
                check(p.thumb, ground, 3.);
            }
            for text in [p.text, p.text_2, p.fault] {
                check(text, p.fill_hover, 4.5);
            }
            for text in [p.text, p.text_2, p.fault] {
                check(text, p.fault_ground, 4.5);
            }
            for (ink, ground, word) in [
                (p.add, p.add_ground, p.add_word),
                (p.del, p.del_ground, p.del_word),
            ] {
                for text in [ink, p.text, p.text_2] {
                    check(text, ground, 4.5);
                }
                check(p.text, word, 4.5);
            }
            for ground in grounds.into_iter().chain([
                p.fill_hover,
                p.mine,
                p.fault_ground,
                p.add_ground,
                p.add_word,
                p.del_ground,
                p.del_word,
                p.selection,
                p.found,
            ]) {
                for ink in inks(&p).into_iter().chain([p.text, p.text_2, p.text_3]) {
                    check(ink, ground, 4.5);
                }
            }
            for ground in [
                p.display,
                p.well,
                p.panel,
                p.raised,
                p.mine,
                p.add_ground,
                p.del_ground,
            ] {
                check(p.selection, ground, 1.15);
            }
            check(p.text, p.found_here, 4.5);
            check(p.found, p.found_here, 1.25);
            for ground in [p.display, p.well, p.panel, p.raised, p.mine] {
                check(p.found, ground, 1.15);
                check(p.found_here, ground, 1.4);
            }
            check(p.on_primary_2, p.primary_press, 4.5);
            for ground in [p.primary, p.primary_hover, p.primary_press] {
                check(p.on_primary, ground, 4.5);
            }
            for ground in [p.display, p.panel, p.raised, p.selected] {
                check(p.primary, ground, 3.);
            }
            for (ink, ground) in p.projects {
                for surface in [ground, p.sidebar, p.display, p.panel, p.selected, p.fill] {
                    check(ink, surface, 4.5);
                }
            }
            for ink in p.inks {
                check(ink, p.display, 4.5);
            }
        }
    }

    /// The page for a phone can't take them from here.
    #[test]
    fn a_phone_shows_the_same_colours() {
        let page = include_str!("../../bc-daemon/src/phone/page/style.css");
        let [day, night] = [ThemeMode::Light, ThemeMode::Dark].map(Palette::new);
        type Of = fn(&Palette) -> Hsla;
        let colour = |of: Of| {
            [&day, &night].map(|p| {
                let c = gpui::Rgba::from(of(p));
                let [r, g, b] = [c.r, c.g, c.b].map(|part| (part * 255.).round() as u8);
                format!("#{r:02x}{g:02x}{b:02x}")
            })
        };
        let all: [(&str, Of); 30] = [
            ("sidebar", |p| p.sidebar),
            ("display", |p| p.display),
            ("well", |p| p.well),
            ("link", |p| p.link),
            ("name", |p| p.name),
            ("strong", |p| p.strong),
            ("title", |p| p.title),
            ("point", |p| p.point),
            ("mine", |p| p.mine),
            ("panel", |p| p.panel),
            ("raised", |p| p.raised),
            ("fill", |p| p.fill),
            ("selected", |p| p.selected),
            ("line", |p| p.line),
            ("edge", |p| p.edge),
            ("text", |p| p.text),
            ("text-2", |p| p.text_2),
            ("text-3", |p| p.text_3),
            ("focus", |p| p.focus),
            ("primary", |p| p.primary),
            ("press", |p| p.primary_press),
            ("ask", |p| p.ask),
            ("working", |p| p.working),
            ("done", |p| p.done),
            ("limit", |p| p.limit),
            ("fault", |p| p.fault),
            ("fault-ground", |p| p.fault_ground),
            ("add-ground", |p| p.add_ground),
            ("del-ground", |p| p.del_ground),
            ("text-3", |p| p.background),
        ];
        for (name, of) in all {
            let [day, night] = colour(of);
            let line = format!("--{name}: light-dark({day}, {night});");
            assert!(page.contains(&line), "{line}");
        }
        assert!(!page.contains("--code"));
        assert_eq!(page.matches("light-dark(").count(), all.len() - 1);
    }

    #[test]
    fn every_agent_logo_has_a_palette_tint() {
        for p in palettes() {
            for engine in [
                "claude",
                "codex",
                "kimi",
                "grok",
                "antigravity",
                "gemini",
                "opencode",
                "muse",
            ] {
                let path = crate::names::logo_of(engine).unwrap();
                assert!(p.agent(path).is_some(), "{engine}");
            }
            assert_eq!(p.agent("bc/repo.svg"), None);
        }
    }

    #[test]
    fn no_two_states_look_the_same() {
        let grey = |c: Hsla| c.s < 0.2;
        // Two shades of one colour have the same hue. Of greys there can be only one.
        let apart = |a: Hsla, b: Hsla| {
            let turn = (a.h - b.h).abs();
            grey(a) != grey(b) || !grey(a) && turn.min(1. - turn) > 15. / 360.
        };
        for p in palettes() {
            assert!(!apart(p.focus, p.primary));
            let states = [p.ask, p.working, p.background, p.done, p.limit, p.fault];
            for (i, a) in states.into_iter().enumerate() {
                for b in states[i + 1..].iter().chain([&p.focus, &p.primary]) {
                    assert!(apart(a, *b), "{a:?} and {b:?}");
                }
            }
        }
    }
}
