//! Read-only detection of OS, compositor, and input-method shortcut conflicts across Linux, macOS and Windows.

use crate::shortcuts::{Command, CustomShortcuts};
use bc_proto::Feature;
#[cfg(any(not(windows), test))]
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub chord: Chord,
    pub key: String,
    pub action: &'static str,
    pub feature: Option<Feature>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemBind {
    pub chord: Chord,
    pub owner: String,
    pub advice: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub key: String,
    pub action: &'static str,
    pub feature: Option<Feature>,
    pub owner: String,
    pub advice: String,
}

#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct FakeConflicts(pub Vec<Conflict>);

#[cfg(test)]
impl gpui::Global for FakeConflicts {}

#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct FakeSystemBinds(pub Vec<SystemBind>);

#[cfg(test)]
impl gpui::Global for FakeSystemBinds {}

impl Chord {
    pub fn parse(spec: &str) -> Option<Self> {
        let mut chord = Self {
            ctrl: false,
            shift: false,
            alt: false,
            meta: false,
            key: String::new(),
        };
        let mut rest = None;
        for part in spec.split('+').map(str::trim).filter(|s| !s.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "primary" => chord.ctrl = true,
                "shift" => chord.shift = true,
                "alt" | "option" | "mod1" => chord.alt = true,
                "super" | "meta" | "cmd" | "command" | "win" | "mod4" => chord.meta = true,
                other => rest = Some(canonical_key(other)?),
            }
        }
        chord.key = rest?;
        Some(chord)
    }
}

fn canonical_key(raw: &str) -> Option<String> {
    let key = raw.trim().to_ascii_lowercase();
    let key = key.strip_prefix("kp_").unwrap_or(&key);
    let normalized = match key {
        "/" | "slash" | "question" => "slash",
        "," | "comma" | "less" => "comma",
        "." | "period" | "greater" => "period",
        ";" | "semicolon" => "semicolon",
        "tab" | "iso_left_tab" => "tab",
        "escape" | "esc" => "escape",
        "return" | "enter" => "enter",
        "space" => "space",
        "delete" | "del" => "delete",
        "backspace" => "backspace",
        "insert" => "insert",
        "up" => "up",
        "down" => "down",
        "left" => "left",
        "right" => "right",
        "pageup" | "page_up" | "prior" => "pageup",
        "pagedown" | "page_down" | "next" => "pagedown",
        "[" | "bracketleft" => "bracketleft",
        "]" | "bracketright" => "bracketright",
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => s,
        s if s.starts_with('f')
            && s.len() <= 3
            && s[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) =>
        {
            s
        }
        _ => return None,
    };
    Some(normalized.to_owned())
}

/// Battlecruiser's global and mode shortcuts that can collide with desktop or IME bindings.
#[cfg(test)]
pub fn app_bindings() -> Vec<Binding> {
    app_bindings_with(&CustomShortcuts::default())
}

pub fn app_bindings_with(custom: &CustomShortcuts) -> Vec<Binding> {
    let mut out: Vec<Binding> = Command::ALL
        .iter()
        .filter_map(|&cmd| {
            let key = custom.key(cmd);
            Some(Binding {
                chord: Chord::parse(&key)?,
                key,
                action: cmd.label(),
                feature: cmd.feature(),
            })
        })
        .collect();
    let fixed: &[(&'static str, &'static str, Option<Feature>)] = &[
        ("F6", "Focus the next part", None),
        ("Shift+F6", "Focus the previous part", None),
        (
            "Ctrl+Shift+L",
            "Focus the composer beside terminal",
            Some(Feature::Terminal),
        ),
        ("Ctrl+Shift+Q", "End the shell", Some(Feature::Terminal)),
        ("Ctrl+R", "Read changes again", Some(Feature::Changes)),
        ("Ctrl+1", "Open row 1", None),
        ("Ctrl+2", "Open row 2", None),
        ("Ctrl+3", "Open row 3", None),
        ("Ctrl+4", "Open row 4", None),
        ("Ctrl+5", "Open row 5", None),
        ("Ctrl+6", "Open row 6", None),
        ("Ctrl+7", "Open row 7", None),
        ("Ctrl+8", "Open row 8", None),
        ("Ctrl+9", "Open row 9", None),
    ];
    for &(key, action, feature) in fixed {
        let called = crate::keys::called(key);
        if let Some(chord) = Chord::parse(&called) {
            out.push(Binding {
                chord,
                key: called.to_string(),
                action,
                feature,
            });
        }
    }
    out
}

pub fn match_conflicts(
    bindings: &[Binding],
    system: &[SystemBind],
    off: &BTreeSet<Feature>,
) -> Vec<Conflict> {
    let mut by_chord: HashMap<&Chord, &SystemBind> = HashMap::new();
    for bind in system {
        by_chord.entry(&bind.chord).or_insert(bind);
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for app in bindings {
        if app.feature.is_some_and(|f| off.contains(&f)) {
            continue;
        }
        if let Some(sys) = by_chord.get(&app.chord)
            && seen.insert(app.key.clone())
        {
            out.push(Conflict {
                key: app.key.clone(),
                action: app.action,
                feature: app.feature,
                owner: sys.owner.clone(),
                advice: sys.advice.clone(),
            });
        }
    }
    out
}

pub fn filter_active(conflicts: &[Conflict], off: &BTreeSet<Feature>) -> Vec<Conflict> {
    conflicts
        .iter()
        .filter(|c| c.feature.is_none_or(|f| !off.contains(&f)))
        .cloned()
        .collect()
}

/// Detects conflicts against the running OS (blocking; call on a background executor).
#[cfg(not(test))]
pub fn detect(custom: &CustomShortcuts, off: BTreeSet<Feature>) -> Vec<Conflict> {
    let bindings = app_bindings_with(custom);
    let system = platform_binds(&bindings);
    match_conflicts(&bindings, &system, &off)
}

pub fn off_features(store: &crate::store::Store) -> BTreeSet<Feature> {
    Feature::ALL
        .iter()
        .copied()
        .filter(|f| !store.has(*f))
        .collect()
}

pub fn detect_for(off: BTreeSet<Feature>, cx: &gpui::App) -> gpui::Task<Vec<Conflict>> {
    #[cfg(test)]
    {
        if let Some(fake) = cx.try_global::<FakeConflicts>() {
            return gpui::Task::ready(filter_active(&fake.0, &off));
        }
        if let Some(sys) = cx.try_global::<FakeSystemBinds>() {
            let custom = cx
                .try_global::<CustomShortcuts>()
                .cloned()
                .unwrap_or_default();
            let bindings = app_bindings_with(&custom);
            return gpui::Task::ready(match_conflicts(&bindings, &sys.0, &off));
        }
        gpui::Task::ready(vec![])
    }
    #[cfg(not(test))]
    {
        let custom = cx
            .try_global::<CustomShortcuts>()
            .cloned()
            .unwrap_or_default();
        cx.background_executor()
            .spawn(async move { detect(&custom, off) })
    }
}

/// Fetches raw OS/desktop/IME bindings in the background so Settings can validate new shortcuts live.
pub fn system_binds_for(cx: &gpui::App) -> gpui::Task<Vec<SystemBind>> {
    #[cfg(test)]
    {
        let list = cx
            .try_global::<FakeSystemBinds>()
            .map(|fake| fake.0.clone())
            .unwrap_or_default();
        gpui::Task::ready(list)
    }
    #[cfg(not(test))]
    {
        let custom = cx
            .try_global::<CustomShortcuts>()
            .cloned()
            .unwrap_or_default();
        cx.background_executor()
            .spawn(async move { platform_binds(&app_bindings_with(&custom)) })
    }
}

/// Checks whether a candidate shortcut string conflicts with the OS or IME.
pub fn check_candidate(display: &str, cached: &[SystemBind]) -> Option<SystemBind> {
    let chord = Chord::parse(display)?;
    if let Some(hit) = cached.iter().find(|b| b.chord == chord) {
        return Some(hit.clone());
    }
    #[cfg(all(target_os = "windows", not(test)))]
    {
        let probe = vec![Binding {
            chord,
            key: display.to_owned(),
            action: "",
            feature: None,
        }];
        return probe_windows_hotkeys(&probe).into_iter().next();
    }
    #[cfg(not(all(target_os = "windows", not(test))))]
    None
}

pub fn banner(conflicts: &[Conflict], limit: Option<usize>, cx: &gpui::App) -> Option<gpui::Div> {
    use crate::format::counted;
    use crate::theme::{CONTROL, Themed as _};
    use crate::widgets::{Type as _, icon, keycap_exact};
    use gpui::{
        InteractiveElement as _, ParentElement as _, Styled as _, div, prelude::FluentBuilder as _,
        px,
    };

    if conflicts.is_empty() {
        return None;
    }
    let p = cx.palette();
    let total = conflicts.len();
    let shown = limit.map_or(total, |n| total.min(n));
    let hidden = total.saturating_sub(shown);
    let heading = if total == 1 {
        "1 shortcut conflicts with your system".to_owned()
    } else {
        format!(
            "{} conflict with your system",
            counted(total as u64, "shortcut")
        )
    };
    Some(
        div()
            .debug_selector(|| "shortcut conflicts".into())
            .flex_none()
            .p(px(12.))
            .rounded(px(CONTROL))
            .bg(p.panel)
            .border_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("icons/triangle-alert.svg", 16., p.ask))
                    .child(div().t13().medium().text_color(p.text).child(heading)),
            )
            .children(conflicts.iter().take(shown).map(|c| {
                div()
                    .debug_selector(|| format!("conflict {}", c.key))
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_none()
                            .pt(px(1.))
                            .child(keycap_exact(c.key.clone(), cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .t12()
                                    .medium()
                                    .text_color(p.text)
                                    .child(format!("{} (used by {})", c.action, c.owner)),
                            )
                            .child(div().t12().text_color(p.text_2).child(c.advice.clone())),
                    )
            }))
            .when(hidden > 0, |d| {
                d.child(
                    div()
                        .t12()
                        .text_color(p.text_3)
                        .child(format!("+{hidden} more in Keys (Ctrl+/)")),
                )
            }),
    )
}

#[cfg(all(target_os = "linux", not(test)))]
fn platform_binds(_bindings: &[Binding]) -> Vec<SystemBind> {
    let mut binds = Vec::new();
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        && let Some(out) = run_command("hyprctl", &["binds", "-j"])
    {
        binds.extend(parse_hyprland(&out));
    }
    if std::env::var_os("SWAYSOCK").is_some()
        && let Some(out) = run_command("swaymsg", &["-t", "get_config"])
    {
        binds.extend(parse_sway(&out));
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if (desktop.contains("gnome") || desktop.contains("ubuntu"))
        && let Some(out) = run_command(
            "gsettings",
            &["list-recursively", "org.gnome.desktop.wm.keybindings"],
        )
    {
        binds.extend(parse_gsettings(&out, "GNOME"));
    }
    if desktop.contains("gnome") || desktop.contains("ubuntu") {
        for schema in [
            "org.gnome.settings-daemon.plugins.media-keys",
            "org.gnome.shell.keybindings",
        ] {
            if let Some(out) = run_command("gsettings", &["list-recursively", schema]) {
                binds.extend(parse_gsettings(&out, "GNOME"));
            }
        }
    }
    if desktop.contains("kde")
        && let Some(home) = home_dir()
        && let Ok(text) = std::fs::read_to_string(home.join(".config/kglobalshortcutsrc"))
    {
        binds.extend(parse_kde(&text));
    }
    if let Some(home) = home_dir() {
        let fcitx_dir = home.join(".config/fcitx5");
        let im_env = im_env_string();
        if (im_env.contains("fcitx") || fcitx_dir.is_dir()) && fcitx5_active(&im_env) {
            let main = std::fs::read_to_string(fcitx_dir.join("config")).unwrap_or_default();
            let unicode =
                std::fs::read_to_string(fcitx_dir.join("conf/unicode.conf")).unwrap_or_default();
            let keyboard =
                std::fs::read_to_string(fcitx_dir.join("conf/keyboard.conf")).unwrap_or_default();
            let quickphrase = std::fs::read_to_string(fcitx_dir.join("conf/quickphrase.conf"))
                .unwrap_or_default();
            let clipboard =
                std::fs::read_to_string(fcitx_dir.join("conf/clipboard.conf")).unwrap_or_default();
            binds.extend(parse_fcitx5(
                &main,
                &unicode,
                &keyboard,
                &quickphrase,
                &clipboard,
            ));
        }
        if im_env.contains("ibus") {
            let emoji = run_command(
                "gsettings",
                &["get", "org.freedesktop.ibus.panel.emoji", "hotkey"],
            )
            .unwrap_or_default();
            let unicode = run_command(
                "gsettings",
                &["get", "org.freedesktop.ibus.panel.emoji", "unicode-hotkey"],
            )
            .unwrap_or_default();
            let triggers = run_command(
                "gsettings",
                &["get", "org.freedesktop.ibus.general.hotkey", "triggers"],
            )
            .unwrap_or_default();
            binds.extend(parse_ibus(&emoji, &unicode, &triggers));
        }
    }
    binds
}

#[cfg(all(target_os = "macos", not(test)))]
fn platform_binds(_bindings: &[Binding]) -> Vec<SystemBind> {
    let Some(home) = home_dir() else {
        return vec![];
    };
    let plist = home.join("Library/Preferences/com.apple.symbolichotkeys.plist");
    if !plist.is_file() {
        return vec![];
    }
    let Some(plist_str) = plist.to_str() else {
        return vec![];
    };
    let Some(json) = run_command("plutil", &["-convert", "json", "-o", "-", plist_str]) else {
        return vec![];
    };
    parse_macos_hotkeys(&json)
}

#[cfg(all(target_os = "windows", not(test)))]
fn platform_binds(bindings: &[Binding]) -> Vec<SystemBind> {
    probe_windows_hotkeys(bindings)
}

#[cfg(all(
    not(any(target_os = "linux", target_os = "macos", target_os = "windows")),
    not(test)
))]
fn platform_binds(_bindings: &[Binding]) -> Vec<SystemBind> {
    vec![]
}

#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
}

#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
fn run_command(program: &str, args: &[&str]) -> Option<String> {
    use std::process::{Command, Stdio};
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

#[cfg(all(target_os = "linux", not(test)))]
fn im_env_string() -> String {
    let mut all = String::new();
    for var in ["GTK_IM_MODULE", "QT_IM_MODULE", "XMODIFIERS"] {
        if let Ok(val) = std::env::var(var) {
            all.push(' ');
            all.push_str(&val.to_ascii_lowercase());
        }
    }
    all
}

#[cfg(all(target_os = "linux", not(test)))]
fn fcitx5_active(im_env: &str) -> bool {
    if im_env.contains("fcitx") {
        return true;
    }
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let path = entry.path().join("comm");
            std::fs::read_to_string(path)
                .map(|s| s.trim() == "fcitx5")
                .unwrap_or(false)
        })
}

#[cfg(any(target_os = "linux", test))]
pub fn parse_hyprland(json: &str) -> Vec<SystemBind> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else {
        return vec![];
    };
    let mut out = Vec::new();
    for item in items {
        let Some(modmask) = item["modmask"].as_u64() else {
            continue;
        };
        let Some(raw_key) = item["key"].as_str() else {
            continue;
        };
        let Some(key) = canonical_key(raw_key) else {
            continue;
        };
        let chord = Chord {
            shift: (modmask & 1) != 0,
            ctrl: (modmask & 4) != 0,
            alt: (modmask & 8) != 0,
            meta: (modmask & 64) != 0,
            key,
        };
        out.push(SystemBind {
            chord,
            owner: "Hyprland".into(),
            advice: "Change or unbind it in ~/.config/hypr/bindings.conf (or hyprland.conf)."
                .into(),
        });
    }
    out
}

#[cfg(any(target_os = "linux", test))]
pub fn parse_sway(config: &str) -> Vec<SystemBind> {
    let mut vars: HashMap<String, String> = HashMap::new();
    let mut out = Vec::new();
    let mut depth = 0usize;
    for raw in config.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.ends_with('{') {
            depth += 1;
            continue;
        }
        if line == "}" {
            depth = depth.saturating_sub(1);
            continue;
        }
        if depth > 0 {
            continue;
        }
        let mut words = line.split_whitespace();
        match words.next() {
            Some("set") => {
                if let (Some(name), Some(val)) = (words.next(), words.next()) {
                    vars.insert(name.to_owned(), val.to_owned());
                }
            }
            Some("bindsym") => {
                let mut spec = None;
                for word in words {
                    if word.starts_with("--") {
                        continue;
                    }
                    spec = Some(word);
                    break;
                }
                let Some(spec) = spec else { continue };
                let expanded: Vec<String> = spec
                    .split('+')
                    .map(|part| vars.get(part).cloned().unwrap_or_else(|| part.to_owned()))
                    .collect();
                if let Some(chord) = Chord::parse(&expanded.join("+")) {
                    out.push(SystemBind {
                        chord,
                        owner: "Sway".into(),
                        advice: "Change or remove this bindsym in ~/.config/sway/config.".into(),
                    });
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(any(target_os = "linux", test))]
pub fn parse_gsettings(text: &str, owner: &str) -> Vec<SystemBind> {
    let mut out = Vec::new();
    for line in text.lines() {
        for token in extract_quoted_tokens(line) {
            if let Some(chord) = parse_gtk_accel(&token) {
                out.push(SystemBind {
                    chord,
                    owner: owner.into(),
                    advice: format!(
                        "Change or clear it in {owner} Settings > Keyboard > Keyboard Shortcuts."
                    ),
                });
            }
        }
    }
    out
}

#[cfg(any(target_os = "linux", test))]
pub fn parse_ibus(emoji: &str, unicode: &str, triggers: &str) -> Vec<SystemBind> {
    let mut out = Vec::new();
    let advice = "Run ibus-setup (Emoji / General tab) to change or clear this shortcut.";
    for (raw, default) in [
        (emoji, "'<Control><Shift>e'"),
        (unicode, "'<Control><Shift>u'"),
        (triggers, ""),
    ] {
        let source = if raw.trim().is_empty() { default } else { raw };
        for token in extract_quoted_tokens(source) {
            if let Some(chord) = parse_gtk_accel(&token) {
                out.push(SystemBind {
                    chord,
                    owner: "IBus".into(),
                    advice: advice.into(),
                });
            }
        }
    }
    out
}

#[cfg(any(target_os = "linux", test))]
fn parse_gtk_accel(token: &str) -> Option<Chord> {
    let mut chord = Chord {
        ctrl: false,
        shift: false,
        alt: false,
        meta: false,
        key: String::new(),
    };
    let mut rest = token.trim();
    while let Some(after) = rest.strip_prefix('<') {
        let end = after.find('>')?;
        match after[..end].to_ascii_lowercase().as_str() {
            "control" | "ctrl" | "primary" => chord.ctrl = true,
            "shift" => chord.shift = true,
            "alt" | "mod1" => chord.alt = true,
            "super" | "meta" | "mod4" => chord.meta = true,
            _ => return None,
        }
        rest = &after[end + 1..];
    }
    chord.key = canonical_key(rest)?;
    Some(chord)
}

#[cfg(any(target_os = "linux", test))]
fn extract_quoted_tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find('\'') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('\'') else {
            break;
        };
        let token = &after[..end];
        if !token.is_empty() && token != "disabled" {
            out.push(token.to_owned());
        }
        rest = &after[end + 1..];
    }
    out
}

#[cfg(any(target_os = "linux", test))]
pub fn parse_kde(ini: &str) -> Vec<SystemBind> {
    let mut out = Vec::new();
    for raw in ini.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('[') || line.starts_with('#') {
            continue;
        }
        let Some((_, value)) = line.split_once('=') else {
            continue;
        };
        let active = value.split(',').next().unwrap_or("").trim();
        if active.is_empty() || active.eq_ignore_ascii_case("none") {
            continue;
        }
        for spec in active.split('\t') {
            if let Some(chord) = Chord::parse(spec) {
                out.push(SystemBind {
                    chord,
                    owner: "KDE Plasma".into(),
                    advice: "Change or clear it in System Settings > Keyboard > Shortcuts.".into(),
                });
            }
        }
    }
    out
}

#[cfg(any(target_os = "linux", test))]
pub fn parse_fcitx5(
    main_config: &str,
    unicode_conf: &str,
    keyboard_conf: &str,
    quickphrase_conf: &str,
    clipboard_conf: &str,
) -> Vec<SystemBind> {
    let mut out = Vec::new();
    let advice = "Change or clear it in fcitx5-configtool or ~/.config/fcitx5/.";
    let push = |out: &mut Vec<SystemBind>, spec: &str| {
        if let Some(chord) = Chord::parse(spec) {
            out.push(SystemBind {
                chord,
                owner: "fcitx5".into(),
                advice: advice.into(),
            });
        }
    };

    // Main config: [Hotkey/...] sections list numbered key bindings (0=..., 1=...).
    let mut in_hotkey = false;
    for raw in main_config.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_hotkey = line[1..line.len() - 1].starts_with("Hotkey/");
            continue;
        }
        if in_hotkey
            && let Some((_, val)) = line.split_once('=')
            && !val.trim().is_empty()
        {
            push(&mut out, val.trim());
        }
    }

    // Addon configs with known built-in defaults when not explicitly overridden.
    let addon_keys = |text: &str, section_or_key: &str, default: Option<&str>| -> Vec<String> {
        let mut found = Vec::new();
        let mut saw_key = false;
        let mut in_section = false;
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                let name = &line[1..line.len() - 1];
                in_section = name == section_or_key;
                if in_section {
                    saw_key = true;
                }
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim();
                let v = v.trim();
                if in_section {
                    if !v.is_empty() {
                        found.push(v.to_owned());
                    }
                } else if k == section_or_key {
                    saw_key = true;
                    if !v.is_empty() {
                        found.push(v.to_owned());
                    }
                }
            }
        }
        if !saw_key && let Some(def) = default {
            found.push(def.to_owned());
        }
        found
    };

    for spec in addon_keys(unicode_conf, "TriggerKey", Some("Control+Alt+Shift+U")) {
        push(&mut out, &spec);
    }
    for spec in addon_keys(keyboard_conf, "HintTrigger", Some("Control+Alt+H")) {
        push(&mut out, &spec);
    }
    for spec in addon_keys(quickphrase_conf, "TriggerKey", Some("Super+semicolon")) {
        push(&mut out, &spec);
    }
    for spec in addon_keys(clipboard_conf, "TriggerKey", Some("Control+semicolon")) {
        push(&mut out, &spec);
    }

    out
}

#[cfg(any(target_os = "macos", test))]
pub fn parse_macos_hotkeys(json: &str) -> Vec<SystemBind> {
    let Ok(root) = serde_json::from_str::<Value>(json) else {
        return vec![];
    };
    let Some(hotkeys) = root["AppleSymbolicHotKeys"].as_object() else {
        return vec![];
    };
    let mut out = Vec::new();
    for entry in hotkeys.values() {
        if entry["enabled"].as_bool() != Some(true) {
            continue;
        }
        if entry["value"]["type"].as_str() != Some("standard") {
            continue;
        }
        let Some(params) = entry["value"]["parameters"].as_array() else {
            continue;
        };
        if params.len() < 3 {
            continue;
        }
        let ascii = params[0].as_u64().unwrap_or(65535);
        let keycode = params[1].as_u64().unwrap_or(65535);
        let mods = params[2].as_u64().unwrap_or(0);
        let Some(key) = macos_key(ascii, keycode) else {
            continue;
        };
        let chord = Chord {
            shift: (mods & (1 << 17)) != 0,
            ctrl: (mods & (1 << 18)) != 0,
            alt: (mods & (1 << 19)) != 0,
            meta: (mods & (1 << 20)) != 0,
            key,
        };
        out.push(SystemBind {
            chord,
            owner: "macOS".into(),
            advice: "Change or turn it off in System Settings > Keyboard > Keyboard Shortcuts."
                .into(),
        });
    }
    out
}

#[cfg(any(target_os = "macos", test))]
fn macos_key(ascii: u64, keycode: u64) -> Option<String> {
    let by_code = match keycode {
        0 => Some("a"),
        1 => Some("s"),
        2 => Some("d"),
        3 => Some("f"),
        4 => Some("h"),
        5 => Some("g"),
        6 => Some("z"),
        7 => Some("x"),
        8 => Some("c"),
        9 => Some("v"),
        11 => Some("b"),
        12 => Some("q"),
        13 => Some("w"),
        14 => Some("e"),
        15 => Some("r"),
        16 => Some("y"),
        17 => Some("t"),
        18 => Some("1"),
        19 => Some("2"),
        20 => Some("3"),
        21 => Some("4"),
        22 => Some("6"),
        23 => Some("5"),
        25 => Some("9"),
        26 => Some("7"),
        28 => Some("8"),
        29 => Some("0"),
        30 => Some("bracketright"),
        31 => Some("o"),
        32 => Some("u"),
        33 => Some("bracketleft"),
        34 => Some("i"),
        35 => Some("p"),
        37 => Some("l"),
        38 => Some("j"),
        40 => Some("k"),
        43 => Some("comma"),
        44 => Some("slash"),
        45 => Some("n"),
        46 => Some("m"),
        47 => Some("period"),
        48 => Some("tab"),
        116 => Some("pageup"),
        120 => Some("f2"),
        121 => Some("pagedown"),
        123 => Some("left"),
        124 => Some("right"),
        125 => Some("down"),
        126 => Some("up"),
        97 => Some("f6"),
        _ => None,
    };
    if let Some(key) = by_code {
        return Some(key.to_owned());
    }
    if (32..=126).contains(&ascii) {
        let ch = (ascii as u8 as char).to_string();
        return canonical_key(&ch);
    }
    None
}

#[cfg(all(target_os = "windows", not(test)))]
fn probe_windows_hotkeys(bindings: &[Binding]) -> Vec<SystemBind> {
    const MOD_ALT: u32 = 0x0001;
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_SHIFT: u32 = 0x0004;
    const MOD_WIN: u32 = 0x0008;
    const MOD_NOREPEAT: u32 = 0x4000;
    const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;

    unsafe extern "system" {
        fn RegisterHotKey(hwnd: *mut std::ffi::c_void, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut std::ffi::c_void, id: i32) -> i32;
        fn GetLastError() -> u32;
    }

    let mut out = Vec::new();
    for (idx, binding) in bindings.iter().enumerate() {
        let Some(vk) = windows_vk(&binding.chord.key) else {
            continue;
        };
        let mut mods = MOD_NOREPEAT;
        if binding.chord.alt {
            mods |= MOD_ALT;
        }
        if binding.chord.ctrl {
            mods |= MOD_CONTROL;
        }
        if binding.chord.shift {
            mods |= MOD_SHIFT;
        }
        if binding.chord.meta {
            mods |= MOD_WIN;
        }
        let id = 0x7000 + idx as i32;
        let ok = unsafe { RegisterHotKey(std::ptr::null_mut(), id, mods, vk) };
        if ok != 0 {
            unsafe {
                UnregisterHotKey(std::ptr::null_mut(), id);
            }
        } else if unsafe { GetLastError() } == ERROR_HOTKEY_ALREADY_REGISTERED {
            out.push(SystemBind {
                chord: binding.chord.clone(),
                owner: "Windows".into(),
                advice: "Windows or another app (such as PowerToys or a GPU overlay) registered this global hotkey. Change it there.".into(),
            });
        }
    }
    out
}

#[cfg(any(target_os = "windows", test))]
fn windows_vk(key: &str) -> Option<u32> {
    match key {
        "tab" => Some(0x09),
        "pageup" => Some(0x21),
        "pagedown" => Some(0x22),
        "left" => Some(0x25),
        "up" => Some(0x26),
        "right" => Some(0x27),
        "down" => Some(0x28),
        "f2" => Some(0x71),
        "f6" => Some(0x75),
        "comma" => Some(0xBC),
        "period" => Some(0xBE),
        "slash" => Some(0xBF),
        "bracketleft" => Some(0xDB),
        "bracketright" => Some(0xDD),
        s if s.len() == 1 => {
            let b = s.as_bytes()[0].to_ascii_uppercase();
            if b.is_ascii_uppercase() || b.is_ascii_digit() {
                Some(u32::from(b))
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::called;

    #[test]
    fn parses_hyprland_and_matches_enabled_features_only() {
        // Super stands for Command, which our shortcuts have on a Mac.
        let (ours, other) = match cfg!(target_os = "macos") {
            true => (64, 4),
            false => (4, 64),
        };
        let json = serde_json::json!([
            {"modmask": ours + 1, "key": "H", "dispatcher": "exec", "arg": "foo"},
            {"modmask": ours, "key": "K", "dispatcher": "exec", "arg": "bar"},
            {"modmask": other, "key": "K", "dispatcher": "exec", "arg": "other"}
        ]);
        let system = parse_hyprland(&json.to_string());
        let bindings = app_bindings();
        let all = match_conflicts(&bindings, &system, &BTreeSet::new());
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].key, *called("Ctrl+K"));
        assert_eq!(all[1].key, *called("Ctrl+Shift+H"));
        assert_eq!(all[1].owner, "Hyprland");

        let off = BTreeSet::from([Feature::Dictation]);
        let filtered = match_conflicts(&bindings, &system, &off);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].key, *called("Ctrl+K"));
    }

    #[test]
    #[cfg_attr(target_os = "macos", ignore = "our shortcuts have Command there")]
    fn parses_sway_variables_and_ignores_modes() {
        let config = "\
set $mod Control
bindsym $mod+Shift+E exec emoji
mode \"resize\" {
    bindsym $mod+K resize shrink
}
";
        let system = parse_sway(config);
        let conflicts = match_conflicts(&app_bindings(), &system, &BTreeSet::new());
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].key, *called("Ctrl+Shift+E"));
        assert_eq!(conflicts[0].owner, "Sway");
    }

    #[test]
    #[cfg_attr(target_os = "macos", ignore = "our shortcuts have Command there")]
    fn parses_gnome_and_ibus_and_kde() {
        let gnome = "org.gnome.desktop.wm.keybindings close ['<Control>w', '<Alt>F4']\n";
        let g = match_conflicts(
            &app_bindings(),
            &parse_gsettings(gnome, "GNOME"),
            &BTreeSet::new(),
        );
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].key, "Ctrl+W");

        let ibus = parse_ibus("['<Control><Shift>e']", "['<Control><Shift>u']", "[]");
        let i = match_conflicts(&app_bindings(), &ibus, &BTreeSet::new());
        assert_eq!(i.len(), 1);
        assert_eq!(i[0].key, "Ctrl+Shift+E");
        assert_eq!(i[0].owner, "IBus");

        let kde = "[kwin]\nWindow Close=Ctrl+Shift+Q,Alt+F4,Close Window\nEmpty=none,none,Empty\n";
        let k = match_conflicts(&app_bindings(), &parse_kde(kde), &BTreeSet::new());
        assert_eq!(k.len(), 1);
        assert_eq!(k[0].key, "Ctrl+Shift+Q");
        assert_eq!(k[0].owner, "KDE Plasma");
    }

    #[test]
    #[cfg_attr(target_os = "macos", ignore = "our shortcuts have Command there")]
    fn parses_fcitx5_custom_and_cleared_hotkeys() {
        let main = "[Hotkey/TriggerKeys]\n0=Control+Shift+H\n";
        let binds = parse_fcitx5(main, "TriggerKey=\n", "HintTrigger=\n", "", "");
        let conflicts = match_conflicts(&app_bindings(), &binds, &BTreeSet::new());
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].key, "Ctrl+Shift+H");
        assert_eq!(conflicts[0].owner, "fcitx5");
    }

    #[test]
    fn parses_macos_symbolic_hotkeys_and_windows_vk_table() {
        // Our shortcuts have Command on a Mac, and Control elsewhere.
        let ours = if cfg!(target_os = "macos") {
            1 << 20
        } else {
            1 << 18
        };
        let (shift, e, k) = (1 << 17, 14, 40);
        let hotkey = |on: bool, parameters: [u32; 3]| {
            let value = serde_json::json!({"type": "standard", "parameters": parameters});
            serde_json::json!({"enabled": on, "value": value})
        };
        let plist = serde_json::json!({"AppleSymbolicHotKeys": {
            "60": hotkey(true, [101, e, ours + shift]),
            "61": hotkey(false, [107, k, ours])
        }});
        let binds = parse_macos_hotkeys(&plist.to_string());
        let conflicts = match_conflicts(&app_bindings(), &binds, &BTreeSet::new());
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].key, *crate::keys::called("Ctrl+Shift+E"));
        assert_eq!(conflicts[0].owner, "macOS");

        assert_eq!(windows_vk("h"), Some(b'H' as u32));
        assert_eq!(windows_vk("f2"), Some(0x71));
        assert_eq!(windows_vk("slash"), Some(0xBF));
        assert_eq!(windows_vk("up"), Some(0x26));
        assert_eq!(windows_vk("down"), Some(0x28));

        let alt_up = Chord::parse("Alt+Up").unwrap();
        assert!(alt_up.alt && alt_up.key == "up");
    }
}
