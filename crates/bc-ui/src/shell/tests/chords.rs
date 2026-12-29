//! Every part of the window brings keys of its own.

use super::panel::{WIDE, resize};
use super::*;
use crate::keys::{self, context::*};
use crate::panel::Tab;
use gpui::{Action, KeyContext};
use std::collections::HashMap;

const IN_A_SHELL: &[&str] = &[SHELL, PANEL, "Screen Terminal"];
const WITHOUT_A_SHELL: &[&str] = &[SHELL, PANEL, SCREEN];
const IN_THE_CHANGES: &[&str] = &[SHELL, PANEL, CHANGES];
const IN_THE_PICTURES: &[&str] = &[SHELL, PANEL, PICTURES];

/// Where the keyboard can be, from the outside in.
const PLACES: &[&[&str]] = &[
    &[SHELL],
    &[SHELL, BUTTON],
    &[SHELL, SIDEBAR],
    &[SHELL, SIDEBAR, BUTTON],
    &[SHELL, SIDEBAR, "Input"],
    &[SHELL, TRANSCRIPT],
    &[SHELL, TRANSCRIPT, BUTTON],
    &[SHELL, TRANSCRIPT, FIND, "Input"],
    &[SHELL, TRANSCRIPT, FIND, BUTTON],
    &[SHELL, COMPOSER, "Input"],
    &[SHELL, COMPOSER, BUTTON],
    &[SHELL, COMPOSER, TILES],
    &[SHELL, CARD],
    &[SHELL, CARD, BUTTON],
    &[SHELL, CARD, "Input"],
    &[SHELL, PANEL],
    &[SHELL, PANEL, BUTTON],
    &[SHELL, PANEL, "Input"],
    &[SHELL, PANEL, TRANSCRIPT],
    &[SHELL, PANEL, TRANSCRIPT, BUTTON],
    &[SHELL, PANEL, TRANSCRIPT, FIND, "Input"],
    &[SHELL, PANEL, TRANSCRIPT, FIND, BUTTON],
    IN_THE_CHANGES,
    &[SHELL, PANEL, CHANGES, BUTTON],
    IN_THE_PICTURES,
    &[SHELL, PANEL, PICTURES, "Input"],
    &[SHELL, PANEL, PICTURES, BUTTON],
    WITHOUT_A_SHELL,
    &[SHELL, PANEL, SCREEN, BUTTON],
    IN_A_SHELL,
    &[SHELL, PANEL, "Screen Terminal", BUTTON],
    &[SHELL, PICKER, "Input"],
    &[SHELL, RENAME, "Input"],
    &[SHELL, ADD_PROJECT, "Input"],
    &[SHELL, ACCOUNTS, "Input"],
    &[SHELL, ACCOUNTS, BUTTON],
    &[SHELL, FEATURES, BUTTON],
    &[SHELL, SCRIBES, BUTTON],
    &[SHELL, SCRIBES, "Input"],
    &[SHELL, SESSIONS, "Input"],
    &[SHELL, KEYS],
    &[SHELL, PHONES],
    &[SHELL, PHONES, BUTTON],
    &[SHELL, PHOTO],
];

fn stack(place: &[&str]) -> Vec<KeyContext> {
    let parts = place.iter().map(|part| KeyContext::parse(part).unwrap());
    parts.collect()
}

/// What a key does in a place.
fn meanings(cx: &VisualTestContext) -> impl Fn(&str, &[&str]) -> Option<Box<dyn Action>> {
    let bound = cx.read(|cx| cx.key_bindings());
    move |key, place| {
        let key = [keys::pressed(key)];
        let (found, _) = bound.borrow().bindings_for_input(&key, &stack(place));
        Some(found.first()?.action().boxed_clone())
    }
}

#[gpui::test]
fn no_two_parts_have_the_same_key_in_the_same_place(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, snapshot(1));
    let bound = cx.read(|cx| cx.key_bindings());
    let bound = bound.borrow();
    let own = bound
        .bindings()
        .filter(|binding| binding.action().name().starts_with("bc::"));
    let own: Vec<_> = own.collect();
    assert!(!own.is_empty());
    for place in PLACES {
        let stack = stack(place);
        let mut met = HashMap::new();
        for binding in &own {
            let depth = match binding.predicate() {
                Some(predicate) => predicate.depth_of(&stack),
                None => Some(0),
            };
            let Some(depth) = depth else { continue };
            let keys = binding.keystrokes().iter().map(|key| key.unparse());
            let keys = keys.collect::<Vec<_>>().join(" ");
            if let Some(other) = met.insert((keys.clone(), depth), *binding) {
                assert!(
                    other.action().partial_eq(binding.action()),
                    "{keys} in {place:?} is {:?} and {:?}",
                    other.action(),
                    binding.action(),
                );
            }
        }
    }
}

#[gpui::test]
fn a_shell_leaves_the_window_only_what_leads_out_of_it(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, snapshot(1));
    let means = meanings(cx);
    let own: [(&str, &dyn Action); 7] = [
        ("ctrl-shift-c", &keys::CopyText),
        ("ctrl-shift-v", &keys::PasteText),
        ("shift-insert", &keys::PasteText),
        ("ctrl-shift-q", &keys::EndShell),
        ("ctrl-shift-l", &keys::PreviousPart),
        ("shift-pageup", &keys::PageUp),
        ("shift-pagedown", &keys::PageDown),
    ];
    for (key, action) in own {
        for place in [IN_A_SHELL, WITHOUT_A_SHELL] {
            assert!(means(key, place).unwrap().partial_eq(action), "{key}");
        }
        for elsewhere in [&[SHELL, TRANSCRIPT][..], &[SHELL, PANEL, TRANSCRIPT]] {
            let copies = (key == "ctrl-shift-c").then_some(&keys::CopyRow as &dyn Action);
            let found = means(key, elsewhere);
            assert!(
                match (found, copies) {
                    (Some(found), Some(copies)) => found.partial_eq(copies),
                    (found, copies) => found.is_none() && copies.is_none(),
                },
                "{key} in {elsewhere:?}"
            );
        }
    }
    let everywhere: [(&str, &dyn Action); 14] = [
        ("ctrl-shift-s", &keys::OpenTab(Tab::Subagents)),
        ("ctrl-shift-b", &keys::OpenTab(Tab::Background)),
        ("ctrl-shift-t", &keys::OpenTab(Tab::Terminal)),
        ("ctrl-shift-d", &keys::OpenTab(Tab::Changes)),
        ("ctrl-shift-g", &keys::OpenTab(Tab::Pictures)),
        ("ctrl-shift-p", &keys::ShowPhone),
        ("ctrl-shift-n", &keys::NewThreadIn),
        ("ctrl-shift-o", &keys::ContinueSession),
        ("ctrl-shift-i", &keys::ShowBrowserTabs),
        ("ctrl-shift-a", &keys::PickAccount),
        ("ctrl-shift-m", &keys::PickModel),
        ("ctrl-shift-e", &keys::PickEffort),
        ("ctrl-tab", &keys::NextThread),
        ("ctrl-shift-tab", &keys::PreviousThread),
    ];
    for (key, action) in everywhere {
        for place in [
            IN_A_SHELL,
            WITHOUT_A_SHELL,
            IN_THE_CHANGES,
            IN_THE_PICTURES,
            &[SHELL, TRANSCRIPT],
        ] {
            let found = means(key, place).unwrap();
            assert!(found.partial_eq(action), "{key} in {place:?}");
        }
    }
    let bound = cx.read(|cx| cx.key_bindings());
    for key in [
        "f6",
        "shift-f6",
        "f2",
        "escape",
        "tab",
        "enter",
        "up",
        "pageup",
        "home",
        "ctrl-c",
        "ctrl-f",
        "ctrl-r",
        "ctrl-shift-w",
        "ctrl-b",
        "ctrl-j",
        "ctrl-k",
        "ctrl-n",
        "ctrl-o",
        "ctrl-.",
        "ctrl-/",
        "ctrl-,",
        "ctrl-1",
    ] {
        // It has Control on a Mac too.
        let press = [Keystroke::parse(key).unwrap()];
        let (found, _) = bound
            .borrow()
            .bindings_for_input(&press, &stack(IN_A_SHELL));
        assert!(found.is_empty(), "{key} is the program's");
    }
    for (key, action) in [
        ("f6", &keys::NextPart as &dyn Action),
        ("escape", &keys::Back),
        ("enter", &keys::Pick),
    ] {
        assert!(means(key, WITHOUT_A_SHELL).unwrap().partial_eq(action));
    }
}

#[gpui::test]
fn the_keys_of_the_changes_are_theirs_alone(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, snapshot(1));
    let means = meanings(cx);
    let own: [(&str, &dyn Action); 6] = [
        ("ctrl-r", &keys::ReadAgain),
        ("ctrl-c", &keys::CopyRow),
        ("left", &keys::Left),
        ("right", &keys::Right),
        ("shift-left", &keys::Aside(false)),
        ("shift-right", &keys::Aside(true)),
    ];
    for (key, action) in own {
        assert!(
            means(key, IN_THE_CHANGES).unwrap().partial_eq(action),
            "{key}"
        );
        let beside = means(key, &[SHELL, PANEL]);
        assert!(
            !beside.is_some_and(|other| other.partial_eq(action)),
            "{key}"
        );
    }
    for place in [
        IN_THE_CHANGES,
        &[SHELL, TRANSCRIPT],
        &[SHELL, COMPOSER, "Input"],
    ] {
        let found = means("ctrl-shift-w", place).unwrap();
        assert!(found.partial_eq(&keys::ToggleWorktree), "{place:?}");
    }
}

#[gpui::test]
fn the_columns_of_the_list_of_keys_are_about_as_long(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, snapshot(1));
    resize(cx, WIDE);
    key(cx, "ctrl-/");
    // The last of each column.
    let last = ["group Panel", "group Questions and approvals"];
    let [left, right] = last.map(|name| {
        let row = cx.debug_bounds(name).unwrap();
        (row.left(), row.bottom())
    });
    assert!(left.0 < right.0);
    assert!((left.1 - right.1).abs() < px(200.), "{left:?} {right:?}");
}
