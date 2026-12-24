use crate::core::error;
use bc_proto::{CallError, Entry, ErrorCode, Folder};
use std::fs;
use std::io;
use std::path::Path;

fn failure(err: io::Error) -> CallError {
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

pub fn list(path: &str) -> Result<Folder, CallError> {
    let (path, _) = project(path)?;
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
        });
    }
    Ok(Folder { path, folders })
}
