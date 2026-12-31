use anyhow::{Context as _, Result, bail, ensure};
use rustix::fs::{self, Mode, OFlags};
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

pub const MAX_FILE: usize = 8 * 1024 * 1024;
pub const MAX_FILES: usize = 50_000;

/// Custom data directories may have ordinary names and sit inside a checkout.
pub fn private_roots(root: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    let homes = ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "KIMI_CODE_HOME"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .chain(bc_proto::home::home());
    for home in homes {
        if !home.try_exists()? {
            continue;
        }
        if let Ok(relative) = home.canonicalize()?.strip_prefix(root) {
            ensure!(
                !relative.as_os_str().is_empty(),
                "Cannot send an agent data directory"
            );
            paths.push(relative.to_owned());
        }
    }
    Ok(paths)
}

pub fn source(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 4096
        && name.split('/').all(|part| {
            let p = part.to_ascii_lowercase();
            !matches!(
                p.as_str(),
                "" | "."
                    | ".."
                    | ".git"
                    | ".ssh"
                    | ".gnupg"
                    | ".aws"
                    | ".azure"
                    | ".kube"
                    | ".docker"
                    | ".npmrc"
                    | ".pypirc"
                    | ".netrc"
                    | ".git-credentials"
                    | ".gitconfig"
                    | ".config"
                    | ".agents"
                    | ".t3"
                    | ".local"
                    | ".cache"
                    | ".auth"
                    | ".password-store"
                    | ".vault"
                    | ".yarnrc"
                    | ".yarnrc.yml"
                    | ".gcp"
                    | ".claude.json"
                    | "token.json"
                    | "oauth_creds.json"
                    | ".pgpass"
                    | ".op_session"
                    | "service-account.json"
                    | "secrets"
                    | "secret"
                    | "state.db-wal"
                    | "state.db-shm"
                    | ".cursor"
                    | ".gemini"
                    | ".grok"
                    | ".antigravity"
                    | ".opencode"
                    | ".battlecruiser"
                    | "auth.json"
                    | "tokens.json"
                    | "id_rsa"
                    | "id_ed25519"
                    | "id_ecdsa"
                    | "id_dsa"
                    | "state.db"
                    | "machines.json"
            ) && ![".env", ".codex", ".claude", ".kimi", ".worktree", ".secret"]
                .iter()
                .any(|prefix| p.starts_with(prefix))
                && ![
                    ".sqlite",
                    ".sqlite3",
                    ".pem",
                    ".key",
                    ".p12",
                    ".pfx",
                    ".jks",
                    ".keystore",
                    ".env",
                    ".kdbx",
                ]
                .iter()
                .any(|suffix| p.ends_with(suffix))
                && (!p.contains("credentials")
                    || matches!(
                        p.rsplit('.').next(),
                        Some(
                            "rs" | "py"
                                | "ts"
                                | "tsx"
                                | "js"
                                | "go"
                                | "cs"
                                | "java"
                                | "kt"
                                | "swift"
                                | "rb"
                        )
                    ))
                && !p.contains(".env.")
                && !p.contains("secrets.")
                && !p.contains(['\\', '\0'])
                && !p.ends_with("--worktrees")
        })
}

pub fn check_text(data: &[u8]) -> Result<()> {
    for line in data.split(|b| *b == b'\n') {
        if line.contains(&b'-')
            && let Ok(text) = std::str::from_utf8(line)
            && let Some((prefix, rest)) = text.split_once("-----BEGIN ")
            && let Some((_, tail)) = rest.split_once("PRIVATE KEY-----")
            && (tail.trim().is_empty()
                || prefix.trim_end_matches([' ', '"']).ends_with(':')
                || tail
                    .strip_prefix(r"\n")
                    .is_some_and(|s| s.starts_with(char::is_alphanumeric)))
        {
            bail!("Private key in transfer");
        }
        for word in line.split(|b| !b.is_ascii_alphanumeric() && !matches!(b, b'_' | b'-')) {
            if word.len() >= 18
                && [
                    "ghp_",
                    "github_pat_",
                    "sk-ant-",
                    "sk-proj-",
                    "AKIA",
                    "xoxb-",
                ]
                .iter()
                .any(|marker| word.starts_with(marker.as_bytes()))
            {
                bail!("Possible credential in transfer");
            }
        }
    }
    Ok(())
}

/// Keep each parent open while descending. A previous command can have left symlinks or hard links behind.
fn parent(root: &Path, name: &str, create: bool) -> Result<Option<File>> {
    ensure!(source(name), "Unsafe or private path: {name:?}");
    let mut dir = File::from(fs::open(
        root,
        OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            break;
        }
        if create {
            match fs::mkdirat(&dir, part, Mode::RWXU) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => (),
                Err(e) => return Err(e.into()),
            }
        }
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        match fs::openat(&dir, part, flags, Mode::empty()) {
            Ok(next) => dir = File::from(next),
            Err(rustix::io::Errno::NOENT) if !create => return Ok(None),
            Err(e) => return Err(e).context("Unsafe directory in transfer"),
        }
        ensure!(
            matches!(
                fs::statat(&dir, ".git", fs::AtFlags::SYMLINK_NOFOLLOW),
                Err(rustix::io::Errno::NOENT)
            ),
            "Nested checkout in transfer"
        );
    }
    Ok(Some(dir))
}

fn leaf(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or_default()
}

// Check the actual volume. Case-sensitive and case-insensitive volumes exist on both platforms.
pub fn distinct<'a>(root: &Path, names: impl Iterator<Item = &'a str>) -> Result<()> {
    let probe = tempfile::Builder::new()
        .prefix(".bc-case-")
        .tempfile_in(root)?;
    let path = probe.path().file_name().context("Invalid probe path")?;
    if root.join(path.to_ascii_uppercase()).try_exists()? {
        let mut paths = std::collections::HashSet::new();
        for name in names {
            ensure!(
                paths.insert(name.to_lowercase()),
                "Conflicting case on this volume: {name:?}"
            );
        }
    }
    Ok(())
}

pub fn prune(root: &Path, name: &str) -> Result<()> {
    let mut current = name;
    while let Some((directory, _)) = current.rsplit_once('/') {
        current = directory;
        let Some(dir) = parent(root, current, false)? else {
            continue;
        };
        match fs::unlinkat(&dir, leaf(current), fs::AtFlags::REMOVEDIR) {
            Ok(()) | Err(rustix::io::Errno::NOENT) => (),
            Err(rustix::io::Errno::NOTEMPTY | rustix::io::Errno::EXIST) => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

pub fn read(root: &Path, name: &str) -> Result<Option<(Vec<u8>, bool)>> {
    let Some(dir) = parent(root, name, false)? else {
        return Ok(None);
    };
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = match fs::openat(&dir, leaf(name), flags, Mode::empty()) {
        Ok(f) => File::from(f),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("Cannot transfer {name:?}")),
    };
    let info = file.metadata()?;
    ensure!(
        info.is_file() && info.nlink() == 1,
        "Only regular, unlinked files can transfer: {name:?}"
    );
    let mut bytes = vec![];
    file.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_FILE, "File exceeds 8 MiB: {name:?}");
    Ok(Some((bytes, info.permissions().mode() & 0o111 != 0)))
}

pub fn put(root: &Path, name: &str, content: Option<(&[u8], bool)>) -> Result<()> {
    let Some(dir) = parent(root, name, content.is_some())? else {
        return Ok(());
    };
    let file = leaf(name);
    match fs::statat(&dir, file, fs::AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) if fs::FileType::from_raw_mode(stat.st_mode).is_file() && stat.st_nlink == 1 => (),
        Ok(_) => bail!("Refusing to replace a link or directory: {name:?}"),
        Err(rustix::io::Errno::NOENT) if content.is_none() => return Ok(()),
        Err(rustix::io::Errno::NOENT) => (),
        Err(e) => return Err(e.into()),
    }
    if let Some((bytes, exec)) = content {
        ensure!(bytes.len() <= MAX_FILE, "File exceeds 8 MiB");
        let temp = format!(".bc-{}", bc_proto::RequestId::new_v4());
        let flags = OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC;
        let mode = if exec {
            Mode::RWXU
        } else {
            Mode::RUSR | Mode::WUSR
        };
        let mut f = File::from(fs::openat(&dir, temp.as_str(), flags, mode)?);
        let result = f
            .write_all(bytes)
            .and_then(|_| Ok(fs::renameat(&dir, temp.as_str(), &dir, file)?));
        if let Err(e) = result {
            let _ = fs::unlinkat(&dir, temp.as_str(), fs::AtFlags::empty());
            return Err(e.into());
        }
    } else {
        fs::unlinkat(&dir, file, fs::AtFlags::empty())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn machines_private_paths_traversal_and_oversize_are_refused() {
        for name in [
            "../x",
            "/absolute",
            "a//b",
            "src/.git/config",
            "x/.env.test",
            "x/credentials.json",
            ".grok/sessions/a/updates.jsonl",
            "x/.codex/history.jsonl",
            ".claude-profiles/home/token",
            "config/id_rsa",
            "private.key",
            ".ssh/config",
            "p/.aws/config",
            "x/secret.env",
        ] {
            assert!(!source(name), "{name}");
        }
        assert!(source("src/git changes.rs"));
        assert!(source("tests/test_credentials_parser.py"));
        let header = concat!("-----BEGIN ", "PRIVATE KEY-----");
        let json = serde_json::json!({"private_key": format!("{header}\nexample\n")});
        assert!(check_text(json.to_string().as_bytes()).is_err());
        let dir = tempfile::tempdir().unwrap();
        let f = File::create(dir.path().join("large")).unwrap();
        f.set_len(MAX_FILE as u64 + 1).unwrap();
        assert!(read(dir.path(), "large").is_err());
        assert!(check_text(b"-----BEGIN PRIVATE KEY-----\n").is_err());
    }
}
