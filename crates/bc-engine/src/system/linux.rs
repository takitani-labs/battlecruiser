use crate::Env;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};

/// What it was started with. `None` once it is over.
pub fn words(pid: i32) -> Option<Vec<String>> {
    let line = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let line = line.strip_suffix(b"\0").unwrap_or(&line);
    let words = line.split(|byte| *byte == 0);
    let words: Vec<_> = words
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect();
    (!words[0].is_empty()).then_some(words)
}

pub fn vars(pid: i32) -> Env {
    let all = fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    let all = all.split(|byte| *byte == 0).filter_map(|set| {
        let at = set.iter().position(|byte| *byte == b'=')?;
        let text = |bytes: &[u8]| OsString::from_vec(bytes.to_vec());
        Some((text(&set[..at]), text(&set[at + 1..])))
    });
    all.collect()
}

pub fn cwd(pid: i32) -> Option<PathBuf> {
    fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// What it has open that has a path, in any order.
pub fn files(pid: i32) -> Vec<PathBuf> {
    let open = fs::read_dir(format!("/proc/{pid}/fd"));
    let open = open.into_iter().flatten().flatten();
    open.filter_map(|entry| fs::read_link(entry.path()).ok())
        .filter(|path| path.is_absolute())
        .collect()
}

/// Session pickers also open other conversations for reading.
pub fn writers(pid: i32, wanted: impl Fn(&Path) -> bool) -> Vec<(PathBuf, (u64, u64))> {
    let process = PathBuf::from(format!("/proc/{pid}"));
    crate::entries(&process.join("fd"))
        .filter_map(|fd| {
            let path = fd.read_link().ok()?;
            if !wanted(&path) {
                return None;
            }
            let info = fs::read_to_string(process.join("fdinfo").join(fd.file_name()?)).ok()?;
            let held = info.lines().any(|line| {
                if let Some(flags) = line.strip_prefix("flags:") {
                    return u32::from_str_radix(flags.trim(), 8)
                        .is_ok_and(|flags| matches!(flags & 3, 1 | 2));
                }
                line.starts_with("lock:") && line.split_whitespace().any(|word| word == "WRITE")
            });
            if !held {
                return None;
            }
            let identity = super::identity(&fd, &fd.metadata().ok()?)?;
            (fd.read_link().ok()? == path).then_some((path, identity))
        })
        .collect()
}

/// Where to look at the terminal that it has open as `fd`. To look at any other file can take forever, for example over
/// a network.
pub fn terminal(pid: i32, fd: i32) -> Option<PathBuf> {
    let file = PathBuf::from(format!("/proc/{pid}/fd/{fd}"));
    let is_terminal = fs::read_link(&file).is_ok_and(|to| to.starts_with("/dev/pts"));
    is_terminal.then_some(file)
}

pub fn all() -> Vec<i32> {
    let all = fs::read_dir("/proc").into_iter().flatten().flatten();
    all.filter_map(|process| process.file_name().to_str()?.parse().ok())
        .collect()
}

pub fn children(pid: i32) -> Vec<i32> {
    let threads = fs::read_dir(format!("/proc/{pid}/task"));
    let mut all = vec![];
    for thread in threads.into_iter().flatten().flatten() {
        let children = fs::read_to_string(thread.path().join("children"));
        let children = children.unwrap_or_default();
        all.extend(children.split_whitespace().flat_map(str::parse::<i32>));
    }
    all
}

/// As `now` says it. A later program with the same number has another one. `None` once it is over.
pub fn started(pid: i32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, after) = stat.rsplit_once(')')?;
    let mut fields = after.split_whitespace();
    // Only its parent has not asked how it ended.
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    fields.nth(18)?.parse().ok()
}

/// How much `now` grows in a second.
pub fn second() -> u64 {
    let hertz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    u64::try_from(hertz).unwrap_or(100).max(1)
}

/// Since the machine started.
pub fn now() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now) };
    let (seconds, nanos) = (now.tv_sec.max(0) as u64, now.tv_nsec.max(0) as u64);
    seconds * second() + nanos * second() / 1_000_000_000
}
