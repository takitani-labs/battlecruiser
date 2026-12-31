use super::files;
use crate::worktree::Git;
use anyhow::{Context as _, Result, bail, ensure};
use bc_proto::{Feature, PROTO, home, machines::Machines};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsFd as _;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_TREE: usize = 512 * 1024 * 1024;
const MAX_HEADER: u64 = 16 * 1024 * 1024;

#[derive(Serialize, Deserialize, PartialEq)]
struct Entry {
    hash: String,
    size: usize,
    executable: bool,
}

impl Entry {
    fn new(bytes: &[u8], executable: bool) -> Self {
        Self {
            hash: format!("{:x}", Sha256::digest(bytes)),
            size: bytes.len(),
            executable,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Request {
    proto: u32,
    key: String,
    files: BTreeMap<String, Entry>,
    args: Vec<String>,
}

fn allowed() -> Result<PathBuf> {
    let home = home::home().context("Missing Battlecruiser home")?;
    let caller = std::env::var_os(home::THREAD_VAR);
    ensure!(
        caller.is_some() || std::env::var_os(home::DAEMON_VAR).is_none(),
        "Missing calling thread"
    );
    let path = home.join(crate::DATABASE);
    if path.try_exists()? {
        let db = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let off = crate::db::off(&db)?;
        ensure!(
            !off.contains(&Feature::Machines),
            "Machines is switched off"
        );
        if let Some(id) = caller {
            let id = bc_proto::ThreadId(id.to_string_lossy().parse()?);
            let thread = crate::db::thread(&db, id)?.context("Unknown calling thread")?;
            let account =
                crate::db::account(&db, thread.config.account)?.context("Unknown account")?;
            ensure!(
                thread.is_open()
                    && thread.opened_by.is_none()
                    && thread.config.mode.is_none()
                    && account.in_use()
                    && account.mode.is_some_and(|m| m.full),
                "Only an unrestricted agent in an open, independent thread can run remote checks"
            );
            crate::agents::check_access(&home::socket(&home), id)?;
        }
    } else {
        ensure!(caller.is_none(), "No daemon data for the calling agent");
    }
    Ok(home)
}

fn snapshot(root: &Path, args: Vec<String>) -> Result<Request> {
    let git = Git::new();
    let private = files::private_roots(root)?;
    // The index still lists paths replaced by a directory, or below a directory replaced by a file.
    let status = git.status(root, "no").map_err(anyhow::Error::msg)?;
    let deleted: BTreeSet<_> = status
        .split(|b| *b == 0)
        .filter(|row| row.get(1) == Some(&b'D'))
        .filter_map(|row| row.get(3..))
        .collect();
    let names = git
        .get(
            root,
            &[
                &"ls-files",
                &"-z",
                &"--cached",
                &"--others",
                &"--exclude-standard",
            ],
        )
        .map_err(anyhow::Error::msg)?;
    let mut files = BTreeMap::new();
    let mut total = 0;
    for raw in names.split(|b| *b == 0).filter(|n| !n.is_empty()) {
        if deleted.contains(raw) {
            continue;
        }
        let name = std::str::from_utf8(raw)?;
        if !files::source(name) || private.iter().any(|p| Path::new(name).starts_with(p)) {
            continue;
        }
        let Some((data, exec)) = files::read(root, name)? else {
            continue;
        };
        files::check_text(&data).with_context(|| format!("Check {name:?} before sending"))?;
        total += data.len();
        ensure!(
            total <= MAX_TREE && files.len() < files::MAX_FILES,
            "Working copy exceeds 512 MiB or 50,000 files"
        );
        ensure!(
            files.insert(name.into(), Entry::new(&data, exec)).is_none(),
            "Resolve Git conflicts first"
        );
    }
    let mut hash = Sha256::new();
    hash.update(
        std::env::var_os("HOME")
            .unwrap_or_default()
            .as_encoded_bytes(),
    );
    hash.update([0]);
    hash.update(root.as_os_str().as_encoded_bytes());
    let info = root.metadata()?;
    hash.update(info.dev().to_le_bytes());
    hash.update(info.ino().to_le_bytes());
    Ok(Request {
        proto: PROTO,
        key: format!("{:x}", hash.finalize()),
        files,
        args,
    })
}

fn code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(1))
}

fn header(out: &mut impl Write, value: &impl Serialize) -> Result<()> {
    let data = serde_json::to_vec(value)?;
    ensure!(
        data.len() < MAX_HEADER as usize,
        "Check header exceeds 16 MiB"
    );
    out.write_all(&data)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

fn read_header<T: serde::de::DeserializeOwned>(input: &mut impl BufRead) -> Result<T> {
    let mut bytes = vec![];
    input.take(MAX_HEADER).read_until(b'\n', &mut bytes)?;
    ensure!(
        bytes.pop() == Some(b'\n'),
        "Missing or oversized check header"
    );
    Ok(serde_json::from_slice(&bytes)?)
}

pub fn send(args: &[OsString]) -> Result<i32> {
    let args = args
        .iter()
        .map(|a| a.to_str().context("Expected UTF-8 arguments"))
        .collect::<Result<Vec<_>>>()?;
    let ["--host", name, "--", command @ ..] = args.as_slice() else {
        bail!(crate::USAGE)
    };
    ensure!(!command.is_empty(), crate::USAGE);
    let home = allowed()?;
    let machines = Machines::read(&home)?;
    let host = machines
        .hosts
        .iter()
        .find(|h| h.name == *name)
        .context("Unknown machine")?;
    ensure!(host.enabled, "The configured machine is disabled");
    let root = Git::new()
        .root(&std::env::current_dir()?)
        .map_err(anyhow::Error::msg)?
        .context("Run in a Git working tree")?;
    let request = snapshot(&root, command.iter().map(|s| s.to_string()).collect())?;
    let mut ssh = Command::new("ssh")
        .args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ForwardAgent=no",
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
            "-o",
            "ForkAfterAuthentication=no",
            "-o",
            "ClearAllForwardings=yes",
            "--",
            &host.ssh,
            "battlecruiserd receive-check",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("Cannot start SSH")?;
    let mut input = ssh.stdin.take().context("Missing SSH stdin")?;
    let mut output = BufReader::new(ssh.stdout.take().context("Missing SSH stdout")?);
    let sent = (|| -> Result<()> {
        header(&mut input, &request)?;
        let wanted: BTreeSet<String> = read_header(&mut output)?;
        for name in wanted {
            let entry = request
                .files
                .get(&name)
                .context("Unexpected file request")?;
            let (data, exec) =
                files::read(&root, &name)?.context("File disappeared during sync")?;
            ensure!(
                *entry == Entry::new(&data, exec),
                "File changed during sync: {name:?}"
            );
            input.write_all(&data)?;
        }
        input.flush()?;
        let mut stdout = File::from(io::stdout().as_fd().try_clone_to_owned()?);
        io::copy(&mut output, &mut stdout)?;
        Ok(())
    })();
    // EOF cancels the remote process group. Keep stdin open while streaming the command's output.
    drop(input);
    drop(output);
    let status = ssh.wait()?;
    sent?;
    Ok(code(status))
}

fn directory(path: &Path) -> Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    }
    let info = path.symlink_metadata()?;
    ensure!(
        info.is_dir() && info.uid() == unsafe { libc::geteuid() } && info.mode() & 0o077 == 0,
        "Expected private check directory"
    );
    Ok(())
}

fn save(dir: &Path, names: &BTreeSet<String>) -> Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    header(&mut f, names)?;
    f.persist(dir.join("managed"))?;
    Ok(())
}

fn sync(
    dir: &Path,
    root: &Path,
    request: &Request,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<()> {
    let old: BTreeSet<String> = match File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join("managed"))
    {
        Ok(file) => read_header(&mut BufReader::new(file))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => return Err(e.into()),
    };
    let mut wanted = BTreeSet::new();
    let mut total = 0;
    ensure!(request.files.len() <= files::MAX_FILES, "Too many files");
    for (name, entry) in &request.files {
        ensure!(
            entry.size <= files::MAX_FILE && files::source(name),
            "Unsafe or oversized file"
        );
        total += entry.size;
        ensure!(total <= MAX_TREE, "Working copy exceeds 512 MiB");
    }
    let names: BTreeSet<_> = request.files.keys().cloned().collect();
    files::distinct(root, names.iter().map(String::as_str))?;
    // A managed file can become a directory or vice versa. Never remove a nonempty directory.
    for name in old.difference(&names) {
        files::put(root, name, None)?;
        files::prune(root, name)?;
    }
    for (name, entry) in &request.files {
        if let Some((local, exec)) = files::read(root, name)? {
            ensure!(
                old.contains(name),
                "Refusing to overwrite generated file {name:?}"
            );
            if *entry == Entry::new(&local, exec) {
                continue;
            }
        }
        wanted.insert(name.clone());
    }
    // A broken connection can leave a partial sync. Remember its files so the next request can repair it.
    save(dir, &names)?;
    header(output, &wanted)?;
    for name in wanted {
        let entry = &request.files[&name];
        let mut data = vec![0; entry.size];
        input.read_exact(&mut data)?;
        ensure!(
            Entry::new(&data, entry.executable) == *entry,
            "Check transfer failed verification"
        );
        files::put(root, &name, Some((&data, entry.executable)))?;
    }
    Ok(())
}

pub fn receive() -> Result<i32> {
    let home = allowed()?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&home)?;
    let mut input = BufReader::new(io::stdin());
    let request: Request = read_header(&mut input)?;
    ensure!(request.proto == PROTO, "Incompatible check protocol");
    ensure!(
        request.key.len() == 64 && request.key.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid working copy key"
    );
    let (exe, args) = request.args.split_first().context("Missing command")?;
    let checks = home.join("checks");
    directory(&checks)?;
    let dir = checks.join(&request.key);
    directory(&dir)?;
    let lock = File::open(&dir)?;
    lock.try_lock()
        .context("Another check is using this working copy")?;
    let root = dir.join("source");
    directory(&root)?;
    ensure!(
        !root.join(".git").try_exists()?,
        "Refusing to sync into a Git checkout"
    );
    sync(&dir, &root, &request, &mut input, &mut io::stdout().lock())?;
    static CANCELLED: AtomicBool = AtomicBool::new(false);
    extern "C" fn cancel(_: libc::c_int) {
        CANCELLED.store(true, Ordering::Relaxed);
    }
    // Some SSH servers send a hangup before closing the input stream.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        libc::sigemptyset(&mut action.sa_mask);
        action.sa_sigaction = cancel as *const () as libc::sighandler_t;
        for signal in [libc::SIGHUP, libc::SIGTERM, libc::SIGINT] {
            if libc::sigaction(signal, &action, std::ptr::null_mut()) == -1 {
                return Err(io::Error::last_os_error().into());
            }
        }
    }
    let mut poll = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    ensure!(
        !CANCELLED.load(Ordering::Relaxed)
            && input.buffer().is_empty()
            && unsafe { libc::poll(&mut poll, 1, 0) } == 0,
        "Check cancelled before launch"
    );
    let mut child = Command::new(exe)
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .process_group(0)
        .spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(code(status));
        }
        // Also fires when the SSH client disappears.
        if CANCELLED.load(Ordering::Relaxed) || unsafe { libc::poll(&mut poll, 1, 100) } != 0 {
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
            bail!("Check cancelled");
        }
    }
}
