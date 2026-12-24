//! Every key of the window. A key goes to the deepest context that has it, and to the last binding within one context.

use gpui::{Action, App, KeyBinding, Window, actions};
use gpui_component::input;

actions!(
    bc,
    [
        NewThread,
        NewThreadIn,
        AddProject,
        FilterThreads,
        ToggleSidebar,
        NextThread,
        PreviousThread,
        NextNeedsYou,
        RenameThread,
        PickAccount,
        PickModel,
        PickEffort,
        StopTurn,
        /// Closes the top layer, else stops the turn when the composer is empty.
        Back,
        NextPart,
        PreviousPart,
        ShowKeys,
        /// In a list: move, and act on the row.
        Up,
        Down,
        PageUp,
        PageDown,
        First,
        Last,
        Pick,
        CopyRow,
        /// In the card: mark a choice, allow, deny.
        Toggle,
        Allow,
        Deny,
        /// In the add-project dialog.
        Descend,
        Ascend,
    ]
);

/// The row of the sidebar to open, from 0.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct OpenRow(pub usize);

/// The choice of the card to pick, from 0.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = bc, no_json)]
pub struct Choose(pub usize);

/// Key contexts. A view that handles a key sets its own with `key_context`.
pub(crate) mod context {
    pub const SHELL: &str = "Shell";
    pub const SIDEBAR: &str = "Sidebar";
    pub const TRANSCRIPT: &str = "Transcript";
    pub const COMPOSER: &str = "Composer";
    /// An open question or approval.
    pub const CARD: &str = "Card";
    /// Whatever `focus_stop` made reachable. GPUI presses it when Enter or Space is released, after the binding of a
    /// view around it ran on key down. So those exclude it, and a key press never moves the focus to a button.
    pub const BUTTON: &str = "Button";
    /// A list that opens over the window and has a text field.
    pub const PICKER: &str = "Picker";
    pub const RENAME: &str = "Rename";
    pub const ADD_PROJECT: &str = "AddProject";
    pub const KEYS: &str = "Keys";
}

/// Whether the focus is somewhere in one of those.
pub(crate) fn in_part(window: &Window, part: &str) -> bool {
    window.context_stack().iter().any(|c| c.contains(part))
}

/// Once, after `gpui_component::init`: at equal depth the later binding wins.
pub fn bind(cx: &mut App) {
    // The terminal of a later milestone gets these keys for itself.
    let global = Some("!Terminal && !Picker");
    cx.bind_keys([
        KeyBinding::new("ctrl-n", NewThread, global),
        KeyBinding::new("ctrl-shift-n", NewThreadIn, global),
        KeyBinding::new("ctrl-o", AddProject, global),
        KeyBinding::new("ctrl-k", FilterThreads, global),
        KeyBinding::new("ctrl-b", ToggleSidebar, global),
        KeyBinding::new("ctrl-tab", NextThread, global),
        KeyBinding::new("ctrl-shift-tab", PreviousThread, global),
        KeyBinding::new("ctrl-j", NextNeedsYou, global),
        KeyBinding::new("f2", RenameThread, global),
        KeyBinding::new("ctrl-shift-a", PickAccount, global),
        KeyBinding::new("ctrl-shift-m", PickModel, global),
        KeyBinding::new("ctrl-shift-e", PickEffort, global),
        KeyBinding::new("ctrl-.", StopTurn, Some("!Terminal")),
        KeyBinding::new("f6", NextPart, global),
        KeyBinding::new("shift-f6", PreviousPart, global),
        KeyBinding::new("ctrl-/", ShowKeys, global),
        KeyBinding::new("escape", Back, Some(context::SHELL)),
    ]);
    cx.bind_keys((1..=9).map(|n| KeyBinding::new(&format!("ctrl-{n}"), OpenRow(n - 1), global)));

    for list in [context::SIDEBAR, context::TRANSCRIPT, context::KEYS] {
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
    cx.bind_keys([KeyBinding::new(
        "ctrl-c",
        CopyRow,
        Some(context::TRANSCRIPT),
    )]);

    // The card has a text field too, where these are letters.
    let card = format!("{} && !Input", context::CARD);
    let row = format!("{card} && !{}", context::BUTTON);
    cx.bind_keys([
        KeyBinding::new("up", Up, Some(&card)),
        KeyBinding::new("down", Down, Some(&card)),
        KeyBinding::new("y", Allow, Some(&card)),
        KeyBinding::new("n", Deny, Some(&card)),
        KeyBinding::new("enter", Pick, Some(&row)),
        KeyBinding::new("space", Toggle, Some(&row)),
    ]);
    cx.bind_keys((1..=9).map(|n| KeyBinding::new(&n.to_string(), Choose(n - 1), Some(&card))));

    // The component library binds these for macOS only.
    let text = Some("Input");
    cx.bind_keys([
        KeyBinding::new("ctrl-home", input::MoveToStart, text),
        KeyBinding::new("ctrl-end", input::MoveToEnd, text),
        KeyBinding::new("ctrl-shift-home", input::SelectToStart, text),
        KeyBinding::new("ctrl-shift-end", input::SelectToEnd, text),
        KeyBinding::new("ctrl-shift-z", input::Redo, text),
    ]);

    // A text field has these keys too, and it is deeper than the view around it.
    let field = |around: &str| format!("{around} > Input");
    let own = field(context::CARD);
    cx.bind_keys([
        KeyBinding::new("enter", Pick, Some(&own)),
        KeyBinding::new("up", Up, Some(&own)),
    ]);
    let composer = field(context::COMPOSER);
    cx.bind_keys([
        KeyBinding::new("pageup", PageUp, Some(&composer)),
        KeyBinding::new("pagedown", PageDown, Some(&composer)),
    ]);
    // The filter of the sidebar moves the cursor of its list.
    for around in [context::SIDEBAR, context::PICKER, context::ADD_PROJECT] {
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
    let rename = field(context::RENAME);
    let sidebar = field(context::SIDEBAR);
    cx.bind_keys([
        KeyBinding::new("enter", Pick, Some(&rename)),
        KeyBinding::new("escape", Back, Some(&rename)),
        KeyBinding::new("home", First, Some(&sidebar)),
        KeyBinding::new("end", Last, Some(&sidebar)),
    ]);
    let path = field(context::ADD_PROJECT);
    cx.bind_keys([
        KeyBinding::new("tab", Descend, Some(&path)),
        KeyBinding::new("shift-tab", Ascend, Some(&path)),
    ]);
}

pub(crate) type Group = (&'static str, &'static [(&'static str, &'static str)]);

pub(crate) const SHORTCUTS: &[Group] = &[
    (
        "Threads",
        &[
            ("Ctrl+N", "New thread"),
            ("Ctrl+Shift+N", "Choose a project"),
            ("Ctrl+O", "Add project"),
            ("Ctrl+K", "Filter threads"),
            ("Ctrl+B", "Show or hide the sidebar"),
            ("Ctrl+Tab", "Next thread"),
            ("Ctrl+Shift+Tab", "Previous thread"),
            ("Ctrl+1 to Ctrl+9", "Open that row"),
            ("Ctrl+J", "Go to the next thread that needs you"),
            ("F2", "Rename thread"),
        ],
    ),
    (
        "Window",
        &[
            ("F6", "Focus the next part"),
            ("Shift+F6", "Focus the previous part"),
            ("Ctrl+/", "Show keys"),
            ("Esc", "Close or go back"),
        ],
    ),
    (
        "Composer",
        &[
            ("Ctrl+Shift+A", "Choose an account"),
            ("Ctrl+Shift+M", "Choose a model"),
            ("Ctrl+Shift+E", "Choose effort"),
            ("Enter", "Send"),
            ("Shift+Enter", "New line"),
            ("Esc", "Stop when empty"),
            ("Ctrl+.", "Stop the turn"),
        ],
    ),
    (
        "Sidebar and transcript",
        &[
            ("Up, Down", "Move by row"),
            ("PageUp, PageDown", "Move by page"),
            ("Home, End", "First or last row"),
            ("Enter", "Open or expand"),
            ("Ctrl+C", "Copy a transcript row"),
        ],
    ),
    (
        "Add project",
        &[
            ("Enter", "Add or open the project"),
            ("Tab", "Open the folder"),
            ("Shift+Tab", "Go up one folder"),
        ],
    ),
    (
        "Questions and approvals",
        &[
            ("1 to 9", "Pick a choice"),
            ("Space", "Toggle a choice"),
            ("Enter", "Answer"),
            ("Y, N", "Allow or deny"),
        ],
    ),
];
