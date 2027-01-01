//! What an account is called and which colour a project has. Both depend on what else there is.

use crate::theme::TINTS;
use bc_proto::{Account, Project, ProjectId};
use std::collections::HashMap;

/// The name alone says enough while all accounts belong to one agent. `default` says nothing.
pub fn label(account: &Account, several: bool) -> String {
    match account.name.as_str() {
        "default" if !account.agent.is_empty() => account.agent.clone(),
        name if several => format!("{} {name}", account.agent),
        name => name.to_owned(),
    }
}

/// The mark of its agent.
pub fn logo(account: &Account) -> Option<&'static str> {
    logo_of(&account.engine)
}

pub fn logo_of(engine: &str) -> Option<&'static str> {
    Some(match engine {
        "claude" => "bc/agents/claude.svg",
        "codex" => "bc/agents/codex.svg",
        "kimi" => "bc/agents/kimi.svg",
        "grok" => "bc/agents/grok.svg",
        "antigravity" => "bc/agents/antigravity.svg",
        "gemini" => "bc/agents/gemini.svg",
        "opencode" => "bc/agents/opencode.svg",
        "muse" => "bc/agents/muse.svg",
        _ => return None,
    })
}

pub fn several<'a>(mut accounts: impl Iterator<Item = &'a Account>) -> bool {
    let first = accounts.next().map(|a| &a.agent);
    accounts.any(|a| Some(&a.agent) != first)
}

/// The name gives the colour. When an older project has it, the next one that the fewest have. So a new project changes
/// nothing about the others.
pub fn tints<'a>(projects: impl Iterator<Item = &'a Project>) -> HashMap<ProjectId, usize> {
    let mut projects: Vec<_> = projects.collect();
    projects.sort_unstable_by_key(|p| p.id);
    let mut taken = [0_usize; TINTS];
    let tint = |project: &Project| {
        let bytes = project.name.bytes();
        let hash = bytes.fold(0_u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
        let first = (hash ^ (hash >> 16)) as usize % TINTS;
        let turn = (0..TINTS).map(|i| (first + i) % TINTS);
        let tint = turn.min_by_key(|i| taken[*i]).unwrap_or(first);
        taken[tint] += 1;
        (project.id, tint)
    };
    projects.into_iter().map(tint).collect()
}

/// One or two letters for the tile of a project.
pub fn initials(name: &str) -> String {
    let letters = |word: &str| word.chars().find(|c| c.is_alphanumeric());
    let mut words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(letters);
    let second = |name: &str| name.chars().filter(|c| c.is_alphanumeric()).nth(1);
    let first = words.next();
    let next = words.next().or_else(|| second(name));
    let both = first.into_iter().chain(next);
    both.flat_map(char::to_uppercase).take(2).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bc_proto::{AccountId, Defaults};
    use std::collections::HashSet;

    fn account(agent: &str, name: &str) -> Account {
        Account {
            modes: vec![],
            id: AccountId(1),
            engine: agent.to_lowercase(),
            agent: agent.into(),
            shares: true,
            signs_in: true,
            name: name.into(),
            home: String::new(),
            used: Some(true),
            present: true,
            models: vec![],
            model: None,
            effort: None,
            defaults: Defaults::default(),
            limited_until: None,
            mode: None,
            quota: None,
        }
    }

    fn project(id: i64, name: &str) -> Project {
        Project {
            id: ProjectId(id),
            path: format!("/home/me/{name}"),
            name: name.into(),
            config: None,
            in_worktree: None,
        }
    }

    #[test]
    fn an_account_names_its_agent_only_beside_another_agent() {
        let claude = [account("Claude", "personal"), account("Claude", "client")];
        assert!(!several([].into_iter()));
        assert!(!several(claude.iter()));
        assert_eq!(label(&claude[0], false), "personal");
        let codex = account("Codex", "personal");
        assert!(several(claude.iter().chain([&codex])));
        assert_eq!(label(&codex, true), "Codex personal");
        for several in [false, true] {
            assert_eq!(label(&account("Kimi", "default"), several), "Kimi");
        }
        assert_eq!(label(&account("", "default"), false), "default");
    }

    #[test]
    fn every_agent_has_a_mark_of_its_own() {
        let agents = "claude codex kimi grok antigravity gemini opencode muse";
        let marks: HashSet<_> = agents.split(' ').map(|a| logo(&account(a, ""))).collect();
        assert!(marks.len() == 8 && !marks.contains(&None));
        assert_eq!(logo(&account("another", "")), None);
    }

    #[test]
    fn projects_share_a_colour_only_when_all_are_taken() {
        let all: Vec<_> = (1..=100)
            .map(|i| project(i, &format!("name-{}", i % 3)))
            .collect();
        let tints_of = |n: usize| tints(all[..n].iter());
        for n in 1..=100 {
            let tints = tints_of(n);
            let different: HashSet<_> = tints.values().collect();
            assert_eq!((tints.len(), different.len()), (n, n.min(TINTS)));
            let before = tints_of(n - 1);
            assert!(before.iter().all(|(id, tint)| tints[id] == *tint));
        }
        let alone = |name| tints([project(7, name)].iter())[&ProjectId(7)];
        assert_eq!(alone("importer"), alone("importer"));
    }

    #[test]
    fn tiles_have_letters_for_every_name() {
        for (name, letters) in [
            ("importer", "IM"),
            ("price-intelligence", "PI"),
            ("a b c", "AB"),
            (".config", "CO"),
            ("x", "X"),
            ("3d", "3D"),
            ("ção", "ÇÃ"),
            ("ßa", "SS"),
            ("--", ""),
            ("", ""),
        ] {
            assert_eq!(initials(name), letters, "{name}");
        }
    }
}
