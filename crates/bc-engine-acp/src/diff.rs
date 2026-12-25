use bc_proto::Changed;
use std::fmt::Write;

const CONTEXT: usize = 3;
/// Texts that differ in more lines than this are shown as one change. The work grows with its square.
const MOST: usize = 1000;

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Both,
    Old,
    New,
}

/// The hunks of a unified diff. The texts begin after `skipped` lines of the file.
/// When that is not known, the hunks have no numbers.
pub(crate) fn unified(old: &str, new: &str, skipped: Option<usize>) -> (Changed, String) {
    let old: Vec<_> = old.lines().collect();
    let new: Vec<_> = new.lines().collect();
    let sides = compare(&old, &new);

    let mut changed = Changed {
        added: 0,
        removed: 0,
    };
    let changes: Vec<_> = (0..sides.len())
        .filter(|&i| sides[i] != Side::Both)
        .collect();
    let mut text = String::new();
    // Where the lines before `at` end in each text.
    let (mut at, mut from, mut to) = (0, 0, 0);
    for group in changes.chunk_by(|a, b| b - a <= 2 * CONTEXT + 1) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let start = first.saturating_sub(CONTEXT);
        let end = (last + CONTEXT + 1).min(sides.len());
        from += start - at;
        to += start - at;
        let hunk = &sides[start..end];
        let count = |side| hunk.iter().filter(|&&s| s == side).count();
        let (added, removed, same) = (count(Side::New), count(Side::Old), count(Side::Both));
        changed.added += added as u32;
        changed.removed += removed as u32;
        let _ = match skipped {
            Some(skipped) => {
                // An empty range names the line before it.
                let place =
                    |at: usize, n: usize| format!("{},{n}", skipped + at + usize::from(n > 0));
                let (old, new) = (place(from, removed + same), place(to, added + same));
                writeln!(text, "@@ -{old} +{new} @@")
            }
            None => writeln!(text, "@@"),
        };
        for side in hunk {
            let (sign, line) = match side {
                Side::Both => (' ', old[from]),
                Side::Old => ('-', old[from]),
                Side::New => ('+', new[to]),
            };
            from += usize::from(*side != Side::New);
            to += usize::from(*side != Side::Old);
            let _ = writeln!(text, "{sign}{line}");
        }
        at = end;
    }
    (changed, text)
}

/// Which text each line of the result is from, after Myers.
fn compare(old: &[&str], new: &[&str]) -> Vec<Side> {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[head..], &new[head..]);
    let tail = (old.iter().rev().zip(new.iter().rev()))
        .take_while(|(a, b)| a == b)
        .count();
    let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);

    let mut sides = vec![Side::Both; head];
    match path(old, new) {
        Some(middle) => sides.extend(middle),
        None => {
            sides.extend(old.iter().map(|_| Side::Old));
            sides.extend(new.iter().map(|_| Side::New));
        }
    }
    sides.extend(vec![Side::Both; tail]);
    sides
}

fn path(old: &[&str], new: &[&str]) -> Option<Vec<Side>> {
    if old.is_empty() || new.is_empty() {
        return None;
    }
    // For each number of differences, how far into `old` each diagonal gets. The diagonals are two apart.
    let mut steps: Vec<Vec<usize>> = Vec::new();
    // Whether the last difference on the way there is a line of `new`.
    let inserts =
        |before: &[usize], i: usize, d: usize| i == 0 || (i < d && before[i - 1] < before[i]);
    loop {
        let d = steps.len();
        if d > MOST {
            return None;
        }
        let mut reached = Vec::with_capacity(d + 1);
        for i in 0..=d {
            let mut x = match steps.last() {
                None => 0,
                Some(before) if inserts(before, i, d) => before[i],
                Some(before) => before[i - 1] + 1,
            };
            let mut y = x + d - 2 * i;
            while x < old.len() && y < new.len() && old[x] == new[y] {
                x += 1;
                y += 1;
            }
            reached.push(x);
        }
        let end = old.len() + d;
        let found = end >= new.len()
            && (end - new.len()).is_multiple_of(2)
            && reached.get((end - new.len()) / 2) == Some(&old.len());
        steps.push(reached);
        if found {
            break;
        }
    }

    let (mut x, mut y) = (old.len(), new.len());
    let mut sides = Vec::with_capacity(x + y);
    steps.pop();
    while let Some(before) = steps.last() {
        let d = steps.len();
        let i = (x + d - y) / 2;
        let (start, side) = if inserts(before, i, d) {
            (before[i], Side::New)
        } else {
            (before[i - 1] + 1, Side::Old)
        };
        let same = x - start;
        sides.extend(vec![Side::Both; same]);
        sides.push(side);
        x = start - usize::from(side == Side::Old);
        y -= same + usize::from(side == Side::New);
        steps.pop();
    }
    sides.extend(vec![Side::Both; x]);
    sides.reverse();
    Some(sides)
}

#[cfg(test)]
mod tests;
