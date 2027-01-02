//! Every key of the window. A key goes to the deepest context that has it, and to the last binding within one context.

use crate::panel::{TABS, Tab};
use crate::transcript::{Named, Wish};
use bc_proto::{Approach, Feature, ItemId, ProjectId, ThreadId};
use gpui::{
    Action, App, Global, KeyBinding, KeyDownEvent, KeyUpEvent, NoAction, SharedString,
    WeakFocusHandle, Window, actions,
};
use gpui_component::input;
use std::time::{Duration, Instant};

actions!(
    bc,
    [
        /// A Mac asks for it. Elsewhere the window is closed.
        Quit,
        NewThread,
        NewThreadIn,
        AddProject,
        ContinueSession,
        ShowBrowserTabs,
        ShowLinks,
        TickTab,
        AcceptSuggestion,
        FocusPrompts,
        FilterThreads,
        /// In the conversation, or in what the panel has open.
        Find,
        PreviousPrompt,
        NextPrompt,
        ToggleSidebar,
        NextThread,
        PreviousThread,
        NextNeedsYou,
        PickAccount,
        PickModel,
        PickEffort,
        ToggleWorktree,
        ToggleAgentTerminal,
        /// The settings that say where new threads start.
        ShowStarts,
        ShowSkills,
        /// Begins to listen, or ends it.
        Dictate,
        /// Translates the composer draft in place.
        Translate,
        ToggleTranslateDictation,
        ToggleTranslateOnSend,
        ShowTranslation,
        StopTurn,
        /// Closes the top layer, else stops the turn when the composer is empty.
        Back,
        NextPart,
        PreviousPart,
        ShowKeys,
        ShowPhone,
        ShowSettings,
        ShowFeatures,
        ShowLayout,
        UseAccounts,
        /// Those that are ticked.
        ResumeAgents,
        /// Another window takes the place of this one.
        Reload,
        /// In a list: move, and act on the row.
        Up,
        Left,
        Right,
        Remove,
        Down,
        PageUp,
        PageDown,
        First,
        Last,
        Pick,
        SetDefault,
        CopyRow,
        /// In the card: mark a choice, allow, deny.
        Toggle,
        Allow,
        Deny,
        /// In the add-project dialog.
        Descend,
        Ascend,
        AddFolder,
        /// In a terminal, where the keys without Shift are the program's.
        CopyText,
        PasteText,
        EndShell,
        /// In the changes of a thread.
        ReadAgain,
    ]
);

/// The row of the sidebar to open, from 0.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct OpenRow(pub usize);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct NewInProject(pub ProjectId);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct FoldAll(pub bool);

/// Forgets the order that the person gave the threads of a project, or with `None` the projects.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct SortAgain(pub Option<ProjectId>);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct TurnOff(pub Feature);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub(crate) struct SetAgentView(pub crate::pane::AgentView);

/// The choice of the card to pick, from 0.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct Choose(pub usize);

/// The tab of the panel to open, to go to, or to close from inside.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct OpenTab(pub Tab);

/// The thread to rename. `None` is the open one.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct RenameThread(pub Option<ThreadId>);

/// The thread to snooze (or unsnooze when `None` and already snoozed). `None` is the open one.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct SnoozeThread(pub Option<ThreadId>);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct UnsnoozeThread(pub ThreadId);

/// All that are open in this project.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct SnoozeProject(pub ProjectId);

/// All that are snoozed in it, whenever that was.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct UnsnoozeProject(pub ProjectId);

/// The thread to close. `None` is the open one.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct CloseThread(pub Option<ThreadId>);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct ReopenThread(pub ThreadId);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct RemoveWorktree(pub ThreadId);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct OpenThread(pub ThreadId);

/// Where new threads of this project start: in a worktree or not, or as in the settings.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct StartHere(pub ProjectId, pub Option<bool>);

/// How the thread that is open goes about its work, or the one that is being written.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct WorkWith(pub Approach);

/// A picture of the thread to open large: the item that has it, and which of its pictures.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct ShowPicture(pub ItemId, pub usize);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub enum UsePrompt {
    Reveal(ItemId),
    Pending(bc_proto::RequestId),
    Write(bc_proto::Prompt),
}

/// A path and the document that names it, if any.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct OpenFile(pub Named, pub Wish, pub Option<gpui::EntityId>);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct CopyLink(pub SharedString);

/// To the right, or to the left, in lines that are longer than there is room.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct Aside(pub bool);

/// Key contexts. A view that handles a key sets its own with `key_context`.
pub(crate) mod context {
    pub const SHELL: &str = "Shell";
    /// The shell too, while a dialog is open.
    pub const COVERED: &str = "Covered";
    pub const SIDEBAR: &str = "Sidebar";
    pub const TRANSCRIPT: &str = "Transcript";
    /// The bar over a transcript with the words to look for in it.
    pub const FIND: &str = "Find";
    pub const COMPOSER: &str = "Composer";
    /// An open question or approval.
    pub const CARD: &str = "Card";
    /// Beside the conversation or over it.
    pub const PANEL: &str = "Panel";
    /// It gets every key for itself but those that `bind` keeps for the window everywhere.
    pub const TERMINAL: &str = "Terminal";
    /// A terminal too, but also when no shell runs in it.
    pub const SCREEN: &str = "Screen";
    pub const CHANGES: &str = "Changes";
    /// All those of a thread.
    pub const PICTURES: &str = "Pictures";
    pub const PROMPTS: &str = "Prompts";
    pub const WORKTREES: &str = "Worktrees";
    /// Whatever `focus_stop` made reachable. GPUI presses it when Enter or Space is released, after the binding of a
    /// view around it ran on key down. So those exclude it, and a key press never moves the focus to a button.
    pub const BUTTON: &str = "Button";
    /// A list that opens over the window and has a text field.
    pub const PICKER: &str = "Picker";
    pub const RENAME: &str = "Rename";
    /// Whether to close a thread in which something runs.
    pub const CLOSE: &str = "Close";
    /// Which of the agents that were cut go on.
    pub const RESUME: &str = "Resume";
    pub const VERSION: &str = "Version";
    pub const FEATURES: &str = "Features";
    pub const THEMES: &str = "Themes";
    pub const CHOOSE_LAYOUT: &str = "ChooseLayout";
    /// The programs that can write down what the person says.
    pub const SCRIBES: &str = "Scribes";
    /// Prompt translation settings.
    pub const TRANSLATION: &str = "Translation";
    pub const SHORTCUTS: &str = "Shortcuts";
    /// Recording a new keystroke in Settings > Shortcuts.
    pub const CAPTURE: &str = "Capture";
    pub const ACCOUNTS: &str = "Accounts";
    pub const ADD_PROJECT: &str = "AddProject";
    pub const BROWSER_TABS: &str = "BrowserTabs";
    pub const LINKS: &str = "Links";
    pub const SESSIONS: &str = "Sessions";
    /// The cards of the closed threads, and the field that filters them.
    pub const CLOSED: &str = "Closed";
    pub const TILES: &str = "Tiles";
    pub const PHOTO: &str = "Photo";
    pub const KEYS: &str = "Keys";
    pub const PHONES: &str = "Phones";
}

/// What a key would write into a field.
pub(crate) fn typed(event: &KeyDownEvent) -> Option<&str> {
    let key = &event.keystroke;
    let held = key.modifiers.control || key.modifiers.alt || key.modifiers.platform;
    let text = key.key_char.as_deref().filter(|_| !held)?;
    (!text.trim().is_empty() && !text.contains(char::is_control)).then_some(text)
}

/// Whether the focus is somewhere in one of those.
pub(crate) fn in_part(window: &Window, part: &str) -> bool {
    window.context_stack().iter().any(|c| c.contains(part))
}

/// The key that is down. It goes on sending presses, and by then something else may be there to take them: the next
/// question, the next picture, or the running turn behind a dialog that the first press closed.
struct Held {
    key: String,
    focus: Option<WeakFocusHandle>,
    last: Instant,
    again: bool,
}
impl Global for Held {}

/// A run of Escapes that began in the panel or in the find bar, or that cleared the composer. Whoever goes back step by
/// step often presses it once more than there are steps, and that must not stop the agent. Any other key or a click ends
/// the run.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Leaving {
    /// The last one was for one of them.
    Step,
    /// The last one came after it, and stopped nothing.
    Nothing,
}
impl Global for Leaving {}

pub(crate) fn leaving(cx: &App) -> Option<Leaving> {
    cx.try_global().copied()
}

/// An Escape closed something from outside of it.
pub(crate) fn stepped(cx: &mut App) {
    cx.set_global(Leaving::Step);
}

/// Another key, or a click.
pub(crate) fn stay(cx: &mut App) {
    if cx.has_global::<Leaving>() {
        cx.remove_global::<Leaving>();
    }
}

/// Lets it act only where it was pressed. When a release got lost, a second without a press ends it too.
fn watch(cx: &mut App) {
    let watch = cx.intercept_keystrokes(|event, window, cx| {
        let key = event.keystroke.key.clone();
        let last = cx.background_executor().now();
        let here = window.focused(cx).map(|focus| focus.downgrade());
        let before = cx
            .try_global::<Held>()
            .filter(|h| h.key == key && last.duration_since(h.last) < Duration::from_secs(1))
            .map(|h| h.focus.clone());
        let again = before.is_some();
        let focus = before.unwrap_or_else(|| here.clone());
        // Tab is there to move the focus.
        if focus != here && key != "tab" {
            cx.stop_propagation();
        }
        if key != "escape" {
            stay(cx);
        } else if in_part(window, context::PANEL) || in_part(window, context::FIND) {
            cx.set_global(Leaving::Step);
        } else if !again && leaving(cx).is_some() {
            cx.set_global(Leaving::Nothing);
            window.refresh();
        }
        cx.set_global(Held {
            key,
            focus,
            last,
            again,
        });
    });
    watch.detach();
}

/// For the view that fills the window, which hears of every key. Enter and Space press the button that has the focus when
/// they go up. That has to be the one on which they went down, with no other key since then.
pub(crate) fn released(event: &KeyUpEvent, window: &mut Window, cx: &mut App) {
    let here = window.focused(cx).map(|focus| focus.downgrade());
    let last = cx
        .try_global::<Held>()
        .filter(|held| held.key == event.keystroke.key);
    if last.is_none_or(|held| held.focus != here) {
        window.prevent_default();
    }
    if last.is_some() {
        cx.remove_global::<Held>();
    }
}

/// Whether this press comes from a key that stayed down. What nobody can take back happens only with the first.
pub(crate) fn held(cx: &App) -> bool {
    cx.try_global::<Held>().is_some_and(|h| h.again)
}

/// What the person reads for a key, or in a sentence with one in it. A Mac has Command where the others have Control,
/// except where the system wants Command for itself.
pub(crate) fn called(label: &'static str) -> SharedString {
    let own = ["Ctrl+Tab", "Ctrl+Shift+Tab", "Ctrl+Shift+Q"];
    match cfg!(target_os = "macos") && !own.contains(&label) {
        true => label.replace("Ctrl", "Cmd").into(),
        false => label.into(),
    }
}

/// A key press, by the name that it has in a test. As in the names of the keys, a Mac has Command for Control.
#[cfg(test)]
pub(crate) fn pressed(key: &str) -> gpui::Keystroke {
    let own = ["ctrl-tab", "ctrl-shift-tab", "ctrl-shift-q"];
    let here = match own.contains(&key) {
        true => key.into(),
        false => key.replace("ctrl-", "secondary-"),
    };
    gpui::Keystroke::parse(&here).unwrap()
}

/// Once, after `gpui_component::init`: at equal depth the later binding wins.
struct BaseBindings(Vec<KeyBinding>);
impl Global for BaseBindings {}

pub fn bind(cx: &mut App) {
    watch(cx);
    if !cx.has_global::<BaseBindings>() {
        let base: Vec<KeyBinding> = cx.key_bindings().borrow().bindings().cloned().collect();
        cx.set_global(BaseBindings(base));
    }
    bind_all(cx);
}

pub fn rebind(cx: &mut App) {
    if let Some(base) = cx.try_global::<BaseBindings>().map(|b| b.0.clone()) {
        cx.clear_key_bindings();
        cx.bind_keys(base);
    }
    bind_all(cx);
}

fn bind_all(cx: &mut App) {
    use crate::shortcuts::{Command, CustomShortcuts, to_gpui};
    let custom = cx
        .try_global::<CustomShortcuts>()
        .cloned()
        .unwrap_or_default();
    let k = |cmd: Command| to_gpui(&custom.key(cmd));
    // A terminal gets these keys for itself, and leaves the window the others.
    let global = Some("!Terminal && !Picker && !Capture");
    let always = Some("!Picker && !Capture");
    // There it closes the picture.
    let thread = Some("!Terminal && !Picker && !Photo && !Capture");
    let not_terminal = Some("!Terminal && !Capture");
    let shell_ctx = Some("Shell && !Capture");
    cx.bind_keys([
        KeyBinding::new(&k(Command::NewThread), NewThread, global),
        KeyBinding::new(&k(Command::NewThreadIn), NewThreadIn, always),
        KeyBinding::new(&k(Command::AddProject), AddProject, global),
        KeyBinding::new(&k(Command::ContinueSession), ContinueSession, always),
        KeyBinding::new(&k(Command::ShowBrowserTabs), ShowBrowserTabs, always),
        KeyBinding::new(&k(Command::ShowLinks), ShowLinks, global),
        KeyBinding::new(&k(Command::FilterThreads), FilterThreads, global),
        KeyBinding::new(&k(Command::ToggleSidebar), ToggleSidebar, global),
        KeyBinding::new(&k(Command::NextThread), NextThread, always),
        KeyBinding::new(&k(Command::PreviousThread), PreviousThread, always),
        KeyBinding::new(&k(Command::NextNeedsYou), NextNeedsYou, global),
        KeyBinding::new(&k(Command::RenameThread), RenameThread(None), global),
        KeyBinding::new(&k(Command::SnoozeThread), SnoozeThread(None), thread),
        KeyBinding::new(&k(Command::CloseThread), CloseThread(None), thread),
        KeyBinding::new(&k(Command::Find), Find, thread),
        KeyBinding::new(&k(Command::PreviousPrompt), PreviousPrompt, thread),
        KeyBinding::new(&k(Command::NextPrompt), NextPrompt, thread),
        KeyBinding::new(&k(Command::PickAccount), PickAccount, always),
        KeyBinding::new(&k(Command::PickModel), PickModel, always),
        KeyBinding::new(&k(Command::PickEffort), PickEffort, always),
        KeyBinding::new(&k(Command::ToggleWorktree), ToggleWorktree, global),
        KeyBinding::new(
            &k(Command::ToggleAgentTerminal),
            ToggleAgentTerminal,
            always,
        ),
        KeyBinding::new(&k(Command::Dictate), Dictate, always),
        KeyBinding::new(&k(Command::Translate), Translate, global),
        KeyBinding::new(&k(Command::StopTurn), StopTurn, not_terminal),
        KeyBinding::new("f6", NextPart, global),
        KeyBinding::new("shift-f6", PreviousPart, global),
        KeyBinding::new(&k(Command::ShowKeys), ShowKeys, global),
        KeyBinding::new(&k(Command::ShowSettings), ShowSettings, not_terminal),
        KeyBinding::new(&k(Command::ShowPhone), ShowPhone, always),
        KeyBinding::new(&k(Command::Reload), Reload, always),
        KeyBinding::new("escape", Back, shell_ctx),
    ]);
    // The second is what a terminal has.
    cx.bind_keys(
        ["secondary-c", "secondary-shift-c"]
            .into_iter()
            .flat_map(|key| {
                [
                    KeyBinding::new(key, input::Copy, shell_ctx),
                    KeyBinding::new(key, CopyRow, Some(context::TRANSCRIPT)),
                    KeyBinding::new(key, CopyRow, Some(context::CARD)),
                    KeyBinding::new(key, CopyRow, Some(context::CHANGES)),
                    KeyBinding::new(key, CopyRow, Some(context::PHOTO)),
                    KeyBinding::new(key, CopyRow, Some(context::PROMPTS)),
                    KeyBinding::new(key, CopyRow, Some(context::WORKTREES)),
                ]
            }),
    );
    cx.bind_keys(TABS.iter().map(|about| {
        let key = match about.tab {
            Tab::Subagents => k(Command::TabSubagents),
            Tab::Background => k(Command::TabBackground),
            Tab::Worktrees => k(Command::TabWorktrees),
            Tab::Terminal => k(Command::TabTerminal),
            Tab::Changes => k(Command::TabChanges),
            Tab::File => k(Command::TabFile),
            Tab::Pictures => k(Command::TabPictures),
            Tab::Prompts => k(Command::TabPrompts),
            #[cfg(test)]
            Tab::Sample | Tab::Console => about
                .key
                .to_ascii_lowercase()
                .replace('+', "-")
                .replace("ctrl-", "secondary-"),
        };
        KeyBinding::new(&key, OpenTab(about.tab), always)
    }));
    // This window and the component library have these everywhere.
    cx.bind_keys(
        ["escape", "tab", "shift-tab", "ctrl-c"]
            .map(|key| KeyBinding::new(key, NoAction, Some(context::TERMINAL))),
    );
    cx.bind_keys(
        (1..=9).map(|n| KeyBinding::new(&format!("secondary-{n}"), OpenRow(n - 1), global)),
    );

    for list in [
        context::SIDEBAR,
        context::TRANSCRIPT,
        context::KEYS,
        context::RESUME,
        "Panel && !Terminal",
        context::PHONES,
        context::FEATURES,
        context::THEMES,
        context::SCRIBES,
        context::TRANSLATION,
        context::SHORTCUTS,
    ] {
        let row = format!("{list} && !{}", context::BUTTON);
        cx.bind_keys([
            KeyBinding::new("up", Up, Some(list)),
            KeyBinding::new("down", Down, Some(list)),
            KeyBinding::new("pageup", PageUp, Some(list)),
            KeyBinding::new("pagedown", PageDown, Some(list)),
            KeyBinding::new("home", First, Some(list)),
            KeyBinding::new("end", Last, Some(list)),
            KeyBinding::new("enter", Pick, Some(&row)),
        ]);
    }
    cx.bind_keys([
        KeyBinding::new("delete", Remove, Some(context::PHONES)),
        KeyBinding::new("delete", Remove, Some(context::PROMPTS)),
        KeyBinding::new("left", Left, Some(context::THEMES)),
        KeyBinding::new("right", Right, Some(context::THEMES)),
    ]);

    let screen = Some(context::SCREEN);
    cx.bind_keys([
        KeyBinding::new("secondary-shift-c", CopyText, screen),
        KeyBinding::new("shift-insert", PasteText, screen),
        KeyBinding::new("secondary-shift-v", PasteText, screen),
        KeyBinding::new("ctrl-shift-q", EndShell, screen),
        // Before the panel is the composer. F6 is the program's.
        KeyBinding::new("secondary-shift-l", PreviousPart, screen),
        KeyBinding::new("shift-pageup", PageUp, screen),
        KeyBinding::new("shift-pagedown", PageDown, screen),
    ]);

    // What every program on a Mac has. No program in a terminal can hear Command.
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-c", CopyText, screen),
        KeyBinding::new("cmd-v", PasteText, screen),
        KeyBinding::new("cmd-q", Quit, None),
    ]);
    #[cfg(target_os = "macos")]
    cx.set_menus([gpui::Menu::new("Battlecruiser")
        .items([gpui::MenuItem::action("Quit Battlecruiser", Quit)])]);

    let changes = Some(context::CHANGES);
    cx.bind_keys([
        KeyBinding::new("secondary-r", ReadAgain, changes),
        KeyBinding::new("left", Left, changes),
        KeyBinding::new("right", Right, changes),
        KeyBinding::new("shift-left", Aside(false), changes),
        KeyBinding::new("shift-right", Aside(true), changes),
    ]);

    // Its field is never far from the pictures that it filters.
    for grid in [
        context::PICTURES.to_owned(),
        format!("{} > Input", context::PICTURES),
        format!("{} > Input", context::CLOSED),
    ] {
        cx.bind_keys([
            KeyBinding::new("left", Left, Some(&grid)),
            KeyBinding::new("right", Right, Some(&grid)),
        ]);
    }

    // The card has a text field too, where these are letters.
    let card = format!("{} && !Input", context::CARD);
    let row = format!("{card} && !{}", context::BUTTON);
    cx.bind_keys([
        KeyBinding::new("up", Up, Some(&card)),
        KeyBinding::new("down", Down, Some(&card)),
        KeyBinding::new("pageup", PageUp, Some(&card)),
        KeyBinding::new("pagedown", PageDown, Some(&card)),
        KeyBinding::new("home", First, Some(&card)),
        KeyBinding::new("end", Last, Some(&card)),
        KeyBinding::new("y", Allow, Some(&card)),
        KeyBinding::new("n", Deny, Some(&card)),
        KeyBinding::new("enter", Pick, Some(&row)),
        KeyBinding::new("space", Toggle, Some(&row)),
    ]);
    cx.bind_keys((1..=9).map(|n| KeyBinding::new(&n.to_string(), Choose(n - 1), Some(&card))));

    let tiles = Some(context::TILES);
    let photo = Some(context::PHOTO);
    cx.bind_keys([
        KeyBinding::new("left", Left, tiles),
        KeyBinding::new("right", Right, tiles),
        KeyBinding::new("up", Up, tiles),
        KeyBinding::new("down", Back, tiles),
        KeyBinding::new("escape", Back, tiles),
        KeyBinding::new("delete", Remove, tiles),
        KeyBinding::new("backspace", Remove, tiles),
        KeyBinding::new("enter", Pick, tiles),
        KeyBinding::new("space", Pick, tiles),
        KeyBinding::new("left", Left, photo),
        KeyBinding::new("right", Right, photo),
        KeyBinding::new("up", Up, photo),
        KeyBinding::new("down", Down, photo),
        KeyBinding::new("pageup", PageUp, photo),
        KeyBinding::new("pagedown", PageDown, photo),
        KeyBinding::new("shift-left", Aside(false), photo),
        KeyBinding::new("shift-right", Aside(true), photo),
        KeyBinding::new("secondary-w", Back, photo),
    ]);
    let photo = format!("{} && !{}", context::PHOTO, context::BUTTON);
    cx.bind_keys([
        KeyBinding::new("space", Toggle, Some(&photo)),
        KeyBinding::new("enter", Pick, Some(&photo)),
    ]);

    // The component library binds these for macOS only.
    let text = Some("Input");
    cx.bind_keys([
        KeyBinding::new("shift-insert", input::Paste, text),
        // Again, for the menu names the last key of an action.
        KeyBinding::new("secondary-v", input::Paste, text),
        KeyBinding::new("secondary-home", input::MoveToStart, text),
        KeyBinding::new("secondary-end", input::MoveToEnd, text),
        KeyBinding::new("secondary-shift-home", input::SelectToStart, text),
        KeyBinding::new("secondary-shift-end", input::SelectToEnd, text),
        KeyBinding::new("secondary-shift-z", input::Redo, text),
    ]);

    // A text field has these keys too, and it is deeper than the view around it.
    let field = |around: &str| format!("{around} > Input");
    let own = field(context::CARD);
    cx.bind_keys([
        KeyBinding::new("enter", Pick, Some(&own)),
        KeyBinding::new("up", Up, Some(&own)),
    ]);
    let find = field(context::FIND);
    cx.bind_keys([
        KeyBinding::new("enter", Down, Some(&find)),
        KeyBinding::new("shift-enter", Up, Some(&find)),
        KeyBinding::new("down", Down, Some(&find)),
        KeyBinding::new("up", Up, Some(&find)),
        KeyBinding::new("pageup", PageUp, Some(&find)),
        KeyBinding::new("pagedown", PageDown, Some(&find)),
        KeyBinding::new("escape", Back, Some(&find)),
    ]);
    let suggestion = field("NextPrompt");
    cx.bind_keys(
        ["tab", "right"].map(|key| KeyBinding::new(key, AcceptSuggestion, Some(&suggestion))),
    );
    cx.bind_keys([KeyBinding::new(
        "tab",
        AcceptSuggestion,
        Some(&field("Slash")),
    )]);
    let composer = field(context::COMPOSER);
    cx.bind_keys([
        KeyBinding::new("pageup", PageUp, Some(&composer)),
        KeyBinding::new("pagedown", PageDown, Some(&composer)),
    ]);
    // A filter moves the cursor of its list.
    let panel = format!("{} && !{}", context::PANEL, context::FIND);
    for around in [
        context::SIDEBAR,
        &panel,
        context::PICKER,
        context::ADD_PROJECT,
        context::ACCOUNTS,
        context::SESSIONS,
        context::CLOSED,
        context::BROWSER_TABS,
        context::LINKS,
        context::SCRIBES,
    ] {
        let field = field(around);
        cx.bind_keys([
            KeyBinding::new("up", Up, Some(&field)),
            KeyBinding::new("down", Down, Some(&field)),
            KeyBinding::new("pageup", PageUp, Some(&field)),
            KeyBinding::new("pagedown", PageDown, Some(&field)),
            KeyBinding::new("enter", Pick, Some(&field)),
            KeyBinding::new("escape", Back, Some(&field)),
        ]);
    }
    cx.bind_keys([
        KeyBinding::new("tab", TickTab, Some(&field(context::BROWSER_TABS))),
        KeyBinding::new("tab", TickTab, Some(&field(context::LINKS))),
        KeyBinding::new("tab", TickTab, Some(&field(context::SESSIONS))),
        KeyBinding::new("secondary-enter", SetDefault, Some(&field(context::PICKER))),
    ]);
    for around in [context::SIDEBAR, context::CLOSED, &panel] {
        let field = field(around);
        cx.bind_keys([
            KeyBinding::new("home", First, Some(&field)),
            KeyBinding::new("end", Last, Some(&field)),
        ]);
    }
    for question in [context::VERSION, context::CLOSE] {
        let question = format!("{question} && !{}", context::BUTTON);
        cx.bind_keys([KeyBinding::new("enter", Pick, Some(&question))]);
    }
    let prompts = field(context::PROMPTS);
    cx.bind_keys([
        KeyBinding::new("secondary-c", CopyRow, Some(&prompts)),
        KeyBinding::new("tab", FocusPrompts, Some(&prompts)),
    ]);
    let rename = field(context::RENAME);
    cx.bind_keys([
        KeyBinding::new("enter", Pick, Some(&rename)),
        KeyBinding::new("escape", Back, Some(&rename)),
    ]);
    for part in [context::ACCOUNTS, &field(context::ACCOUNTS)] {
        cx.bind_keys([KeyBinding::new("secondary-enter", UseAccounts, Some(part))]);
    }
    let path = field(context::ADD_PROJECT);
    cx.bind_keys([
        KeyBinding::new("secondary-enter", ResumeAgents, Some(context::RESUME)),
        KeyBinding::new("secondary-enter", Pick, Some(context::CHOOSE_LAYOUT)),
        KeyBinding::new("tab", Descend, Some(&path)),
        KeyBinding::new("shift-tab", Ascend, Some(&path)),
        KeyBinding::new("secondary-enter", AddFolder, Some(&path)),
    ]);
}

pub(crate) struct Group {
    pub title: &'static str,
    pub of: &'static [Feature],
    pub keys: &'static [(&'static str, &'static str)],
}

pub(crate) const SHORTCUTS: [&[Group]; 2] = [
    &[
        Group {
            title: "Threads",
            of: &[],
            keys: &[
                ("Ctrl+N", "New thread"),
                ("Ctrl+Shift+N", "Choose a project"),
                ("Ctrl+O", "Add project"),
                (
                    crate::features::about(Feature::Continue).key,
                    "Continue a session",
                ),
                ("Ctrl+K", "Filter threads"),
                ("Ctrl+B", "Show or hide the sidebar"),
                ("Ctrl+Tab", "Next tab or visible thread"),
                ("Ctrl+Shift+Tab", "Previous tab or visible thread"),
                ("Ctrl+1 to Ctrl+9", "Open by number, skipping headings"),
                ("Ctrl+J", "Go to the next thread that needs you"),
                ("F2", "Rename thread"),
                ("Ctrl+S", "Snooze thread"),
                ("Ctrl+W", "Close thread"),
            ],
        },
        Group {
            title: "Window",
            of: &[],
            keys: &[
                ("F6", "Focus the next part"),
                ("Shift+F6", "Focus the previous part"),
                ("Ctrl+/", "Show keys"),
                ("Ctrl+,", "Settings"),
                ("Ctrl+Shift+R", "Reload, and what runs goes on"),
                ("Esc", "Close or go back"),
            ],
        },
        Group {
            title: "Phone",
            of: &[Feature::Phone],
            keys: &[
                (crate::features::about(Feature::Phone).key, "Phone access"),
                ("Delete", "Forget the chosen phone"),
            ],
        },
        Group {
            title: "Composer",
            of: &[],
            keys: &[
                ("Ctrl+Shift+A", "Choose an account"),
                ("Ctrl+Shift+M", "Choose a model"),
                ("Ctrl+Shift+E", "Choose effort"),
                (
                    crate::features::about(Feature::Worktree).key,
                    "Project folder or new worktree",
                ),
                ("Enter", "Send"),
                ("Shift+Enter", "New line"),
                ("Up, Down", "Earlier messages and back"),
                ("Esc twice", "Keep as unsent. Up or Ctrl+Z restores it"),
                ("Esc", "Stop when empty"),
                ("Ctrl+.", "Stop the turn"),
            ],
        },
        Group {
            title: "Chrome tabs",
            of: &[Feature::BrowserTabs],
            keys: &[
                (
                    crate::features::about(Feature::BrowserTabs).key,
                    "Add Chrome tabs",
                ),
                ("Up, Down", "Previous or next row"),
                ("PageUp, PageDown", "Move one page"),
                ("Tab", "Tick or untick and move down"),
                ("Enter", "Add the ticked tabs or this row"),
                ("Esc", "Close without adding"),
            ],
        },
        Group {
            title: "Inbox",
            of: &[Feature::Links],
            keys: &[
                (crate::features::about(Feature::Links).key, "Open inbox"),
                ("Up, Down", "Previous or next link"),
                ("Tab", "Tick or untick and move down"),
                ("Enter", "Attach to the open thread"),
                ("Esc", "Back to the thread"),
            ],
        },
        Group {
            title: "Pictures",
            of: &[],
            keys: &[
                ("Ctrl+V, Shift+Insert", "Paste text or pictures"),
                (
                    "Up, Backspace",
                    "Go to pictures from the first line or start",
                ),
                ("Tab", "Focus the picture row"),
                ("Left, Right", "Previous or next picture"),
                ("Delete, Backspace", "Remove a picture"),
                ("Enter, Space", "Open a picture"),
                ("Down, Esc", "Return to the composer"),
                ("Esc", "Cancel a send waiting for pictures"),
                ("Space", "Whole picture or its real pixels"),
                ("Up, Down", "Move a picture that is larger"),
                ("PageUp, PageDown", "Move it by a page"),
                ("Shift+Left, Shift+Right", "Move it sideways"),
                ("Enter", "Show the row of an open picture"),
                ("Ctrl+C", "Copy an open picture"),
                ("Esc, Ctrl+W", "Close a picture"),
            ],
        },
        Group {
            title: "Prompts",
            of: &[Feature::Prompts],
            keys: &[
                ("Up, Down", "Move by prompt"),
                ("PageUp, PageDown", "Move by page"),
                ("Home, End", "First or last prompt"),
                ("Enter", "Show the message or restore unsent text"),
                ("Ctrl+C", "Copy the selection or the whole prompt"),
                ("Delete", "Delete an unsent prompt"),
                ("Type, Ctrl+F", "Filter all prompts"),
                ("Tab", "Move from the filter to the list"),
                ("Esc", "Clear the filter, or return"),
            ],
        },
    ],
    &[
        Group {
            title: "Sidebar and transcript",
            of: &[],
            keys: &[
                ("Up, Down", "Move by row"),
                ("PageUp, PageDown", "Move by page"),
                ("Home, End", "First or last row"),
                ("Alt+Up", "Previous prompt"),
                ("Alt+Down", "Next prompt"),
                ("Enter", "Open, fold or unfold"),
                ("Ctrl+C, Ctrl+Shift+C", "Copy the selection, or the row"),
            ],
        },
        Group {
            title: "Find",
            of: &[],
            keys: &[
                ("Ctrl+F", "Find words"),
                ("Enter, Down", "Next match"),
                ("Shift+Enter, Up", "Previous match"),
                ("PageUp, PageDown", "Move by page"),
                ("Esc", "Close"),
            ],
        },
        Group {
            title: "Subagents and background",
            of: &[Feature::Subagents, Feature::Background],
            keys: &[
                ("Up, Down", "Move by row"),
                ("PageUp, PageDown", "Move by page"),
                ("Home, End", "First or last row"),
                ("Enter", "Open"),
                ("Esc", "Go back a step"),
            ],
        },
        Group {
            title: "Worktrees",
            of: &[Feature::Worktree],
            keys: &[
                ("Up, Down", "Move by row"),
                ("PageUp, PageDown", "Move by page"),
                ("Home, End", "First or last row"),
                ("Enter", "Open the thread"),
                ("Ctrl+C", "Copy the path of the worktree"),
                ("Esc", "Clear the filter"),
            ],
        },
        Group {
            title: "Terminal",
            of: &[Feature::Terminal],
            keys: &[
                (
                    crate::shortcuts::Command::ToggleAgentTerminal.default_key(),
                    crate::shortcuts::Command::ToggleAgentTerminal.label(),
                ),
                ("Without Shift", "Keys go to the program, all but Ctrl+Tab"),
                ("Ctrl+Shift+L", "Focus the composer beside it"),
                ("Ctrl+Shift+C", "Copy the selection"),
                ("Ctrl+Shift+V", "Paste text, as does Shift+Insert"),
                ("Shift+PageUp", "Scroll up a page"),
                ("Shift+PageDown", "Scroll down a page"),
                ("Ctrl+Shift+Q", "End the shell"),
            ],
        },
        Group {
            title: "All pictures",
            of: &[Feature::Pictures],
            keys: &[
                ("Arrows", "Move by picture"),
                ("PageUp, PageDown", "Move by page"),
                ("Home, End", "First or last picture"),
                ("Enter", "Open"),
                ("Esc", "Clear the filter, or return"),
            ],
        },
        Group {
            title: "Changes",
            of: &[Feature::Changes],
            keys: &[
                ("Enter", "Show the diff of a file"),
                ("Left, Right", "Previous or next file"),
                ("Shift+Left, Shift+Right", "Move along long lines"),
                ("Esc", "Return to the files"),
                ("Ctrl+R", "Read the changes again"),
                ("Ctrl+C", "Copy the path, diff or selection"),
            ],
        },
        Group {
            title: "Dictation",
            of: &[Feature::Dictation],
            keys: &[
                (
                    crate::features::about(Feature::Dictation).key,
                    "Dictate, and write it down",
                ),
                ("Enter", "Write it down, and send nothing yet"),
                ("Esc", "Forget what was said"),
            ],
        },
        Group {
            title: "Translation",
            of: &[Feature::Translate],
            keys: &[
                (
                    crate::features::about(Feature::Translate).key,
                    "Translate the draft",
                ),
                ("Esc", "Cancel translation"),
            ],
        },
        Group {
            title: "Next prompt",
            of: &[Feature::NextPrompt],
            keys: &[
                ("Tab, Right", "Insert the suggestion"),
                ("Esc", "Dismiss the suggestion"),
            ],
        },
        Group {
            title: "Stopped agents",
            of: &[Feature::Resume],
            keys: &[
                ("Enter", "Tick or untick the agent"),
                ("Ctrl+Enter", "Resume the ticked agents"),
                ("Esc", "Decide later"),
            ],
        },
        Group {
            title: "Settings",
            of: &[],
            keys: &[
                ("Ctrl+Tab", "Next section"),
                ("Ctrl+Shift+Tab", "Previous section"),
                ("Ctrl+,", "Cycle sections"),
                ("Up, Down", "Previous or next row"),
                ("Left, Right", "Previous or next theme"),
                ("PageUp, PageDown", "Move one page"),
                ("Enter", "Tick or untick the row"),
                ("Tab", "Next control"),
                ("Space, Enter", "Press the focused button"),
                ("Ctrl+Enter", "Use the chosen accounts"),
                ("Esc", "Close without saving accounts"),
            ],
        },
        Group {
            title: "Add project",
            of: &[],
            keys: &[
                ("Enter", "Go into the folder, or add the repository"),
                ("Ctrl+Enter", "Add the folder"),
                ("Tab", "Go into any folder"),
                ("Shift+Tab", "Go up one folder"),
            ],
        },
        Group {
            title: "Questions and approvals",
            of: &[],
            keys: &[
                ("1 to 9", "Pick a choice"),
                ("Space", "Toggle a choice"),
                ("Enter", "Answer"),
                ("Y, N", "Allow or deny"),
                ("Up, Down", "Move by choice, or scroll what is asked"),
                ("PageUp, PageDown", "Scroll by page"),
                ("Home, End", "Scroll to the start or end"),
            ],
        },
    ],
];
