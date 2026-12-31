use super::Checkout;
use anyhow::{Context as _, Result, ensure};
use bc_proto::{PROTO, home};
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::os::fd::AsFd as _;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn sandbox(folder: &Path) -> Command {
    let mut command = Command::new("bwrap");
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args([
            "--unshare-all",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
            "--ro-bind",
            "/usr",
            "/usr",
            "--ro-bind",
            "/bin",
            "/bin",
            "--ro-bind",
            "/lib",
            "/lib",
            "--ro-bind-try",
            "/lib64",
            "/lib64",
            // Debian routes tools such as cc and awk through these links.
            "--ro-bind-try",
            "/etc/alternatives",
            "/etc/alternatives",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--dir",
            "/home/worker/.codex",
            "--setenv",
            "PATH",
            "/usr/bin:/bin",
            "--setenv",
            "HOME",
            "/home/worker",
            "--setenv",
            "CODEX_HOME",
            "/home/worker/.codex",
            "--setenv",
            "SHELL",
            "/bin/bash",
            "--setenv",
            "LANG",
            "C.UTF-8",
            "--bind",
        ])
        .arg(folder)
        .args(["/work", "--chdir", "/work"]);
    command
}

fn checkout(request: &Checkout) -> Result<(PathBuf, File)> {
    ensure!(
        request.proto == PROTO,
        "Update Battlecruiser on the destination"
    );
    let project = Path::new(&request.project);
    ensure!(
        project.is_absolute()
            && project.canonicalize()? == project
            && project.join(".git").symlink_metadata()?.is_dir(),
        "Map a Git repository root"
    );
    let parent = PathBuf::from(format!("{}--worktrees", request.project));
    if !parent.try_exists()? {
        fs::DirBuilder::new().mode(0o700).create(&parent)?;
    }
    ensure!(
        parent.symlink_metadata()?.is_dir(),
        "Invalid checkout parent"
    );
    let folder = parent.join(format!("teleport-{}", request.workspace));
    if !folder.try_exists()? {
        let scratch = tempfile::Builder::new()
            .prefix(".teleport-")
            .tempdir_in(&parent)?;
        // Expose the source only for the initial clone. No local Git hooks, work files or account settings.
        let status = sandbox(scratch.path())
            .arg("--ro-bind")
            .arg(project.join(".git"))
            .arg("/source")
            .args([
                "--",
                "/bin/sh",
                "-ec",
                "git clone -q --no-local --depth 1 --no-tags /source . && git remote remove origin",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status()
            .context("Install Bubblewrap on the destination")?;
        ensure!(
            status.success(),
            "Cannot clone the mapped repository in Bubblewrap"
        );
        fs::rename(scratch.path(), &folder)?;
    }
    ensure!(
        folder.symlink_metadata()?.is_dir(),
        "Invalid Teleport checkout"
    );
    let lock = File::open(&folder)?;
    lock.try_lock().context("The Teleport checkout is in use")?;
    Ok((folder, lock))
}

pub(super) fn run() -> Result<()> {
    // A buffered stdin would steal the exec-server's first request.
    let mut input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let mut size = [0; 2];
    input.read_exact(&mut size)?;
    let mut bytes = vec![0; u16::from_be_bytes(size) as usize];
    input.read_exact(&mut bytes)?;
    drop(input);
    let request: Checkout = serde_json::from_slice(&bytes)?;
    let codex = home::home()
        .context("Missing Battlecruiser home")?
        .join("bin/codex");
    let codex = if codex.is_file() {
        codex
    } else {
        PathBuf::from("/usr/bin/codex")
    };
    ensure!(
        codex.is_file(),
        "Install the standalone Codex binary in the Battlecruiser bin directory"
    );
    let (folder, _lock) = checkout(&request)?;
    let status = sandbox(&folder)
        .arg("--ro-bind")
        .arg(codex)
        .arg("/opt/codex")
        .args(["--", "/opt/codex", "exec-server", "--listen", "stdio"])
        .status()?;
    ensure!(status.success(), "Codex exec-server stopped");
    Ok(())
}
