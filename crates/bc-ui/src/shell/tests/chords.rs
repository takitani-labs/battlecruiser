//! Every part of the window brings keys of its own.

use super::*;
use crate::keys::{self, context::*};
use crate::panel::Tab;
use gpui::{Action, KeyContext};
use std::collections::HashMap;

const IN_A_SHELL: &[&str] = &[SHELL, PANEL, "Screen Terminal"];
const WITHOUT_A_SHELL: &[&str] = &[SHELL, PANEL, SCREEN];

/// Where the keyboard can be, from the outside in.
const PLACES: &[&[&str]] = &[
    &[SHELL],
    &[SHELL, BUTTON],
    &[SHELL, SIDEBAR],
    &[SHELL, SIDEBAR, BUTTON],
    &[SHELL, SIDEBAR, "Input"],
    &[SHELL, TRANSCRIPT],
    &[SHELL, TRANSCRIPT, BUTTON],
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
    WITHOUT_A_SHELL,
    &[SHELL, PANEL, SCREEN, BUTTON],
    IN_A_SHELL,
    &[SHELL, PANEL, "Screen Terminal", BUTTON],
    &[SHELL, PICKER, "Input"],
    &[SHELL, RENAME, "Input"],
    &[SHELL, ADD_PROJECT, "Input"],
    &[SHELL, KEYS],
    &[SHELL, PHONES],
    &[SHELL, PHONES, BUTTON],
    &[SHELL, PHOTO],
];

fn stack(place: &[&str]) -> Vec<KeyContext> {
    let parts = place.iter().map(|part| KeyContext::parse(part).unwrap());
    parts.collect()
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
            let predicate = binding.predicate().unwrap();
            let Some(depth) = predicate.depth_of(&stack) else {
                continue;
            };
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
    let bound = cx.read(|cx| cx.key_bindings());
    let means = |key: &str, place: &[&str]| -> Option<Box<dyn Action>> {
        let key = [Keystroke::parse(key).unwrap()];
        let (found, _) = bound.borrow().bindings_for_input(&key, &stack(place));
        Some(found.first()?.action().boxed_clone())
    };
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
            assert!(means(key, elsewhere).is_none(), "{key} in {elsewhere:?}");
        }
    }
    let everywhere: [(&str, &dyn Action); 9] = [
        ("ctrl-shift-s", &keys::OpenTab(Tab::Subagents)),
        ("ctrl-shift-t", &keys::OpenTab(Tab::Terminal)),
        ("ctrl-shift-p", &keys::ShowPhone),
        ("ctrl-shift-n", &keys::NewThreadIn),
        ("ctrl-shift-a", &keys::PickAccount),
        ("ctrl-shift-m", &keys::PickModel),
        ("ctrl-shift-e", &keys::PickEffort),
        ("ctrl-tab", &keys::NextThread),
        ("ctrl-shift-tab", &keys::PreviousThread),
    ];
    for (key, action) in everywhere {
        for place in [IN_A_SHELL, WITHOUT_A_SHELL, &[SHELL, TRANSCRIPT]] {
            let found = means(key, place).unwrap();
            assert!(found.partial_eq(action), "{key} in {place:?}");
        }
    }
    for key in [
        "f6", "shift-f6", "f2", "escape", "tab", "enter", "up", "pageup", "home", "ctrl-c",
        "ctrl-b", "ctrl-j", "ctrl-k", "ctrl-n", "ctrl-o", "ctrl-.", "ctrl-/", "ctrl-1",
    ] {
        assert!(means(key, IN_A_SHELL).is_none(), "{key} is the program's");
    }
    for (key, action) in [
        ("f6", &keys::NextPart as &dyn Action),
        ("escape", &keys::Back),
        ("enter", &keys::Pick),
    ] {
        assert!(means(key, WITHOUT_A_SHELL).unwrap().partial_eq(action));
    }
}
