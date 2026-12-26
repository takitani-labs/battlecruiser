pub mod new;

use super::Worktree;
use super::git::{Arg, Git};
use super::{make, remove};
use bc_proto::{ChangeKind, Changed, ChangedFile, Changes, FilePath, Format, Part};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// Nobody looks into a file that is larger, except to see whether it is another one. `BIG` tells git.
const MOST_IN_FILE: u64 = 32 * 1024 * 1024;
const BIG: &str = "core.bigFileThreshold=32m";
/// Of one diff.
const MOST_SENT: usize = 8 * 1024 * 1024;
/// A client keeps far more for a line than its text.
const MOST_LINES: usize = 400_000;

/// By path, which is how they are sorted.
type Files = BTreeMap<Vec<u8>, ChangedFile>;

/// What git compares: a commit with the files in `dir`, or with `to` when they are gone.
struct Sides {
    dir: PathBuf,
    from: String,
    to: Option<String>,
}

fn sides(git: &Git, folder: &Path, worktree: Option<&Worktree>) -> Result<Option<Sides>, String> {
    let Some(worktree) = worktree else {
        let Some(dir) = git.root(folder)? else {
            return Ok(None);
        };
        let from = match make::commit(git, &dir, "HEAD")? {
            Some(head) => head,
            // Nothing is committed yet: compare with an empty folder.
            None => {
                let nothing = git.line(&dir, &[&"hash-object", &"-t", &"tree", &"--stdin"])?;
                nothing.to_string_lossy().into_owned()
            }
        };
        let to = None;
        return Ok(Some(Sides { dir, from, to }));
    };
    let there = worktree.is_there();
    let dir = if there {
        &worktree.path
    } else {
        &worktree.repository
    };
    let to = match there {
        true => None,
        false => Some(make::last(git, worktree)?.1),
    };
    // The branch can go on after the thread began, or lose that commit, and a rebase can follow the remote alone.
    let mut names = vec![worktree.base.clone()];
    if let Some(branch) = &worktree.base_branch {
        names.extend([
            format!("refs/heads/{branch}"),
            format!("{branch}@{{upstream}}"),
        ]);
    }
    let mut left = vec![];
    for name in &names {
        left.extend(make::commit(git, dir.as_ref(), name)?);
    }
    let head = to.as_deref().unwrap_or("HEAD");
    let mut last: Vec<Arg> = vec![&"merge-base", &head];
    last.extend(left.iter().map(|commit| commit as Arg));
    let from = git.find(dir.as_ref(), &last)?;
    Ok(Some(Sides {
        dir: dir.into(),
        from: from.unwrap_or_else(|| worktree.base.clone()),
        to,
    }))
}

/// `git diff` as it is without settings, and `more`.
fn compare<'a>(sides: &'a Sides, more: &[Arg<'a>]) -> Vec<Arg<'a>> {
    let mut args: Vec<Arg> = vec![
        &"-c",
        &BIG,
        &"-c",
        &"diff.suppressBlankEmpty=false",
        &"diff",
        &"--no-ext-diff",
        &"--no-textconv",
        &"--no-color",
        &"--no-relative",
        &"--submodule=short",
        &"--ignore-submodules=untracked",
        &"--find-renames",
        &"--unified=3",
        &"--inter-hunk-context=0",
    ];
    args.extend(more);
    args.push(&sides.from);
    args.extend(sides.to.iter().map(|to| to as Arg));
    args.push(&"--");
    args
}

/// `None` when the folder is in no repository. The error is a sentence.
pub fn list(
    git: &Git,
    folder: &Path,
    worktree: Option<&Worktree>,
) -> Result<Option<Changes>, String> {
    let Some(sides) = sides(git, folder, worktree)? else {
        return Ok(None);
    };
    // This first: a file that is committed in between is then in both lists, and not in none.
    let status = match sides.to {
        None => git.status(&sides.dir, "all")?,
        Some(_) => vec![],
    };
    let diff = compare(&sides, &[&"--raw", &"--numstat", &"-z"]);
    let mut files = tracked(&git.get(&sides.dir, &diff)?);
    if files
        .values()
        .any(|f| f.binary && f.kind == ChangeKind::Mode)
    {
        // They have no lines to tell. When git does not look at modes, only what is in a file counts.
        let mut contents: Vec<Arg> = vec![&"-c", &"core.fileMode=false"];
        contents.extend(compare(&sides, &[&"--raw", &"-z"]));
        for (path, file) in tracked(&git.get(&sides.dir, &contents)?) {
            if let Some(known) = files.get_mut(&path)
                && file.kind == ChangeKind::Changed
            {
                known.kind = file.kind;
            }
        }
    }
    let mut new = vec![];
    for entry in status.split(|byte| *byte == 0) {
        let (Some(what), Some(path)) = (entry.get(..2), entry.get(3..)) else {
            continue;
        };
        if what == b"??" {
            new.push(path);
        } else if what == b"AA" || what == b"DD" || what.contains(&b'U') {
            let file = files.entry(path.into()).or_insert_with(|| ChangedFile {
                path: path.into(),
                from: None,
                kind: ChangeKind::Conflict,
                lines: Some(Changed::default()),
                binary: false,
            });
            file.kind = ChangeKind::Conflict;
        }
    }
    new::add(git, &sides, &mut files, new);
    if sides.to.is_none() && sides.dir.join(".gitmodules").exists() {
        let entries = git.get(&sides.dir, &[&"ls-files", &"-v", &"-s", &"-z"])?;
        for path in remove::links(&entries) {
            if remove::is_unknown(&sides.dir.join(OsStr::from_bytes(path))) {
                files.entry(path.into()).or_insert_with(|| ChangedFile {
                    path: path.into(),
                    from: None,
                    kind: ChangeKind::Submodule,
                    lines: None,
                    binary: false,
                });
            }
        }
    }
    let files: Vec<_> = files.into_values().collect();
    let mut lines = Changed::default();
    for file in files.iter().filter_map(|file| file.lines) {
        lines.added = lines.added.saturating_add(file.added);
        lines.removed = lines.removed.saturating_add(file.removed);
    }
    Ok(Some(Changes {
        files,
        committed: status.is_empty(),
        lines,
    }))
}

/// Reads what `git diff --raw --numstat -z` prints: first what happened to each file, and then the lines of each.
fn tracked(diff: &[u8]) -> Files {
    let mut files = Files::new();
    let mut parts = diff.split(|byte| *byte == 0);
    while let Some(part) = parts.next() {
        if let Some(entry) = part.strip_prefix(b":") {
            let entry = String::from_utf8_lossy(entry);
            let mut fields = entry.split(' ');
            let mut field = || fields.next().unwrap_or_default();
            let (old, new, was, is, status) = (field(), field(), field(), field(), field());
            let mut path = parts.next().unwrap_or_default();
            let mut from = None;
            if status.starts_with(['R', 'C']) {
                from = Some(path.into());
                path = parts.next().unwrap_or_default();
            }
            let kind = match status.get(..1) {
                _ if old == "160000" || new == "160000" => ChangeKind::Submodule,
                Some("A" | "C") => ChangeKind::Added,
                Some("D") => ChangeKind::Deleted,
                Some("R") => ChangeKind::Moved,
                Some("U") => ChangeKind::Conflict,
                // What is not staged has no name yet. Whether more than the mode changed shows in its lines.
                Some("M") if old != new && (was == is || is.bytes().all(|b| b == b'0')) => {
                    ChangeKind::Mode
                }
                _ => ChangeKind::Changed,
            };
            let file = ChangedFile {
                path: path.into(),
                from,
                kind,
                lines: None,
                binary: false,
            };
            files.insert(path.to_vec(), file);
            continue;
        }
        let mut fields = part.splitn(3, |byte| *byte == b'\t');
        let (Some(added), Some(removed), Some(mut path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if path.is_empty() {
            path = parts.nth(1).unwrap_or_default();
        }
        let Some(file) = files.get_mut(path) else {
            continue;
        };
        let number = |field| str::from_utf8(field).ok()?.parse().ok();
        match (number(added), number(removed)) {
            (Some(added), Some(removed)) => file.lines = Some(Changed { added, removed }),
            _ => file.binary = true,
        }
        if file.kind == ChangeKind::Mode && file.lines.is_some_and(|l| l != Changed::default()) {
            file.kind = ChangeKind::Changed;
        }
    }
    files
}

/// Only the hunks. The error is a sentence.
pub fn diff(
    git: &Git,
    folder: &Path,
    worktree: Option<&Worktree>,
    path: &FilePath,
    from: Option<&FilePath>,
) -> Result<(Part, String), String> {
    let Some(sides) = sides(git, folder, worktree)? else {
        return Err("The folder is in no git repository any more.".into());
    };
    let new = sides.to.is_none() && new::is_new(git, &sides.dir, path)?;
    let index = new.then(|| new::Index::with(git, &sides, &[path.as_bytes()]));
    let index = index.transpose()?;
    let git = index.as_ref().map_or(git, |index| &index.git);
    let mut hunks = Hunks::default();
    let paths = from.into_iter().chain([path]);
    let paths: Vec<_> = paths.map(|path| only(path.as_bytes())).collect();
    let mut args = compare(&sides, &[&"--patch"]);
    args.extend(paths.iter().map(|path| path as Arg));
    let (ok, why) = git.run(&sides.dir, &args, false, &mut |data| hunks.read(data))?;
    if ok { Ok(hunks.done()) } else { Err(why) }
}

/// The pattern of this path alone. A plain path would also be the folder that took its place, or that it was in.
fn only(path: &[u8]) -> OsString {
    let mut only = b":(top,glob)".to_vec();
    let (last, start) = path.split_last().unwrap_or((&b'/', &[]));
    for byte in start {
        if b"*?[\\".contains(byte) {
            only.push(b'\\');
        }
        only.push(*byte);
    }
    only.extend([b'[', b'\\', *last, b']']);
    OsString::from_vec(only)
}

/// Takes the hunks out of a patch, however long its lines are.
#[derive(Default)]
struct Hunks {
    kept: Vec<u8>,
    lines: usize,
    total: u64,
    /// The next piece goes on with a line.
    in_line: bool,
    inside: bool,
}

impl Hunks {
    fn read(&mut self, data: &[u8]) {
        for line in data.split_inclusive(|byte| *byte == b'\n') {
            if !self.in_line {
                match line.first() {
                    Some(b'@') => self.inside = true,
                    // `diff --git`: a line of a hunk never begins with a letter.
                    Some(b'd') => self.inside = false,
                    _ => {}
                }
            }
            self.in_line = !line.ends_with(b"\n");
            if self.inside {
                self.total = self.total.saturating_add(line.len() as u64);
                let room = match self.lines < MOST_LINES {
                    true => MOST_SENT.saturating_sub(self.kept.len()),
                    false => 0,
                };
                self.kept.extend_from_slice(&line[..line.len().min(room)]);
                self.lines += usize::from(!self.in_line);
            }
        }
    }

    fn done(mut self) -> (Part, String) {
        // The cut can go through a character.
        if let Err(error) = str::from_utf8(&self.kept)
            && error.error_len().is_none()
        {
            self.kept.truncate(error.valid_up_to());
        }
        let part = Part {
            format: Format::Diff,
            before: 0,
            bytes: self.kept.len() as u64,
            total: self.total,
            file: None,
            picture: None,
        };
        (part, String::from_utf8_lossy(&self.kept).into_owned())
    }
}
