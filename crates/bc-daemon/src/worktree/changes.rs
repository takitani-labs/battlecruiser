use super::Worktree;
use super::git::{Arg, Git};
use super::{make, remove};
use bc_proto::{ChangeKind, Changed, ChangedFile, Changes, FilePath, Format, Part};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::thread;

/// Nobody looks into a file that is larger, except to see whether it is another one. `BIG` tells git.
const MOST_IN_FILE: u64 = 32 * 1024 * 1024;
const BIG: &str = "core.bigFileThreshold=32m";
/// Of all new files together, before their lines are no longer counted.
const MOST_COUNTED: u64 = 256 * 1024 * 1024;
/// Of one diff.
const MOST_SENT: usize = 1024 * 1024;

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
        let from = match make::head(git, &dir)? {
            Some(_) => "HEAD".into(),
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
        false => Some(make::last(git, worktree)?.commit),
    };
    let mut from = None;
    if let Some(branch) = &worktree.base_branch {
        let head = to.as_deref().unwrap_or("HEAD");
        let branch = format!("refs/heads/{branch}");
        from = git.find(dir.as_ref(), &[&"merge-base", &head, &branch])?;
    }
    Ok(Some(Sides {
        dir: dir.into(),
        from: from.unwrap_or_else(|| worktree.base.clone()),
        to,
    }))
}

/// `git diff` as it is without settings, and `more`.
fn compare<'a>(sides: &'a Sides, more: &[Arg<'a>]) -> Vec<Arg<'a>> {
    let mut args = plain();
    args.extend(more);
    args.push(&sides.from);
    if let Some(to) = &sides.to {
        args.push(to);
    }
    args.push(&"--");
    args
}

fn plain<'a>() -> Vec<Arg<'a>> {
    vec![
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
    ]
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
    // These first: a file that is committed in between is then in both lists, and not in none.
    let loose: [Arg; 6] = [
        &"ls-files",
        &"-t",
        &"--unmerged",
        &"--others",
        &"--exclude-standard",
        &"-z",
    ];
    let loose = match sides.to {
        None => git.get(&sides.dir, &loose)?,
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
    for entry in loose.split(|byte| *byte == 0) {
        if let Some(path) = entry.strip_prefix(b"? ") {
            // Git has let go of it, and it is there all the same.
            let known = files.get(path).map(|known| known.kind);
            if known == Some(ChangeKind::Deleted)
                && let Some(mut file) = files.remove(path)
            {
                file.kind = ChangeKind::Changed;
                new.push(file);
            } else if known.is_none() {
                new.push(ChangedFile {
                    path: path.into(),
                    from: None,
                    kind: ChangeKind::Added,
                    lines: None,
                    binary: false,
                });
            }
        } else if let Some(path) = entry.splitn(2, |byte| *byte == b'\t').nth(1) {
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
    count_all(&sides.dir, &mut new, MOST_COUNTED);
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
    let mut files: Vec<_> = files.into_values().chain(new).collect();
    files.sort_unstable_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    let mut lines = Changed::default();
    for file in files.iter().filter_map(|file| file.lines) {
        lines.added = lines.added.saturating_add(file.added);
        lines.removed = lines.removed.saturating_add(file.removed);
    }
    Ok(Some(Changes { files, lines }))
}

/// Reads what `git diff --raw --numstat -z` prints: first what happened to each file, and then the lines of each.
fn tracked(diff: &[u8]) -> BTreeMap<Vec<u8>, ChangedFile> {
    let mut files = BTreeMap::new();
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

/// Until there is more than `most` in them.
pub fn count_all(dir: &Path, files: &mut [ChangedFile], most: u64) {
    let left = AtomicU64::new(most);
    let workers = thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let part = files.len().div_ceil(workers).max(256);
    thread::scope(|scope| {
        for files in files.chunks_mut(part) {
            scope.spawn(|| {
                let mut buf = vec![0; 64 * 1024];
                for file in files {
                    // It can be gone again already.
                    let _ = count(dir, file, &left, &mut buf);
                }
            });
        }
    });
}

/// The lines of a file that git does not track, as `git diff` would count them.
fn count(dir: &Path, file: &mut ChangedFile, left: &AtomicU64, buf: &mut [u8]) -> io::Result<()> {
    let path = dir.join(OsStr::from_bytes(file.path.as_bytes()));
    let found = path.symlink_metadata()?;
    if found.is_dir() {
        file.kind = ChangeKind::Submodule;
        return Ok(());
    }
    // It can have lines that are gone already.
    let mut lines = file.lines.take().unwrap_or_default();
    if found.is_symlink() {
        lines.added = 1;
        file.lines = Some(lines);
        return Ok(());
    }
    // Another kind of file can have taken its place, and one of those waits for ever.
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let mut open = File::options().read(true).custom_flags(flags).open(path)?;
    let mut read = open.read(buf)?;
    // As much as git looks at for this.
    file.binary = found.len() > MOST_IN_FILE || buf[..read.min(8000)].contains(&0);
    let fits = |left: u64| left.checked_sub(found.len());
    if file.binary || left.try_update(Relaxed, Relaxed, fits).is_err() {
        return Ok(());
    }
    let mut rest = open.take(MOST_IN_FILE);
    let mut last = b'\n';
    while read > 0 {
        let ends = buf[..read].iter().filter(|byte| **byte == b'\n').count();
        lines.added = lines.added.saturating_add(ends as u32);
        last = buf[read - 1];
        read = rest.read(buf)?;
    }
    lines.added = lines.added.saturating_add(u32::from(last != b'\n'));
    file.lines = Some(lines);
    Ok(())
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
    let mut hunks = Hunks::default();
    let paths: Vec<_> = from.into_iter().chain([path]).map(only).collect();
    let mut args = compare(&sides, &[&"--patch"]);
    args.extend(paths.iter().map(|path| path as Arg));
    let (ok, why) = git.run(&sides.dir, &args, git.look, &mut |data| hunks.read(data))?;
    if !ok {
        return Err(why);
    }
    if sides.to.is_none() && is_new(git, &sides.dir, path)? {
        // Its name alone could be an option, or the dash that stands for the input.
        let name = OsString::from_vec([b"./", path.as_bytes()].concat());
        if let Ok(target) = sides.dir.join(&name).read_link() {
            // Git would go where it leads.
            hunks.read(b"@@ -0,0 +1 @@\n+");
            hunks.read(target.as_os_str().as_bytes());
            hunks.read(b"\n\\ No newline at end of file\n");
            return Ok(hunks.done());
        }
        let mut args = plain();
        args.extend::<[Arg; 4]>([&"--no-index", &"--", &"/dev/null", &name]);
        // It says that there is a difference like it says that it failed.
        git.run(&sides.dir, &args, git.look, &mut |data| hunks.read(data))?;
    }
    Ok(hunks.done())
}

/// The pattern of this path alone. A plain path would also be the folder that took its place, or that it was in.
fn only(path: &FilePath) -> OsString {
    let mut only = b":(top,glob)".to_vec();
    let (last, start) = path.as_bytes().split_last().unwrap_or((&b'/', &[]));
    for byte in start {
        if b"*?[\\".contains(byte) {
            only.push(b'\\');
        }
        only.push(*byte);
    }
    only.extend([b'[', b'\\', *last, b']']);
    OsString::from_vec(only)
}

/// Whether it is a file that git does not track, and one to look into.
fn is_new(git: &Git, dir: &Path, path: &FilePath) -> Result<bool, String> {
    let name = OsStr::from_bytes(path.as_bytes());
    let new: [Arg; 7] = [
        &"--literal-pathspecs",
        &"ls-files",
        &"--others",
        &"--exclude-standard",
        &"-z",
        &"--",
        &name,
    ];
    let found = dir.join(name).symlink_metadata();
    let fits = found.is_ok_and(|found| !found.is_dir() && found.len() <= MOST_IN_FILE);
    Ok(fits && !git.get(dir, &new)?.is_empty())
}

/// Takes the hunks out of a patch, however long its lines are.
struct Hunks {
    kept: Vec<u8>,
    total: u64,
    line_begins: bool,
    inside: bool,
}

impl Default for Hunks {
    fn default() -> Self {
        Self {
            kept: vec![],
            total: 0,
            line_begins: true,
            inside: false,
        }
    }
}

impl Hunks {
    fn read(&mut self, data: &[u8]) {
        for line in data.split_inclusive(|byte| *byte == b'\n') {
            if self.line_begins {
                match line.first() {
                    Some(b'@') => self.inside = true,
                    // `diff --git`: a line of a hunk never begins with a letter.
                    Some(b'd') => self.inside = false,
                    _ => {}
                }
            }
            self.line_begins = line.ends_with(b"\n");
            if self.inside {
                self.total = self.total.saturating_add(line.len() as u64);
                let room = MOST_SENT.saturating_sub(self.kept.len());
                self.kept.extend_from_slice(&line[..line.len().min(room)]);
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
            bytes: self.kept.len() as u64,
            total: self.total,
            file: None,
        };
        (part, String::from_utf8_lossy(&self.kept).into_owned())
    }
}
