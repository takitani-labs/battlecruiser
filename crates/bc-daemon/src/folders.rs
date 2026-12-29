use crate::core::error;
use crate::system::{Mount, mounts};
use bc_engine::system;
use bc_proto::{CallError, Entry, ErrorCode, Folder};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

pub fn failure(err: io::Error) -> CallError {
    error(match err.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::InvalidInput => ErrorCode::NotFound,
        io::ErrorKind::NotADirectory => ErrorCode::NotAFolder,
        io::ErrorKind::PermissionDenied => ErrorCode::Denied,
        _ => ErrorCode::Internal,
    })
}

pub fn project(path: &str) -> Result<(String, String), CallError> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Err(error(ErrorCode::NotFound));
    }
    let path = system::real(path).map_err(failure)?;
    if !path.metadata().map_err(failure)?.is_dir() {
        return Err(error(ErrorCode::NotAFolder));
    }
    let name = path
        .file_name()
        .map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned());
    let path = system::whole_text(&path).ok_or_else(|| error(ErrorCode::NotFound))?;
    Ok((path, name))
}

fn repo(path: &Path) -> bool {
    path.join(".git").exists()
}

/// What is above every folder where each drive has a top of its own.
fn drives() -> Folder {
    let entry = |mount: Mount| Entry {
        name: system::text(&mount.path).trim_end_matches('/').into(),
        link: false,
        garbled: false,
        repo: false,
    };
    Folder {
        path: "/".into(),
        repo: false,
        folders: mounts().into_iter().map(entry).collect(),
    }
}

pub fn list(path: &str) -> Result<Folder, CallError> {
    if cfg!(windows) && path == "/" {
        return Ok(drives());
    }
    let (path, _) = project(path)?;
    let mounts: HashSet<_> = mounts()
        .into_iter()
        .filter(|m| m.far)
        .map(|m| m.path)
        .collect();
    let mut folders = vec![];
    for entry in fs::read_dir(&path).map_err(failure)? {
        let entry = entry.map_err(failure)?;
        let ty = entry.file_type().map_err(failure)?;
        let link = ty.is_symlink();
        if !ty.is_dir() && (!link || entry.path().metadata().is_ok_and(|m| !m.is_dir())) {
            continue;
        }
        let name = entry.file_name();
        folders.push(Entry {
            garbled: name.to_str().is_none(),
            name: name.to_string_lossy().into_owned(),
            link,
            repo: !mounts.contains(&entry.path()) && repo(&entry.path()),
        });
    }
    Ok(Folder {
        repo: repo(Path::new(&path)),
        path,
        folders,
    })
}
