//! Files that git does not track yet.

use super::*;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::thread;
use tempfile::TempDir;

/// Of all new files together, before their lines are no longer counted.
const MOST_COUNTED: u64 = 256 * 1024 * 1024;
/// Of new files, and of deleted ones, before nobody looks for those that only moved. Git has the same limit.
const MOST_PAIRED: usize = 1000;

/// Adds them to what changed in the others.
pub(super) fn add(git: &Git, sides: &Sides, files: &mut Files, new: Vec<&[u8]>) {
    let (few, mut rest) = few(&sides.dir, new);
    let gone = files.values().filter(|f| f.kind == ChangeKind::Deleted);
    let mut gone: Vec<_> = gone.map(|f| f.path.as_bytes().to_vec()).collect();
    if gone.len() > MOST_PAIRED {
        gone.clear();
    }
    if !few.is_empty() {
        let gone = gone.iter().map(Vec::as_slice);
        let paths: Vec<_> = few.iter().copied().chain(gone).collect();
        match compared(git, sides, &few, &paths) {
            Ok(found) => {
                for path in paths {
                    files.remove(path);
                }
                files.extend(found);
            }
            // One of them can be gone again already, or not be readable.
            Err(_) => rest.extend(few),
        }
    }
    // Git can have let go of a file that is there all the same. One that it knows by now is in the list already.
    rest.retain(|path| {
        files
            .get(*path)
            .is_none_or(|f| f.kind == ChangeKind::Deleted)
    });
    let row = |path: &[u8]| match files.remove(path) {
        Some(file) => ChangedFile {
            kind: ChangeKind::Changed,
            ..file
        },
        None => ChangedFile {
            path: path.into(),
            from: None,
            kind: ChangeKind::Added,
            lines: None,
            binary: false,
        },
    };
    let mut rest: Vec<_> = rest.into_iter().map(row).collect();
    count_all(&sides.dir, &mut rest, MOST_COUNTED);
    files.extend(rest.into_iter().map(|f| (f.path.as_bytes().to_vec(), f)));
}

/// The new files that git can look into soon enough, and the others.
fn few<'a>(dir: &Path, new: Vec<&'a [u8]>) -> (Vec<&'a [u8]>, Vec<&'a [u8]>) {
    if new.len() > MOST_PAIRED {
        return (vec![], new);
    }
    let mut left = MOST_COUNTED;
    new.into_iter().partition(|path| {
        let found = dir.join(OsStr::from_bytes(path)).symlink_metadata();
        let size = found
            .ok()
            .filter(|f| !f.is_dir() && f.len() <= MOST_IN_FILE);
        let rest = size.and_then(|size| left.checked_sub(size.len()));
        left = rest.unwrap_or(left);
        rest.is_some()
    })
}

/// What git says about these paths when it knows the new files too: some have only moved.
fn compared(git: &Git, sides: &Sides, new: &[&[u8]], paths: &[&[u8]]) -> Result<Files, String> {
    let index = Index::with(git, sides, new)?;
    let paths: Vec<_> = paths.iter().copied().map(only).collect();
    let mut args = compare(sides, &[&"--raw", &"--numstat", &"-z"]);
    args.extend(paths.iter().map(|path| path as Arg));
    Ok(tracked(&index.git.get(&sides.dir, &args)?))
}

/// An index with nothing but new files, for git to compare them like any other.
pub(super) struct Index {
    pub git: Git,
    _dir: TempDir,
}

impl Index {
    pub(super) fn with(git: &Git, sides: &Sides, new: &[&[u8]]) -> Result<Self, String> {
        let dir = tempfile::tempdir_in(&git.scratch).map_err(|error| format!("{error}."))?;
        let git = git.with("GIT_INDEX_FILE", dir.path().join("index"));
        // Any object will do: git sees that the file is another one, and reads that.
        let entry = |path: &&[u8]| {
            let mut entry = format!("100644,{},", sides.from).into_bytes();
            entry.extend_from_slice(path);
            OsString::from_vec(entry)
        };
        let entries: Vec<_> = new.iter().map(entry).collect();
        // Split, a part of it would be in the repository.
        let mut args: Vec<Arg> = vec![&"-c", &"core.splitIndex=false", &"update-index", &"--add"];
        for entry in &entries {
            args.extend::<[Arg; 2]>([&"--cacheinfo", entry]);
        }
        git.get(&sides.dir, &args)?;
        Ok(Self { git, _dir: dir })
    }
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

/// Whether it is a file that git does not track.
pub(super) fn is_new(git: &Git, dir: &Path, path: &FilePath) -> Result<bool, String> {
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
    let file = dir.join(name).symlink_metadata();
    Ok(file.is_ok_and(|file| !file.is_dir()) && !git.get(dir, &new)?.is_empty())
}
