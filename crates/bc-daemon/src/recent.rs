//! The folders in which agents worked lately, from the session files that they keep. Only the folder and the time are taken
//! from those.

use crate::folders::mounts;
use bc_proto::{Millis, Recent};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead as _, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::UNIX_EPOCH;

/// Codex keeps a file for each of its helpers too: ten thousand after some busy weeks.
const NEWEST: usize = 3000;
/// Of a session, until a line names its folder. A pasted picture can stand before that line.
const HEAD: u64 = 1024 * 1024;

type Seen = HashMap<PathBuf, Millis>;

fn keep(seen: &mut Seen, path: PathBuf, at: Millis) {
    let last = seen.entry(path).or_insert(at);
    *last = at.max(*last);
}

fn changed(path: &Path) -> Option<Millis> {
    let at = path.metadata().ok()?.modified().ok()?;
    Some(at.duration_since(UNIX_EPOCH).ok()?.as_millis() as Millis)
}

/// `name` in each home of an agent, once: profiles share one by links.
fn homes(person: &Path, agent: &str, name: &str) -> HashSet<PathBuf> {
    let profiles = fs::read_dir(person.join(format!(".{agent}-profiles")));
    let profiles = profiles.into_iter().flatten().flatten().map(|e| e.path());
    let homes = profiles.chain([person.join(format!(".{agent}"))]);
    homes
        .filter_map(|home| home.join(name).canonicalize().ok())
        .collect()
}

#[derive(Deserialize)]
struct Line {
    #[serde(alias = "workDir")]
    cwd: Option<PathBuf>,
    /// Codex.
    payload: Option<Payload>,
    /// Kimi.
    #[serde(rename = "sessionDir")]
    session: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Payload {
    cwd: Option<PathBuf>,
}

fn lines(file: &Path, most: u64) -> impl Iterator<Item = Line> + use<> {
    let file = File::open(file).ok().map(|f| BufReader::new(f.take(most)));
    let lines = file.into_iter().flat_map(|f| f.split(b'\n'));
    lines
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_slice(&line).ok())
}

fn folder(session: &Path) -> Option<PathBuf> {
    lines(session, HEAD).find_map(|line| line.cwd.or_else(|| line.payload?.cwd))
}

/// The sessions in `dir`, and as many folders below it, the newest first.
fn sessions(dir: &Path, below: usize) -> Vec<(Millis, PathBuf)> {
    let mut found = vec![];
    let mut dirs = vec![(dir.to_owned(), below)];
    while let Some((dir, below)) = dirs.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(ty) if ty.is_dir() && below > 0 => dirs.push((path, below - 1)),
                Ok(ty) if ty.is_file() && path.extension().is_some_and(|e| e == "jsonl") => {
                    found.extend(changed(&path).map(|at| (at, path)));
                }
                _ => {}
            }
        }
    }
    found.sort_unstable_by(|a, b| b.cmp(a));
    found
}

fn claude(person: &Path, seen: &mut Seen) {
    for projects in homes(person, "claude", "projects") {
        // All sessions in one of these ran in the same folder. Its name says which, but not without doubt.
        for project in fs::read_dir(projects).into_iter().flatten().flatten() {
            let sessions = sessions(&project.path(), 0);
            let named = sessions.iter().take(3).find_map(|(_, path)| folder(path));
            if let (Some((at, _)), Some(folder)) = (sessions.first(), named) {
                keep(seen, folder, *at);
            }
        }
    }
}

fn codex(person: &Path, seen: &mut Seen) {
    let homes = homes(person, "codex", "sessions");
    // By year, month and day.
    let mut files: Vec<_> = homes.iter().flat_map(|dir| sessions(dir, 3)).collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    files.truncate(NEWEST);
    let workers = thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let part = files.len().div_ceil(workers).max(1);
    let read = |(at, path): &(Millis, PathBuf)| Some((folder(path)?, *at));
    thread::scope(|scope| {
        let parts = files.chunks(part);
        let parts = parts.map(|part| scope.spawn(move || part.iter().filter_map(read).collect()));
        let parts: Vec<thread::ScopedJoinHandle<Vec<_>>> = parts.collect();
        for (folder, at) in parts.into_iter().filter_map(|p| p.join().ok()).flatten() {
            keep(seen, folder, at);
        }
    });
}

fn kimi(person: &Path, seen: &mut Seen) {
    for index in homes(person, "kimi-code", "session_index.jsonl") {
        for line in lines(&index, u64::MAX) {
            let at = line.session.and_then(|dir| changed(&dir));
            if let (Some(folder), Some(at)) = (line.cwd, at) {
                keep(seen, folder, at);
            }
        }
    }
}

/// The repository around a folder. Of a worktree it is the one that the worktree was made from.
fn repository(dir: &Path, person: &Path) -> Option<PathBuf> {
    let mut around = dir.ancestors().take_while(|dir| !person.starts_with(dir));
    let root = around.find(|dir| dir.join(".git").exists())?;
    let main = || {
        let link = fs::read_to_string(root.join(".git")).ok()?;
        let own = root.join(link.strip_prefix("gitdir:")?.trim());
        let own = own.canonicalize().ok()?;
        let git = own.parent().filter(|dir| dir.ends_with(".git/worktrees"))?;
        Some(git.parent()?.parent()?.to_owned())
    };
    Some(main().unwrap_or_else(|| root.to_owned()))
}

/// When somebody last committed there, or changed to another commit.
fn moved(repo: &Path) -> Option<Millis> {
    changed(&repo.join(".git/logs/HEAD"))
}

/// The repositories of a person: those where an agent worked, and all that lie beside one of them. Also the other folders
/// where an agent worked. The latest comes first.
pub fn recent(person: &Path) -> Vec<Recent> {
    let mut seen = Seen::new();
    claude(person, &mut seen);
    codex(person, &mut seen);
    kimi(person, &mut seen);

    // Agents try things out in the first ones. In the others a look can take for ever, when their server is gone.
    let temp = ["/tmp", "/var/tmp", "/dev/shm"].map(PathBuf::from);
    let mut skipped: Vec<_> = temp.into_iter().chain([std::env::temp_dir()]).collect();
    skipped.extend(mounts().into_iter().filter(|m| m.far).map(|m| m.path));
    skipped.retain(|dir| !person.starts_with(dir));
    let skip = |path: &Path| skipped.iter().any(|dir| path.starts_with(dir));

    let (mut repos, mut plain) = (Seen::new(), Seen::new());
    for (dir, at) in seen {
        if !dir.is_absolute() || skip(&dir) {
            continue;
        }
        // A folder that is gone still counts for the repository around it.
        let mut around = dir.ancestors().map(Path::canonicalize);
        let there = around.next().and_then(Result::ok);
        let Some(left) = there.clone().or_else(|| around.find_map(Result::ok)) else {
            continue;
        };
        match (repository(&left, person), there) {
            (Some(repo), _) => keep(&mut repos, repo, at),
            (None, Some(dir)) if dir.is_dir() && !person.starts_with(&dir) => {
                keep(&mut plain, dir, at)
            }
            _ => {}
        }
    }
    let around: HashSet<_> = repos.keys().filter_map(|repo| repo.parent()).collect();
    let around: Vec<_> = around.into_iter().map(Path::to_owned).collect();
    for entry in around.iter().flat_map(fs::read_dir).flatten().flatten() {
        let path = entry.path();
        let hidden = entry.file_name().as_encoded_bytes().starts_with(b".");
        if hidden || skip(&path) || !entry.file_type().is_ok_and(|ty| ty.is_dir()) {
            continue;
        }
        // In a worktree this is a file.
        if path.join(".git").is_dir() {
            let at = moved(&path).unwrap_or(0);
            keep(&mut repos, path, at);
        }
    }
    // Somebody asked an agent something about all of what is in there.
    plain.retain(|dir, _| !repos.keys().any(|repo| repo.starts_with(dir)));

    let repos = repos.into_iter().map(|(path, at)| (path, at, true));
    let plain = plain.into_iter().map(|(path, at)| (path, at, false));
    let mut found: Vec<_> = repos
        .chain(plain)
        .filter_map(|(path, last, repo)| {
            let path = path.into_os_string().into_string().ok()?;
            Some(Recent { path, last, repo })
        })
        .collect();
    found.sort_unstable_by(|a, b| b.last.cmp(&a.last).then_with(|| a.path.cmp(&b.path)));
    found
}

#[cfg(test)]
mod tests;
