use crate::core::error;
use bc_proto::{CallError, Entry, ErrorCode, Folder};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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
    let path = path.canonicalize().map_err(failure)?;
    if !path.metadata().map_err(failure)?.is_dir() {
        return Err(error(ErrorCode::NotAFolder));
    }
    let name = path
        .file_name()
        .map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned());
    let path = path
        .into_os_string()
        .into_string()
        .map_err(|_| error(ErrorCode::NotFound))?;
    Ok((path, name))
}

pub struct Mount {
    pub path: PathBuf,
    /// Over a network, or by a program. A look into it takes for ever when that is gone.
    pub far: bool,
}

pub fn mounts() -> Vec<Mount> {
    let all = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    all.lines().filter_map(mount).collect()
}

fn mount(line: &str) -> Option<Mount> {
    let (place, source) = line.split_once(" - ")?;
    let kind = source.split(' ').next()?;
    let far = ["nfs", "cifs", "smb", "fuse.", "9p", "ceph", "afs", "autofs"];
    // The kernel writes a space in a name as its number.
    let path = place.split(' ').nth(4)?.replace("\\040", " ");
    Some(Mount {
        path: path.into(),
        far: far.iter().any(|far| kind.starts_with(far)),
    })
}

fn repo(path: &Path) -> bool {
    path.join(".git").exists()
}

pub fn list(path: &str) -> Result<Folder, CallError> {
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
