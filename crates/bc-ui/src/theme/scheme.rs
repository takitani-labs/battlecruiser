use super::*;
use gpui::Window;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Scheme {
    Light,
    Dark,
    Dracula,
    Monokai,
    Nord,
    Omarchy,
    #[default]
    #[serde(other)]
    System,
}

impl Scheme {
    pub const ALL: [Self; 7] = [
        Self::System,
        Self::Light,
        Self::Dark,
        Self::Dracula,
        Self::Monokai,
        Self::Nord,
        Self::Omarchy,
    ];

    /// The last one only exists on such a desktop.
    pub fn offered() -> &'static [Self] {
        let without = Self::ALL.len() - usize::from(!omarchy::is_there());
        &Self::ALL[..without]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::Dracula => "Dracula",
            Self::Monokai => "Monokai",
            Self::Nord => "Nord",
            Self::Omarchy => "Omarchy",
        }
    }

    pub(super) fn mode(self, desktop: ThemeMode) -> ThemeMode {
        match self {
            Self::System => desktop,
            Self::Light => ThemeMode::Light,
            Self::Omarchy => omarchy::mode().unwrap_or(desktop),
            _ => ThemeMode::Dark,
        }
    }

    pub fn select(self, window: &mut Window, cx: &mut App) {
        if self != cx.palette().scheme {
            install(self, cx.palette().desktop, cx);
            window.refresh();
        }
    }

    pub fn palette(self, desktop: ThemeMode) -> Palette {
        let theirs = (self == Self::Omarchy).then(omarchy::palette).flatten();
        let mut p = theirs.unwrap_or_else(|| Palette::new(self.mode(desktop)));
        p.desktop = desktop;
        p.scheme = self;
        let pick = match self {
            Self::System | Self::Light | Self::Dark | Self::Omarchy => return p,
            Self::Dracula => 0,
            Self::Monokai => 1,
            Self::Nord => 2,
        };
        let color = |dracula, monokai, nord| Hsla::from(rgb([dracula, monokai, nord][pick]));
        p.sidebar = color(0x21222c, 0x1e1f1a, 0x242933);
        p.display = color(0x282a36, 0x272822, 0x2e3440);
        p.well = color(0x22232e, 0x20211c, 0x272d38);
        p.panel = color(0x2f3140, 0x30312a, 0x343b49);
        p.raised = p.panel;
        p.fill = color(0x373949, 0x393a32, 0x3b4252);
        p.fill_hover = color(0x404254, 0x424339, 0x424b5d);
        p.selected = color(0x413954, 0x39442a, 0x364757);
        p.line = color(0x46495e, 0x484940, 0x485367);
        p.edge = color(0x9196b1, 0x959589, 0x99a4b8);
        p.thumb = color(0x8085a5, 0x818175, 0x8491a9);
        p.text = color(0xf8f8f2, 0xf8f8f2, 0xeceff4);
        p.text_2 = color(0xdad9eb, 0xdddcd1, 0xd8dee9);
        p.text_3 = color(0xb4bad1, 0xbdbbac, 0xc2c9d5);

        let blue = color(0xa5beff, 0x9fbdff, 0xa2c1ef);
        let green = color(0x50fa7b, 0xa6e22e, 0xb1cf97);
        let gold = color(0xf1fa8c, 0xe6db74, 0xebcb8b);
        let orange = color(0xffb86c, 0xffaf51, 0xf4ac8b);
        let purple = color(0xc9a6ff, 0xc6a6ff, 0xc8b3fa);
        let cyan = color(0x8be9fd, 0x66d9ef, 0x88cbdc);
        let pink = color(0xff95d2, 0xff96bf, 0xe2afd5);
        let choose = |dracula, monokai, nord| [dracula, monokai, nord][pick];
        p.link = choose(purple, green, cyan);
        p.name = choose(gold, gold, green);
        p.strong = choose(orange, purple, orange);
        p.title = choose(pink, pink, blue);
        p.point = choose(green, orange, rgb(0x8fcebc).into());
        p.sort = choose(cyan, cyan, gold);
        p.option = choose(blue, blue, pink);
        p.mine = color(0x39314d, 0x333c26, 0x303f50);
        p.primary = color(0xbd93f9, 0xa6e22e, 0x88c0d0);
        p.primary_hover = color(0xccaaff, 0xb7ec58, 0x9dd4df);
        p.primary_press = color(0xad82e6, 0x95ca2a, 0x79afc1);
        p.on_primary = color(0x191322, 0x19200e, 0x19202d);
        p.on_primary_2 = p.on_primary;
        p.focus = p.primary;
        p.selection = color(0x44465b, 0x444638, 0x404b5e);
        p.found = color(0x544522, 0x514621, 0x564a34);
        p.found_here = color(0x865320, 0x80531d, 0x815727);
        p.ask = choose(orange, orange, gold);
        p.working = choose(cyan, cyan, blue);
        p.background = p.text_3;
        p.done = choose(green, rgb(0x71e8a6).into(), green);
        p.limit = choose(pink, purple, pink);
        p.fault = color(0xff9494, 0xff9887, 0xffa3a9);
        p.add = p.done;
        p.del = p.fault;
        p.fault_ground = p.sidebar.blend(p.fault.opacity(0.12));
        p.add_ground = p.sidebar.blend(p.add.opacity(0.12));
        p.del_ground = p.fault_ground;
        p.add_word = p.sidebar.blend(p.add.opacity(0.19));
        p.del_word = p.sidebar.blend(p.del.opacity(0.22));

        p.projects = [blue, green, orange, purple, cyan, pink, gold, p.text_2]
            .map(|ink| (ink, p.sidebar.blend(ink.opacity(0.15))));
        let ansi = [p.text_3, p.fault, green, gold, blue, pink, cyan, p.text];
        p.inks[..8].copy_from_slice(&ansi);
        p.inks[8..].copy_from_slice(&ansi.map(|ink| ink.blend(p.text.opacity(0.28))));
        p.grounds[0] = p.sidebar;
        p.grounds[7] = p.text_2;
        p.grounds[15] = p.text;
        p
    }
}
