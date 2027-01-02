//! Hundreds of projects with threads that can be opened, beside the sample ones.

use super::*;

const PLACES: [&str; 20] = [
    "harbor",
    "field-notes",
    "relay",
    "atlas",
    "invoices",
    "tide",
    "lantern",
    "checkout",
    "almanac",
    "Ágora",
    "signal",
    "greenhouse",
    "north-star",
    "parcel",
    "workshop",
    "quarry",
    "beacon",
    "cartography-of-small-islands-and-their-lighthouses",
    "Élan",
    "foundry",
];
const TASKS: [&str; 7] = [
    "Write the tests for",
    "Fix the flaky check of",
    "Speed up",
    "Explain the history of",
    "Clean up",
    "Review the last change to",
    "Move to the new library in",
];
const PARTS: [&str; 11] = [
    "the login page",
    "the nightly export",
    "the search index",
    "the price table",
    "the upload queue",
    "the settings screen, including the part that nobody has touched since the first release",
    "the audit log",
    "the mail templates",
    "the payment retries",
    "the map tiles",
    "the import of old orders",
];

/// What `--project-grid` takes: `200x50`.
pub fn size(text: &str) -> Option<(usize, usize)> {
    let (projects, threads) = text.split_once('x')?;
    Some((projects.parse().ok()?, threads.parse().ok()?))
}

/// The sample threads are all newer, so `--closed` and `--snoozed` take the last ones of these. Each project but the
/// 50th, 100th and so on has a name of its own. Every tenth thread was opened by the one before it.
pub fn add(world: &mut World, projects: usize, threads: usize) {
    for p in 0..projects {
        let named = if p % 50 == 49 { p - 1 } else { p };
        let name = match named / PLACES.len() {
            0 => PLACES[named].to_string(),
            round => format!("{}-{}", PLACES[named % PLACES.len()], round + 1),
        };
        let folder = if named == p { "grid" } else { "grid/archive" };
        let path = format!("{}/{folder}/{name}", std::env::temp_dir().display());
        let account = p % ACCOUNTS.len();
        let project = Project {
            id: ProjectId(world.next_id()),
            path: path.clone(),
            name,
            config: Some(config(&world.accounts, account)),
            in_worktree: None,
        };
        let of = project.id;
        world.projects.push(project);
        let mut before = None;
        for t in 0..threads {
            let id = ThreadId(world.next_id());
            let title = format!(
                "{} {}",
                TASKS[(p + t) % TASKS.len()],
                PARTS[(p * 3 + t) % PARTS.len()]
            );
            let since = now() - 14 * HOUR - p as Millis * 13 * MINUTE - t as Millis * 5 * HOUR;
            let (state, unseen) = match t {
                _ if t % 23 == 5 => (State::Failed, t % 2 == 1),
                _ => (State::Idle, t % 9 == 2),
            };
            let thread = Thread {
                id,
                project: of,
                worktree: changes::worktree(id, &title, &path),
                elsewhere: changes::elsewhere(id, &path),
                title,
                config: config(&world.accounts, account),
                state,
                since,
                returned: since,
                unseen,
                closed: None,
                snoozed: None,
                highlights: vec![],
                highlights_more: 0,
                suggestion: None,
                opened_by: before.filter(|_| t % 10 == 4),
                approach: Default::default(),
            };
            world.threads.insert(id, thread);
            write(world, id, account, since, 0, false);
            before = Some(id);
        }
    }
}
