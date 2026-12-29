//! The theme of an Omarchy desktop. It names some twenty colours and promises nothing about how they read together, so
//! they are moved until every palette's rules hold.

use super::*;
use crate::builds::news::News;
use std::fs;
use std::path::{Path, PathBuf};
use toml::Table;

/// Hues nearer than this look the same.
const APART: f32 = 17. / 360.;

thread_local!(static NOW: RefCell<Option<Table>> = const { RefCell::new(None) });

pub fn is_there() -> bool {
    NOW.with_borrow(Option::is_some)
}

pub(super) fn mode() -> Option<ThemeMode> {
    NOW.with_borrow(|now| Some(mode_of(now.as_ref()?)))
}

pub(super) fn palette() -> Option<Palette> {
    NOW.with_borrow(|now| palette_of(now.as_ref()?))
}

/// Reads the theme and goes on with the next one when the person switches.
pub fn follow(cx: &mut App) {
    let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty()) else {
        return;
    };
    let folder = PathBuf::from(home).join(".local/state/omarchy/current");
    if !folder.is_dir() {
        return;
    }
    let Ok(news) = News::new() else {
        NOW.set(read(&folder));
        return;
    };
    // Omarchy replaces the theme directory. A repair can also write colors.toml in place.
    news.watch(&folder);
    let theme = folder.join("theme");
    news.watch(&theme);
    NOW.set(read(&folder));
    cx.spawn(async move |cx| {
        while news.next().await.is_ok() {
            // Allow a directory swap to finish before falling back to the desktop.
            smol::Timer::after(std::time::Duration::from_millis(50)).await;
            news.watch(&theme);
            let next = read(&folder);
            cx.update(|cx| show(next, cx));
        }
    })
    .detach();
}

fn show(next: Option<Table>, cx: &mut App) {
    if NOW.with_borrow(|now| *now == next) {
        return;
    }
    NOW.set(next);
    let p = cx.palette();
    if p.scheme == Scheme::System {
        install(p.scheme, p.desktop, cx);
    }
    cx.refresh_windows();
}

fn read(folder: &Path) -> Option<Table> {
    let text = fs::read_to_string(folder.join("theme/colors.toml")).ok()?;
    let theme: Table = text.parse().ok()?;
    palette_of(&theme).map(|_| theme)
}

/// The first of `names` that is there. Older themes have short names, or only those of a terminal.
fn color(theme: &Table, names: &[&str]) -> Option<Hsla> {
    names.iter().find_map(|name| {
        let digits = theme.get(*name)?.as_str()?.strip_prefix('#')?;
        let is_hex = digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit());
        let value = u32::from_str_radix(digits, 16).ok()?;
        is_hex.then(|| rgb(value).into())
    })
}

fn ground_of(theme: &Table) -> Option<Hsla> {
    color(theme, &["background", "bg", "color0"])
}

fn mode_of(theme: &Table) -> ThemeMode {
    let said = theme.get("mode").or_else(|| theme.get("theme_type"));
    match said.and_then(|mode| mode.as_str()) {
        Some("light") => ThemeMode::Light,
        Some("dark") => ThemeMode::Dark,
        _ if ground_of(theme).is_some_and(|c| luminance(c) > 0.18) => ThemeMode::Light,
        _ => ThemeMode::Dark,
    }
}

fn is_grey(c: Hsla) -> bool {
    c.s < 0.2
}

fn turn(a: Hsla, b: Hsla) -> f32 {
    let turn = (a.h - b.h).abs();
    turn.min(1. - turn)
}

/// Lighter or darker until it can be read on all of them.
fn readable(ink: Hsla, grounds: &[Hsla], least: f32, dark: bool) -> Hsla {
    let step = if dark { 0.01 } else { -0.01 };
    let mut ink = ink;
    while grounds.iter().any(|g| contrast(ink, *g) < least + 0.02) && ink.l > 0. && ink.l < 1. {
        ink.l = (ink.l + step).clamp(0., 1.);
    }
    ink
}

/// As little of `ink` on `ground` as sets it off from the others.
fn mark(ground: Hsla, ink: Hsla, others: &[Hsla], least: f32) -> Hsla {
    (5..=100)
        .map(|part| ground.blend(ink.opacity(part as f32 / 100.)))
        .find(|mark| others.iter().all(|o| contrast(*mark, *o) >= least + 0.02))
        .unwrap_or(ink)
}

/// The nearest hue that none of `taken` has. It is taken from then on.
fn own_hue(ink: Hsla, taken: &mut Vec<Hsla>) -> Hsla {
    let turned = (0..=180).flat_map(|by| [by, -by]).map(|by| Hsla {
        h: (ink.h + by as f32 / 360.).rem_euclid(1.),
        ..ink
    });
    let is_free = |ink: &Hsla| taken.iter().all(|t| is_grey(*t) || turn(*ink, *t) > APART);
    let ink = turned.into_iter().find(is_free).unwrap_or(ink);
    taken.push(ink);
    ink
}

fn palette_of(theme: &Table) -> Option<Palette> {
    let mode = mode_of(theme);
    let dark = mode.is_dark();
    let mut p = Palette::new(mode);
    let ground = ground_of(theme)?;
    let text = color(theme, &["foreground", "fg", "color7"])?;
    let get = |names: &[&str], ours: Hsla| color(theme, names).unwrap_or(ours);
    let red = get(&["red", "color1"], p.fault);
    let green = get(&["green", "color2"], p.done);
    let yellow = get(&["yellow", "color3"], p.sort);
    let blue = get(&["blue", "color4"], p.link);
    let magenta = get(&["magenta", "purple", "color5"], p.title);
    let cyan = get(&["cyan", "color6"], p.point);
    let orange = get(&["orange"], p.strong);
    let accent = get(&["accent"], blue);

    let mix = |ink: Hsla, part| ground.blend(ink.opacity(part));
    // A state keeps its meaning: what failed is never blue, and in a theme of greys it is not grey.
    let state = |ink: Hsla, ours: Hsla| {
        if ink.s < 0.3 || turn(ink, ours) > 30. / 360. {
            ours
        } else {
            ink
        }
    };
    let mut taken = vec![accent];
    let fault = own_hue(state(red, p.fault), &mut taken);
    let done = own_hue(state(green, p.done), &mut taken);
    let ask = own_hue(state(yellow, p.ask), &mut taken);
    let working = own_hue(state(cyan, p.working), &mut taken);
    let limit = own_hue(state(magenta, p.limit), &mut taken);

    p.display = ground;
    p.sidebar = get(&["dark_background", "dark_bg"], mix(text, 0.03));
    p.well = mix(text, 0.04);
    p.panel = mix(text, 0.07);
    p.raised = p.panel;
    p.fill = mix(text, 0.10);
    p.fill_hover = mix(text, 0.14);
    p.line = mix(text, 0.16);
    p.selected = mix(accent, 0.16);
    p.mine = mix(accent, 0.12);
    p.fault_ground = mix(fault, 0.10);
    p.del_ground = p.fault_ground;
    p.del_word = mix(fault, 0.18);
    p.add_ground = mix(done, 0.10);
    p.add_word = mix(done, 0.18);

    // Far enough from the ground that a part of it can set something off.
    let strong = |ink| readable(ink, &[ground], 4.5, dark);
    let cards = [p.display, p.well, p.panel, p.raised, p.mine];
    let around = [cards.as_slice(), &[p.add_ground, p.del_ground]].concat();
    p.selection = mark(ground, strong(accent), &around, 1.15);
    p.found = mark(ground, strong(ask), &cards, 1.15);
    let around = [cards.as_slice(), &[p.found]].concat();
    p.found_here = mark(p.found, strong(ask), &around, 1.4);

    let controls = [
        p.sidebar, p.display, p.well, p.panel, p.raised, p.fill, p.selected,
    ];
    let words = [
        controls.as_slice(),
        &[
            p.fill_hover,
            p.mine,
            p.fault_ground,
            p.add_ground,
            p.add_word,
            p.del_word,
            p.selection,
            p.found,
        ],
    ]
    .concat();
    let ink = |ink| readable(ink, &words, 4.5, dark);
    p.text = readable(ink(text), &[p.found_here], 4.5, dark);
    p.text_2 = ink(mix(text, 0.82));
    p.text_3 = ink(mix(text, 0.64));
    p.edge = readable(mix(text, 0.50), &controls, 3., dark);
    p.thumb = readable(mix(text, 0.42), &controls, 3., dark);

    [p.fault, p.done, p.ask, p.working, p.limit] = [fault, done, ask, working, limit].map(ink);
    p.del = p.fault;
    p.add = p.done;
    // The one grey state, unless the accent is grey.
    p.background = if is_grey(accent) {
        ink(own_hue(coloured(blue, p.link), &mut taken))
    } else {
        Hsla {
            s: p.text_3.s.min(0.15),
            ..p.text_3
        }
    };
    p.background = ink(p.background);

    p.primary = readable(accent, &controls, 3., dark);
    p.focus = p.primary;
    let best = [ground, text, gpui::black(), gpui::white()]
        .into_iter()
        .find(|on| contrast(*on, p.primary) >= 4.5);
    p.on_primary = best.unwrap_or(gpui::black());
    p.on_primary_2 = p.on_primary;
    let away = if luminance(p.on_primary) < luminance(p.primary) {
        0.04
    } else {
        -0.04
    };
    let pressed = |by: f32| Hsla {
        l: (p.primary.l + by).clamp(0., 1.),
        ..p.primary
    };
    p.primary_hover = pressed(away);
    p.primary_press = pressed(2. * away);

    let mut taken = vec![p.fault];
    let mut word = |own: Hsla, ours| ink(own_hue(coloured(own, ours), &mut taken));
    p.link = word(blue, p.link);
    p.name = word(green, p.name);
    p.strong = word(orange, p.strong);
    p.title = word(magenta, p.title);
    p.point = word(cyan, p.point);
    p.sort = word(yellow, p.sort);
    p.option = word(get(&["bright_magenta", "color13"], p.option), p.option);

    p.projects = [
        p.link, p.name, p.strong, p.title, p.point, p.option, p.sort, p.text_2,
    ]
    .map(|ink| {
        let tile = p.sidebar.blend(ink.opacity(0.15));
        (readable(ink, &[tile], 4.5, dark), tile)
    });

    // A program in the terminal gets the colours as the theme has them.
    let muted = get(&["muted", "color8"], p.text_3);
    let bright = |names: &[&str], plain: Hsla| get(names, plain.blend(text.opacity(0.28)));
    p.inks = [
        muted,
        red,
        green,
        yellow,
        blue,
        magenta,
        cyan,
        text,
        muted,
        bright(&["bright_red", "color9"], red),
        bright(&["bright_green", "color10"], green),
        bright(&["bright_yellow", "color11"], yellow),
        bright(&["bright_blue", "color12"], blue),
        bright(&["bright_magenta", "bright_purple", "color13"], magenta),
        bright(&["bright_cyan", "color14"], cyan),
        get(&["bright_foreground", "bright_fg", "color15"], text),
    ]
    .map(strong);
    p.grounds[0] = p.sidebar;
    p.grounds[7] = p.text_2;
    p.grounds[15] = p.text;
    Some(p)
}

/// A grey has no hue to tell words apart by.
fn coloured(ink: Hsla, ours: Hsla) -> Hsla {
    if is_grey(ink) { ours } else { ink }
}

/// Those that Omarchy comes with.
#[cfg(test)]
pub(super) fn stock() -> impl Iterator<Item = (String, Palette)> {
    let all: Table = include_str!("../../tests/fixtures/omarchy.toml")
        .parse()
        .unwrap();
    all.into_iter().map(|(name, theme)| {
        let palette = palette_of(theme.as_table().unwrap()).unwrap();
        (name, palette)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn parsed(text: &str) -> Table {
        text.parse().unwrap()
    }

    #[test]
    fn a_theme_keeps_its_ground_and_a_light_one_is_light() {
        let all: Vec<_> = stock().collect();
        assert_eq!(all.len(), 24);
        let named = |name| &all.iter().find(|(n, _)| n == name).unwrap().1;
        assert_eq!(named("jade-horse").display, rgb(0x142620).into());
        assert!(luminance(named("rose-pine").display) > luminance(named("rose-pine").text));
    }

    #[test]
    fn what_failed_is_red_and_what_is_done_is_green_in_every_theme() {
        for (name, p) in stock() {
            let near = |ink: Hsla, hue: f32| {
                turn(
                    ink,
                    Hsla {
                        h: hue / 360.,
                        ..ink
                    },
                ) < 50. / 360.
            };
            assert!(near(p.fault, 0.) && !is_grey(p.fault), "{name}");
            assert!(near(p.done, 145.) && !is_grey(p.done), "{name}");
        }
    }

    #[test]
    fn a_theme_with_the_names_of_a_terminal_works_and_a_broken_one_is_none() {
        let old = parsed("color0 = '#fafafa'\ncolor7 = '#222222'\ncolor1 = '#zz0000'");
        assert_eq!(mode_of(&old), ThemeMode::Light);
        assert_eq!(palette_of(&old).unwrap().display, rgb(0xfafafa).into());
        for broken in ["", "background = '#fafafa'", "bg = 1\nfg = '#é0000'"] {
            assert!(palette_of(&parsed(broken)).is_none(), "{broken}");
        }
        assert!(read(Path::new("/nowhere")).is_none());
    }

    #[gpui::test]
    fn system_follows_each_switch_and_a_fixed_theme_none(cx: &mut TestAppContext) {
        let theme = |ground| parsed(&format!("background = '{ground}'\nforeground = '#eeeeee'"));
        let display = |cx: &App| cx.palette().display;
        cx.update(|cx| {
            gpui_component::init(cx);
            apply(ThemeMode::Light, cx);
            let before = display(cx);
            show(Some(theme("#101820")), cx);
            assert_eq!(display(cx), rgb(0x101820).into());
            // The desktop's own light or dark says less.
            apply(ThemeMode::Light, cx);
            assert_eq!(display(cx), rgb(0x101820).into());
            assert!(Theme::global(cx).mode.is_dark());
            show(None, cx);
            assert_eq!(display(cx), before);
            install(Scheme::Nord, ThemeMode::Light, cx);
            let nord = display(cx);
            show(Some(theme("#201018")), cx);
            assert_eq!(display(cx), nord);
            install(Scheme::System, ThemeMode::Light, cx);
            assert_eq!(display(cx), rgb(0x201018).into());
        });
        // Earlier it was a choice of its own.
        let saved: Scheme = serde_json::from_str("\"omarchy\"").unwrap();
        assert_eq!(saved, Scheme::System);
    }
}
