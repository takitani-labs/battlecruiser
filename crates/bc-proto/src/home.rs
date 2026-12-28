//! Where a daemon and its windows find each other. Both sides have to agree, so it is here.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Set it to run a second, separate Battlecruiser, for example in tests.
pub const HOME_VAR: &str = "BATTLECRUISER_HOME";
pub const CHROME_VAR: &str = "BATTLECRUISER_CHROME";

/// The one directory with everything the daemon keeps. `None` without a home directory.
pub fn home() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v: &OsString| !v.is_empty());
    set(HOME_VAR).map(PathBuf::from).or_else(|| {
        set("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(set("HOME")?).join(".local/share")))
            .map(|data| data.join("battlecruiser"))
    })
}

pub fn socket(home: &Path) -> PathBuf {
    home.join("socket")
}

/// What a daemon says in `build`: another string for every build of the executable. A window compares it with the
/// daemon that lies next to its own executable.
pub fn build_of(daemon: &Path) -> io::Result<String> {
    let file = std::fs::metadata(daemon)?;
    let changed = file.modified()?.duration_since(UNIX_EPOCH);
    let changed = changed.map_or(0, |since| since.as_nanos());
    Ok(format!("{changed:x}-{:x}", file.len()))
}

/// The copy that both the person and the agent can read.
pub fn tab(home: &Path, number: u64) -> PathBuf {
    let path = home.join("tabs").join(format!("{number}.md"));
    std::path::absolute(&path).unwrap_or(path)
}
