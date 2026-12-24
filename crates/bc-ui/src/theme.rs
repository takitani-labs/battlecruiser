//! Every colour and font of the window, and their mapping onto gpui-component.

use bc_proto::AccountId;
use gpui::{App, Global, Hsla, px, rgb, transparent_black};
use gpui_component::scroll::ScrollbarShow;
use gpui_component::theme::{Theme, ThemeColor, ThemeMode};

pub(crate) const UI_FONT: &str = "B612";
pub(crate) const MONO_FONT: &str = "JetBrains Mono NL";

/// Views paint with these. `ThemeColor` is only for gpui-component's own elements.
pub struct Palette {
    /// The joint between panel and display.
    pub seam: Hsla,
    /// Code, output and diffs.
    pub well: Hsla,
    /// The transcript, the selected row of the sidebar, text fields.
    pub display: Hsla,
    /// The sidebar, the composer, the person's messages, inline code.
    pub panel: Hsla,
    pub panel_hover: Hsla,
    pub panel_press: Hsla,
    /// Popovers and dialogs.
    pub raised: Hsla,
    pub raised_hover: Hsla,
    pub line: Hsla,
    /// The border of what can be clicked or typed in.
    pub line_strong: Hsla,
    pub scrim: Hsla,
    pub text: Hsla,
    pub text_2: Hsla,
    pub text_3: Hsla,
    /// Needs the person. Only as a fill under `ask_ink`: as text it is too faint in the light theme.
    pub ask: Hsla,
    pub ask_ink: Hsla,
    pub ask_ground: Hsla,
    pub fault: Hsla,
    pub fault_ground: Hsla,
    pub add: Hsla,
    pub add_ground: Hsla,
    pub add_word: Hsla,
    pub del: Hsla,
    pub del_ground: Hsla,
    pub del_word: Hsla,
    /// Translucent, because some elements paint it over the text.
    pub selection: Hsla,
    tones: [Tone; 7],
}

impl Global for Palette {}

/// The colours of one account. Never as text: its name stands beside them in a neutral colour.
#[derive(Clone, Copy)]
pub(crate) struct Tone {
    pub solid: Hsla,
    pub tint: Hsla,
    /// Text on `solid`.
    pub ink: Hsla,
}

struct Hex {
    grounds: [u32; 8],
    lines: [u32; 2],
    texts: [u32; 3],
    ask: [u32; 3],
    fault: [u32; 2],
    add: [u32; 3],
    del: [u32; 3],
    selection: u32,
    scrim: (u32, f32),
    tones: [[u32; 3]; 7],
}

const DARK: Hex = Hex {
    grounds: [
        0x0B110F, 0x101614, 0x161D1B, 0x283430, 0x2F3D38, 0x374541, 0x303C38, 0x3B4944,
    ],
    lines: [0x3D4A45, 0x7C8A85],
    texts: [0xE8EDE8, 0xB3BEB8, 0x9FAAA5],
    ask: [0xF4B443, 0x221705, 0x2F271A],
    fault: [0xFF8A82, 0x372020],
    add: [0x7DD89F, 0x143121, 0x1B4F32],
    del: [0xFF8A82, 0x401F1F, 0x712E2E],
    selection: 0x7BAFB2,
    scrim: (0x0B110F, 0.70),
    tones: [
        [0x05A9A8, 0x184E4D, 0x011717],
        [0xA086DF, 0x473D62, 0x14101F],
        [0x9FA849, 0x444822, 0x121405],
        [0x78BCFC, 0x2C4761, 0x07141F],
        [0xF6B6D8, 0x553C49, 0x1C0D15],
        [0xDAE0DA, 0x434543, 0x101410],
        [0x98ADBA, 0x3D464B, 0x04151E],
    ],
};

const LIGHT: Hex = Hex {
    grounds: [
        0xA1ACA8, 0xE9EEEC, 0xF8FBFA, 0xD8E0DD, 0xCDD8D4, 0xC3CDC9, 0xECF1F0, 0xD8E0DD,
    ],
    lines: [0xB8C2BE, 0x737F7B],
    texts: [0x19231F, 0x495651, 0x4F5C57],
    ask: [0xF2B036, 0x221705, 0xF9ECCB],
    fault: [0xA92321, 0xFDE2E1],
    add: [0x0F663A, 0xD1F1DB, 0xA4E2B9],
    del: [0xA92321, 0xFDE2E1, 0xFCC0BC],
    selection: 0x49939C,
    scrim: (0x19231F, 0.35),
    tones: [
        [0x048083, 0xACD7D8, 0xFAFCFC],
        [0x6652A6, 0xCEC8F2, 0xFCFBFE],
        [0x6E7604, 0xCDD2AA, 0xFCFCFA],
        [0x014B79, 0xB4D2ED, 0xFAFCFE],
        [0x702556, 0xE8C0D6, 0xFDFBFC],
        [0x232E2A, 0xC9CFCD, 0xFAFCFB],
        [0x475A65, 0xC6CFD5, 0xFAFCFD],
    ],
};

fn hue(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Palette {
    fn new(mode: ThemeMode) -> Self {
        let hex = if mode.is_dark() { &DARK } else { &LIGHT };
        let [
            seam,
            well,
            display,
            panel,
            panel_hover,
            panel_press,
            raised,
            raised_hover,
        ] = hex.grounds.map(hue);
        let [line, line_strong] = hex.lines.map(hue);
        let [text, text_2, text_3] = hex.texts.map(hue);
        let [ask, ask_ink, ask_ground] = hex.ask.map(hue);
        let [fault, fault_ground] = hex.fault.map(hue);
        let [add, add_ground, add_word] = hex.add.map(hue);
        let [del, del_ground, del_word] = hex.del.map(hue);
        Self {
            seam,
            well,
            display,
            panel,
            panel_hover,
            panel_press,
            raised,
            raised_hover,
            line,
            line_strong,
            scrim: hue(hex.scrim.0).opacity(hex.scrim.1),
            text,
            text_2,
            text_3,
            ask,
            ask_ink,
            ask_ground,
            fault,
            fault_ground,
            add,
            add_ground,
            add_word,
            del,
            del_ground,
            del_word,
            selection: hue(hex.selection).opacity(0.30),
            tones: hex.tones.map(|tone| {
                let [solid, tint, ink] = tone.map(hue);
                Tone { solid, tint, ink }
            }),
        }
    }

    pub(crate) fn tone(&self, account: AccountId) -> Tone {
        self.tones[crate::marks::slot(account) % self.tones.len()]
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
        c.ring = self.text;
        c.window_border = self.seam;
        c.caret = self.text;
        c.selection = self.selection;
        c.scrollbar = transparent_black();
        c.scrollbar_thumb = self.line;
        c.scrollbar_thumb_hover = self.line_strong;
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
    theme.radius = px(2.);
    theme.radius_lg = px(4.);
    theme.shadow = false;
    // The other modes fade, which repaints for a second after every scroll.
    theme.scrollbar_show = ScrollbarShow::Always;
    cx.set_global(palette);
}
