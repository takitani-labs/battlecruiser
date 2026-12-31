//! Rebindable Battlecruiser shortcuts, stored in `shortcuts.json` beside the database.

use crate::conflicts::Chord;
use bc_proto::Feature;
use gpui::{App, Global, Keystroke};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    NewThread,
    NewThreadIn,
    AddProject,
    ContinueSession,
    ShowBrowserTabs,
    ShowLinks,
    FilterThreads,
    ToggleSidebar,
    NextThread,
    PreviousThread,
    NextNeedsYou,
    RenameThread,
    SnoozeThread,
    CloseThread,
    Find,
    PreviousPrompt,
    NextPrompt,
    PickAccount,
    PickModel,
    PickEffort,
    ToggleWorktree,
    ToggleAgentTerminal,
    Dictate,
    Translate,
    StopTurn,
    ShowKeys,
    ShowSettings,
    ShowPhone,
    Reload,
    TabSubagents,
    TabBackground,
    TabWorktrees,
    TabTerminal,
    TabChanges,
    TabFile,
    TabPictures,
    TabPrompts,
}

impl Command {
    pub const ALL: &[Self] = &[
        Self::NewThread,
        Self::NewThreadIn,
        Self::AddProject,
        Self::ContinueSession,
        Self::ShowBrowserTabs,
        Self::ShowLinks,
        Self::FilterThreads,
        Self::ToggleSidebar,
        Self::NextThread,
        Self::PreviousThread,
        Self::NextNeedsYou,
        Self::RenameThread,
        Self::SnoozeThread,
        Self::CloseThread,
        Self::Find,
        Self::PreviousPrompt,
        Self::NextPrompt,
        Self::PickAccount,
        Self::PickModel,
        Self::PickEffort,
        Self::ToggleWorktree,
        Self::ToggleAgentTerminal,
        Self::Dictate,
        Self::Translate,
        Self::StopTurn,
        Self::ShowKeys,
        Self::ShowSettings,
        Self::ShowPhone,
        Self::Reload,
        Self::TabSubagents,
        Self::TabBackground,
        Self::TabWorktrees,
        Self::TabTerminal,
        Self::TabChanges,
        Self::TabFile,
        Self::TabPictures,
        Self::TabPrompts,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::NewThread => "New thread",
            Self::NewThreadIn => "Choose a project",
            Self::AddProject => "Add project",
            Self::ContinueSession => "Continue a session",
            Self::ShowBrowserTabs => "Add Chrome tabs",
            Self::ShowLinks => "Open inbox",
            Self::FilterThreads => "Filter threads",
            Self::ToggleSidebar => "Show or hide the sidebar",
            Self::NextThread => "Next thread",
            Self::PreviousThread => "Previous thread",
            Self::NextNeedsYou => "Go to the next thread that needs you",
            Self::RenameThread => "Rename thread",
            Self::SnoozeThread => "Snooze thread",
            Self::CloseThread => "Close thread",
            Self::Find => "Find words",
            Self::PreviousPrompt => "Previous prompt",
            Self::NextPrompt => "Next prompt",
            Self::PickAccount => "Choose an account",
            Self::PickModel => "Choose a model",
            Self::PickEffort => "Choose effort",
            Self::ToggleWorktree => "Project folder or new worktree",
            Self::ToggleAgentTerminal => "Switch between Hybrid and the agent terminal",
            Self::Dictate => "Dictate, and write it down",
            Self::Translate => "Translate the draft",
            Self::StopTurn => "Stop the turn",
            Self::ShowKeys => "Show keys",
            Self::ShowSettings => "Settings",
            Self::ShowPhone => "Phone access",
            Self::Reload => "Reload, and what runs goes on",
            Self::TabSubagents => "Subagents tab",
            Self::TabBackground => "Background tab",
            Self::TabWorktrees => "Worktrees tab",
            Self::TabTerminal => "Terminal tab",
            Self::TabChanges => "Changes tab",
            Self::TabFile => "File tab",
            Self::TabPictures => "Pictures tab",
            Self::TabPrompts => "Prompts tab",
        }
    }

    pub const GROUPS: &[&str] = &["Threads", "Composer", "Window", "Panel"];

    pub const fn group(self) -> &'static str {
        match self {
            Self::NewThread
            | Self::NewThreadIn
            | Self::AddProject
            | Self::ContinueSession
            | Self::ShowLinks
            | Self::FilterThreads
            | Self::ToggleSidebar
            | Self::NextThread
            | Self::PreviousThread
            | Self::NextNeedsYou
            | Self::RenameThread
            | Self::SnoozeThread
            | Self::CloseThread
            | Self::Find
            | Self::PreviousPrompt
            | Self::NextPrompt => "Threads",
            Self::PickAccount
            | Self::PickModel
            | Self::PickEffort
            | Self::ToggleWorktree
            | Self::ToggleAgentTerminal
            | Self::ShowBrowserTabs
            | Self::Dictate
            | Self::Translate
            | Self::StopTurn => "Composer",
            Self::ShowKeys | Self::ShowSettings | Self::ShowPhone | Self::Reload => "Window",
            Self::TabSubagents
            | Self::TabBackground
            | Self::TabWorktrees
            | Self::TabTerminal
            | Self::TabChanges
            | Self::TabFile
            | Self::TabPictures
            | Self::TabPrompts => "Panel",
        }
    }

    pub const fn default_key(self) -> &'static str {
        match self {
            Self::NewThread => "Ctrl+N",
            Self::NewThreadIn => "Ctrl+Shift+N",
            Self::AddProject => "Ctrl+O",
            Self::ContinueSession => "Ctrl+Shift+O",
            Self::ShowBrowserTabs => "Ctrl+Shift+I",
            Self::ShowLinks => "Ctrl+L",
            Self::FilterThreads => "Ctrl+K",
            Self::ToggleSidebar => "Ctrl+B",
            Self::NextThread => "Ctrl+Tab",
            Self::PreviousThread => "Ctrl+Shift+Tab",
            Self::NextNeedsYou => "Ctrl+J",
            Self::RenameThread => "F2",
            Self::SnoozeThread => "Ctrl+S",
            Self::CloseThread => "Ctrl+W",
            Self::Find => "Ctrl+F",
            Self::PreviousPrompt => "Alt+Up",
            Self::NextPrompt => "Alt+Down",
            Self::PickAccount => "Ctrl+Shift+A",
            Self::PickModel => "Ctrl+Shift+M",
            Self::PickEffort => "Ctrl+Shift+E",
            Self::ToggleWorktree => "Ctrl+Shift+W",
            Self::ToggleAgentTerminal => "Ctrl+Shift+X",
            Self::Dictate => "Ctrl+Shift+H",
            Self::Translate => "Ctrl+Shift+K",
            Self::StopTurn => "Ctrl+.",
            Self::ShowKeys => "Ctrl+/",
            Self::ShowSettings => "Ctrl+,",
            Self::ShowPhone => "Ctrl+Shift+P",
            Self::Reload => "Ctrl+Shift+R",
            Self::TabSubagents => "Ctrl+Shift+S",
            Self::TabBackground => "Ctrl+Shift+B",
            Self::TabWorktrees => "Ctrl+Shift+J",
            Self::TabTerminal => "Ctrl+Shift+T",
            Self::TabChanges => "Ctrl+Shift+D",
            Self::TabFile => "Ctrl+Shift+F",
            Self::TabPictures => "Ctrl+Shift+G",
            Self::TabPrompts => "Ctrl+Shift+Y",
        }
    }

    pub const fn feature(self) -> Option<Feature> {
        match self {
            Self::ContinueSession => Some(Feature::Continue),
            Self::ShowBrowserTabs => Some(Feature::BrowserTabs),
            Self::ShowLinks => Some(Feature::Links),
            Self::ToggleWorktree | Self::TabWorktrees => Some(Feature::Worktree),
            Self::Dictate => Some(Feature::Dictation),
            Self::Translate => Some(Feature::Translate),
            Self::ShowPhone => Some(Feature::Phone),
            Self::TabSubagents => Some(Feature::Subagents),
            Self::TabBackground => Some(Feature::Background),
            Self::ToggleAgentTerminal | Self::TabTerminal => Some(Feature::Terminal),
            Self::TabChanges => Some(Feature::Changes),
            Self::TabFile => Some(Feature::File),
            Self::TabPictures => Some(Feature::Pictures),
            Self::TabPrompts => Some(Feature::Prompts),
            _ => None,
        }
    }

    pub fn platform_default(self) -> String {
        crate::keys::called(self.default_key()).to_string()
    }

    /// Maps a default key string from `SHORTCUTS` or `TABS` back to its rebindable `Command`.
    pub fn by_default(key: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.default_key() == key)
    }
}

#[derive(Clone, Default)]
pub struct CustomShortcuts {
    path: Option<PathBuf>,
    overrides: BTreeMap<Command, String>,
}

impl Global for CustomShortcuts {}

impl CustomShortcuts {
    pub fn load(path: PathBuf) -> Self {
        let mut overrides = BTreeMap::new();
        if let Ok(bytes) = fs::read(&path)
            && let Ok(raw) = serde_json::from_slice::<BTreeMap<Command, String>>(&bytes)
        {
            let mut taken = HashMap::new();
            for (cmd, display) in raw {
                if let Some(chord) = Chord::parse(&display)
                    && !is_reserved(&display)
                    && display != cmd.platform_default()
                {
                    taken.insert(chord, cmd);
                    overrides.insert(cmd, display);
                }
            }
            for &cmd in Command::ALL {
                if overrides.contains_key(&cmd) {
                    continue;
                }
                let mut key = cmd.platform_default();
                while let Some(other) = Chord::parse(&key).and_then(|chord| taken.remove(&chord)) {
                    key = other.platform_default();
                }
                if key != cmd.platform_default() {
                    overrides.insert(cmd, key);
                }
            }
        }
        Self {
            path: Some(path),
            overrides,
        }
    }

    pub fn key(&self, cmd: Command) -> String {
        self.overrides
            .get(&cmd)
            .cloned()
            .unwrap_or_else(|| cmd.platform_default())
    }

    pub fn is_custom(&self, cmd: Command) -> bool {
        self.overrides.contains_key(&cmd)
    }

    pub fn has_any(&self) -> bool {
        !self.overrides.is_empty()
    }

    pub fn set(&mut self, cmd: Command, display: String) {
        if display == cmd.platform_default() {
            self.overrides.remove(&cmd);
        } else {
            self.overrides.insert(cmd, display);
        }
        self.save();
    }

    /// Assigns `display` to `cmd`, and if `swap_with` already held it, moves `swap_with` to `cmd`'s previous key.
    pub fn set_or_swap(&mut self, cmd: Command, display: String, swap_with: Option<Command>) {
        let previous = self.key(cmd);
        if let Some(other) = swap_with
            && other != cmd
        {
            if previous == other.platform_default() {
                self.overrides.remove(&other);
            } else {
                self.overrides.insert(other, previous);
            }
        }
        self.set(cmd, display);
    }

    pub fn reset(&mut self, cmd: Command) {
        if self.overrides.remove(&cmd).is_some() {
            self.save();
        }
    }

    pub fn reset_all(&mut self) {
        if !self.overrides.is_empty() {
            self.overrides.clear();
            self.save();
        }
    }

    pub fn internal_conflict(
        &self,
        for_cmd: Command,
        display: &str,
        off: &BTreeSet<Feature>,
    ) -> Option<Command> {
        let wanted = Chord::parse(display)?;
        for &cmd in Command::ALL {
            if cmd == for_cmd {
                continue;
            }
            if cmd.feature().is_some_and(|f| off.contains(&f)) {
                continue;
            }
            if Chord::parse(&self.key(cmd)).as_ref() == Some(&wanted) {
                return Some(cmd);
            }
        }
        None
    }

    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let Ok(bytes) = serde_json::to_vec_pretty(&self.overrides) else {
            return;
        };
        let _ = write_atomic(path, &bytes);
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path)
}

pub fn key_of(cmd: Command, cx: &App) -> String {
    cx.try_global::<CustomShortcuts>()
        .map_or_else(|| cmd.platform_default(), |s| s.key(cmd))
}

pub fn display_for_default(default: &'static str, cx: &App) -> String {
    match Command::by_default(default) {
        Some(cmd) => key_of(cmd, cx),
        None => crate::keys::called(default).to_string(),
    }
}

/// Converts a display shortcut like `"Ctrl+Shift+H"` to GPUI's syntax `"ctrl-shift-h"`.
pub fn to_gpui(display: &str) -> String {
    display
        .split('+')
        .map(|part| match part.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "ctrl".to_owned(),
            "shift" => "shift".to_owned(),
            "alt" | "option" => "alt".to_owned(),
            "cmd" | "command" | "super" | "meta" | "win" => "cmd".to_owned(),
            other => other.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("-")
}

#[derive(Debug, PartialEq, Eq)]
pub enum Captured {
    Cancel,
    Ignore,
    Reserved(&'static str),
    Ready(String),
}

/// Translates a pressed GPUI `Keystroke` into a canonical display shortcut string.
pub fn capture_keystroke(k: &Keystroke) -> Captured {
    let raw = k.key.as_str();
    if raw.eq_ignore_ascii_case("escape")
        && !k.modifiers.control
        && !k.modifiers.alt
        && !k.modifiers.platform
    {
        return Captured::Cancel;
    }
    if matches!(
        raw.to_ascii_lowercase().as_str(),
        "control" | "shift" | "alt" | "platform" | "meta" | "super" | "command" | ""
    ) {
        return Captured::Ignore;
    }
    let Some(key) = display_key(raw) else {
        return Captured::Reserved(
            "Use a letter, number, arrow, bracket, Tab, punctuation, or F1 to F12.",
        );
    };
    let is_fn = key.starts_with('F') && key.len() >= 2 && key[1..].parse::<u8>().is_ok();
    let has_mod = k.modifiers.control || k.modifiers.alt || k.modifiers.platform;
    if !has_mod && !is_fn {
        return Captured::Reserved(
            "Include Ctrl, Alt, or Super (or use a function key F1 to F12).",
        );
    }
    let mut parts = Vec::new();
    if k.modifiers.control {
        parts.push("Ctrl".to_owned());
    }
    if k.modifiers.alt {
        parts.push("Alt".to_owned());
    }
    if k.modifiers.platform {
        parts.push(if cfg!(target_os = "macos") {
            "Cmd".to_owned()
        } else {
            "Super".to_owned()
        });
    }
    if k.modifiers.shift {
        parts.push("Shift".to_owned());
    }
    parts.push(key);
    let display = parts.join("+");
    if is_reserved(&display) {
        return Captured::Reserved("That shortcut is reserved for editing.");
    }
    Captured::Ready(display)
}

fn display_key(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "tab" => Some("Tab".into()),
        "up" => Some("Up".into()),
        "down" => Some("Down".into()),
        "left" => Some("Left".into()),
        "right" => Some("Right".into()),
        "pageup" => Some("PageUp".into()),
        "pagedown" => Some("PageDown".into()),
        "[" | "bracketleft" => Some("[".into()),
        "]" | "bracketright" => Some("]".into()),
        "/" | "slash" => Some("/".into()),
        "," | "comma" => Some(",".into()),
        "." | "period" => Some(".".into()),
        ";" | "semicolon" => Some(";".into()),
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic() => Some(s.to_ascii_uppercase()),
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_digit() => Some(s.to_owned()),
        s if s.starts_with('f')
            && s.len() <= 3
            && s[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) =>
        {
            Some(s.to_ascii_uppercase())
        }
        _ => None,
    }
}

fn is_reserved(display: &str) -> bool {
    matches!(
        display,
        "Ctrl+C"
            | "Ctrl+V"
            | "Ctrl+X"
            | "Ctrl+Z"
            | "Ctrl+A"
            | "Cmd+C"
            | "Cmd+V"
            | "Cmd+X"
            | "Cmd+Z"
            | "Cmd+A"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::called;
    use Command::{Dictate, TabPrompts, Translate};

    fn load(bindings: &[(Command, &'static str)]) -> std::io::Result<CustomShortcuts> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("shortcuts.json");
        let mut saved = CustomShortcuts::load(path.clone());
        for &(cmd, key) in bindings {
            saved.set(cmd, called(key).to_string());
        }
        Ok(CustomShortcuts::load(path))
    }

    #[test]
    fn a_new_command_swaps_defaults_with_the_saved_override() -> std::io::Result<()> {
        let keys = load(&[(Dictate, "Ctrl+Shift+Y")])?;
        assert_eq!(keys.key(Dictate), *called("Ctrl+Shift+Y"));
        assert_eq!(keys.key(TabPrompts), *called("Ctrl+Shift+H"));
        Ok(())
    }

    #[test]
    fn a_new_command_follows_two_saved_overrides() -> std::io::Result<()> {
        let keys = load(&[(Dictate, "Ctrl+Shift+Y"), (Translate, "Ctrl+Shift+H")])?;
        assert_eq!(keys.key(Dictate), *called("Ctrl+Shift+Y"));
        assert_eq!(keys.key(Translate), *called("Ctrl+Shift+H"));
        assert_eq!(keys.key(TabPrompts), *called("Ctrl+Shift+K"));
        Ok(())
    }

    #[test]
    fn a_command_with_its_own_key_keeps_it_on_load() -> std::io::Result<()> {
        let keys = load(&[(Dictate, "Ctrl+Shift+Y"), (TabPrompts, "F4")])?;
        assert_eq!(keys.key(Dictate), *called("Ctrl+Shift+Y"));
        assert_eq!(keys.key(TabPrompts), "F4");
        Ok(())
    }

    #[test]
    fn duplicate_keys_load_without_changing_either_override() -> std::io::Result<()> {
        let keys = load(&[(Dictate, "Ctrl+Shift+Y"), (Translate, "Ctrl+Shift+Y")])?;
        assert_eq!(keys.key(Dictate), *called("Ctrl+Shift+Y"));
        assert_eq!(keys.key(Translate), *called("Ctrl+Shift+Y"));
        assert_ne!(keys.key(TabPrompts), *called("Ctrl+Shift+Y"));
        Ok(())
    }

    #[test]
    fn saves_loads_swaps_and_resets_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shortcuts.json");
        let mut s = CustomShortcuts::load(path.clone());
        assert!(!s.has_any());
        assert_eq!(s.key(Command::Dictate), *called("Ctrl+Shift+H"));

        s.set(Command::Dictate, "Ctrl+Alt+D".into());
        assert!(s.is_custom(Command::Dictate));
        assert_eq!(s.key(Command::Dictate), "Ctrl+Alt+D");

        let loaded = CustomShortcuts::load(path.clone());
        assert_eq!(loaded.key(Command::Dictate), "Ctrl+Alt+D");

        // Internal conflict detection and swap.
        let k = called("Ctrl+K");
        let hit = s.internal_conflict(Command::NewThread, &k, &BTreeSet::new());
        assert_eq!(hit, Some(Command::FilterThreads));
        s.set_or_swap(Command::NewThread, k.to_string(), hit);
        assert_eq!(s.key(Command::NewThread), *k);
        assert_eq!(s.key(Command::FilterThreads), *called("Ctrl+N"));

        s.reset_all();
        assert!(!s.has_any());
        let reloaded = CustomShortcuts::load(path);
        assert!(!reloaded.has_any());
    }

    #[test]
    fn converts_display_and_captures_keystrokes() {
        assert_eq!(to_gpui("Ctrl+Shift+H"), "ctrl-shift-h");
        assert_eq!(to_gpui("Ctrl+/"), "ctrl-/");
        assert_eq!(to_gpui("F2"), "f2");

        let esc = Keystroke::parse("escape").unwrap();
        assert_eq!(capture_keystroke(&esc), Captured::Cancel);

        let plain = Keystroke::parse("a").unwrap();
        assert!(matches!(capture_keystroke(&plain), Captured::Reserved(_)));

        let copy = Keystroke::parse("ctrl-c").unwrap();
        assert!(matches!(capture_keystroke(&copy), Captured::Reserved(_)));

        let custom = Keystroke::parse("ctrl-alt-d").unwrap();
        assert_eq!(
            capture_keystroke(&custom),
            Captured::Ready("Ctrl+Alt+D".into())
        );

        let f4 = Keystroke::parse("f4").unwrap();
        assert_eq!(capture_keystroke(&f4), Captured::Ready("F4".into()));

        assert_eq!(to_gpui("Alt+Up"), "alt-up");
        assert_eq!(to_gpui("Alt+Down"), "alt-down");
        let alt_up = Keystroke::parse("alt-up").unwrap();
        assert_eq!(capture_keystroke(&alt_up), Captured::Ready("Alt+Up".into()));
    }
}
