//! In which order the subagents of a thread stand, or the other work of it.

use bc_proto::{Status, Subagent};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// Its place in the list of the thread.
    pub at: usize,
    /// How many of those around it have a line too.
    pub depth: usize,
}

/// Of those that belong in this list: first those that run, in the order in which they began, then the others, the
/// latest first. Each has those that it started right below it, in the same order, and runs for as long as one of them
/// does.
pub fn lines(
    all: &[Subagent],
    listed: impl Fn(&Subagent) -> bool,
    shown: impl Fn(&Subagent) -> bool,
) -> Vec<Line> {
    let mut runs: Vec<bool> = all.iter().map(|s| s.status == Status::Running).collect();
    // What each started, the latest first, and at the end what the thread did.
    let mut started = vec![vec![]; all.len() + 1];
    for (at, s) in all.iter().enumerate().rev().filter(|(_, s)| listed(s)) {
        // It is newer than the one that started it, so this never goes in circles.
        let before = &all[..at];
        let parent = s
            .parent
            .and_then(|id| before.binary_search_by_key(&id, |s| s.id).ok())
            .filter(|at| listed(&all[*at]));
        if let Some(parent) = parent {
            runs[parent] |= runs[at];
        }
        started[parent.unwrap_or(all.len())].push(at);
    }
    let mut lines = vec![];
    let mut next = vec![];
    let mut inside = Some((all.len(), 0));
    while let Some((at, depth)) = inside {
        // The last one goes first.
        let others = started[at].iter().rev().filter(|at| !runs[**at]);
        let running = started[at].iter().filter(|at| runs[**at]);
        next.extend(others.chain(running).map(|at| (*at, depth)));
        inside = next.pop().map(|(at, depth)| {
            if !shown(&all[at]) {
                return (at, depth);
            }
            lines.push(Line { at, depth });
            (at, depth + 1)
        });
    }
    lines
}

#[cfg(test)]
mod tests;
