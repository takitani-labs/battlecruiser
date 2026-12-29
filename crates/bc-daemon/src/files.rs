//! Finds and reads a text that a conversation names, often with less than its whole path.

#[cfg(test)]
mod tests;

use crate::core::error;
use crate::folders::failure;
use crate::worktree::Git;
use bc_engine::system::{self, OsStrExt as _};
use bc_proto::{CallError, ErrorCode, FileKind, MEDIA, PAGES, Reply};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// More than anybody reads, and what one message can still bring.
const MOST: u64 = 4 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub struct Wanted {
    pub find: bool,
    pub path: String,
    pub beside: Option<String>,
    /// Of the thread.
    pub folder: String,
    /// As `db::touched`.
    pub touched: Vec<String>,
    pub others: Vec<String>,
}

pub fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn read(git: &Git, person: Option<PathBuf>, wanted: &Wanted) -> Result<Reply, CallError> {
    let path = find(git, person.as_deref(), wanted).ok_or_else(|| {
        let what = match whole(person.as_deref(), &wanted.path) {
            Some(_) => format!("There is no {}.", wanted.path),
            None => format!("There is no {} in {}.", wanted.path, wanted.folder),
        };
        failed(ErrorCode::NotFound, what)
    })?;
    let path = system::real(&path).map_err(failure)?;
    if wanted.find {
        let kind = kind(&path)?;
        let path = system::whole_text(&path)
            .ok_or_else(|| failed(ErrorCode::Denied, "The path is not valid UTF-8.".into()))?;
        return Ok(Reply::Found { path, kind });
    }
    let mut data = vec![];
    let file = File::open(&path).map_err(failure)?;
    file.take(MOST + 1)
        .read_to_end(&mut data)
        .map_err(failure)?;
    let refuse = |why| Err(failed(ErrorCode::Denied, format!("{} {why}", wanted.path)));
    if data.len() as u64 > MOST {
        return refuse("is larger than 4 MB.");
    }
    if data.contains(&0) {
        return refuse("is not a text.");
    }
    Ok(Reply::File {
        path: system::text(&path),
        text: String::from_utf8_lossy(&data).into_owned(),
    })
}

fn kind(path: &Path) -> Result<FileKind, CallError> {
    if path.is_dir() {
        return Ok(FileKind::Folder);
    }
    let file = File::open(path).map_err(failure)?;
    let ext = path.extension().and_then(OsStr::to_str);
    let ext = ext.map(str::to_ascii_lowercase).unwrap_or_default();
    if MEDIA.contains(&ext.as_str()) {
        return Ok(FileKind::Media);
    }
    let mut sample = Vec::new();
    file.take(8000).read_to_end(&mut sample).map_err(failure)?;
    Ok(if sample.contains(&0) {
        FileKind::Other
    } else if PAGES.contains(&ext.as_str()) {
        FileKind::Page
    } else {
        FileKind::Text
    })
}

fn failed(code: ErrorCode, message: String) -> CallError {
    CallError {
        message,
        ..error(code)
    }
}

/// `None` when the path says only where to go from somewhere.
fn whole(person: Option<&Path>, path: &str) -> Option<PathBuf> {
    if path == "~" {
        return person.map(Path::to_path_buf);
    }
    match path.strip_prefix("~/") {
        Some(rest) => Some(person?.join(rest)),
        None => Path::new(path).is_absolute().then(|| path.into()),
    }
}

/// A folder as the engines write it: from the thread's own, or from the person's.
pub fn folder(person: Option<&Path>, own: &Path, path: &str) -> Option<PathBuf> {
    match path.starts_with('~') {
        true => whole(person, path),
        false => Some(own.join(path)),
    }
}

fn find(git: &Git, person: Option<&Path>, wanted: &Wanted) -> Option<PathBuf> {
    if wanted.path.is_empty() {
        return None;
    }
    // A pipe would never end.
    let there = |path: &PathBuf| {
        path.metadata()
            .is_ok_and(|meta| meta.is_file() || wanted.find && meta.is_dir())
    };
    if let Some(path) = whole(person, &wanted.path) {
        return Some(path).filter(there);
    }
    let end = Path::new(&wanted.path);
    let folder = Path::new(&wanted.folder);
    let beside = wanted.beside.as_deref().and_then(|p| Path::new(p).parent());
    let near = beside.into_iter().chain([folder]);
    if let Some(path) = near.map(|near| near.join(&wanted.path)).find(there) {
        return Some(path);
    }
    if wanted.path.ends_with('/') {
        return None;
    }
    end.file_name()?;
    let end = end.strip_prefix(".").unwrap_or(end);
    let within = |folders: &[String]| {
        let folders = folders.iter();
        let folders = folders.map(|at| whole(person, at).unwrap_or_else(|| folder.join(at)));
        let mut paths = folders.flat_map(|at| [at.join(name(&wanted.path)), at.join(end)]);
        paths.find(|path| path.ends_with(end) && path.is_file())
    };
    within(&wanted.touched)
        .or_else(|| in_repository(git, folder, end))
        .or_else(|| within(&wanted.others))
        .or_else(|| in_worktrees(git, folder, end))
}

fn in_repository(git: &Git, folder: &Path, end: &Path) -> Option<PathBuf> {
    let all: [&dyn AsRef<OsStr>; 6] = [
        &"ls-files",
        &"-z",
        &"--cached",
        &"--others",
        &"--exclude-standard",
        &":/",
    ];
    let all = git.get(folder, &all).ok()?;
    let same = all
        .split(|b| *b == 0)
        .map(|path| Path::new(OsStr::from_bytes(path)));
    let same = same
        .filter(|path| path.ends_with(end))
        .map(|path| folder.join(path));
    newest(same)
}

fn in_worktrees(git: &Git, folder: &Path, end: &Path) -> Option<PathBuf> {
    if end.starts_with("..") {
        return None;
    }
    let trees = crate::worktree::known(git, folder).ok()?;
    if trees.len() < 2 {
        return None;
    }
    let here = git.root(folder).ok()??;
    let paths = trees.into_iter().filter(|tree| tree.path != here);
    newest(paths.map(|tree| tree.path.join(end)))
}

fn newest(paths: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    paths
        .filter(|path| path.is_file())
        .max_by_key(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok())
}
