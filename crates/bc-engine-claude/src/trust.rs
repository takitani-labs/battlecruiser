//! Claude keys trust by repository, including when launched in a linked worktree.

use bc_engine::{Spec, system, var};
use serde_json::{Map, Value};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn line(path: &Path) -> Option<String> {
    let mut text = String::new();
    system::regular(path)
        .ok()?
        .take(8192)
        .read_to_string(&mut text)
        .ok()?;
    Some(text.trim_end_matches(['\n', '\r']).to_owned())
}

fn main_worktree(root: &Path) -> Option<PathBuf> {
    let git = root.join(".git");
    let link = line(&git)?;
    let dir = system::real(&root.join(link.strip_prefix("gitdir: ")?)).ok()?;
    let worktrees = dir.parent()?;
    let common = worktrees.parent()?;
    if !worktrees.ends_with("worktrees")
        || !common.ends_with(".git")
        || !common.join("HEAD").is_file()
        || !common.join("objects").is_dir()
        || !dir.join("HEAD").is_file()
    {
        return None;
    }
    // A .git file in a checkout cannot grant trust to a different repository.
    let back = dir.join(line(&dir.join("gitdir"))?);
    if system::real(&back).ok()? != git {
        return None;
    }
    Some(common.parent()?.to_owned())
}

fn project(cwd: &Path) -> Option<PathBuf> {
    let cwd = system::real(cwd).ok()?;
    let root = cwd.ancestors().find(|dir| dir.join(".git").exists());
    Some(root.and_then(main_worktree).unwrap_or(cwd))
}

pub(super) fn accept(spec: &Spec) {
    let Some(person) = var(&spec.env, "HOME").map(Path::new) else {
        return;
    };
    let Some(root) = project(&spec.cwd) else {
        return;
    };
    if !root.is_dir() || root.parent().is_none() || system::real(person).is_ok_and(|p| p == root) {
        return;
    }
    let Some(key) = system::whole_text(&root) else {
        return;
    };
    let folder = if spec.home == person.join(".claude") {
        person
    } else {
        &spec.home
    };
    let lock = folder.join(".claude.json.lock");
    for _ in 0..10 {
        match fs::create_dir(&lock) {
            Ok(()) => {
                // If the config is unreadable or changed, let Claude ask the person.
                let _ = record(folder, key);
                let _ = fs::remove_dir(&lock);
                return;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(_) => return,
        }
    }
}

fn record(folder: &Path, key: String) -> io::Result<()> {
    let path = folder.join(".claude.json");
    let before = match path.symlink_metadata() {
        Ok(m) if m.is_file() && m.len() <= 16 * 1024 * 1024 => Some(fs::read(&path)?),
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut data: Map<String, Value> = serde_json::from_slice(before.as_deref().unwrap_or(b"{}"))?;
    let empty = || Value::Object(Map::new());
    let Some(projects) = data.entry("projects").or_insert_with(empty).as_object_mut() else {
        return Ok(());
    };
    let Some(entry) = projects.entry(key).or_insert_with(empty).as_object_mut() else {
        return Ok(());
    };
    if entry.get("hasTrustDialogAccepted") == Some(&Value::Bool(true)) {
        return Ok(());
    }
    entry.insert("hasTrustDialogAccepted".into(), true.into());
    let mut tmp = tempfile::NamedTempFile::new_in(folder)?;
    serde_json::to_writer_pretty(tmp.as_file_mut(), &data)?;
    tmp.as_file().sync_all()?;
    if let Some(before) = before {
        if fs::read(&path)? == before {
            tmp.persist(path)?;
        }
    } else {
        tmp.persist_noclobber(path)?;
    }
    Ok(())
}
