//! Where a daemon and its windows find each other. Both sides have to agree, so it is here.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Set it to run a second, separate Battlecruiser, for example in tests.
pub const HOME_VAR: &str = "BATTLECRUISER_HOME";
/// For the agent of a thread: the program that opens other threads, and the number of its own.
pub const DAEMON_VAR: &str = "BATTLECRUISERD";
pub const THREAD_VAR: &str = "BATTLECRUISER_THREAD";
pub const CHROME_VAR: &str = "BATTLECRUISER_CHROME";

/// Where the others have `HOME`, Windows has a variable of its own. To be called before any thread starts.
pub fn name_the_person() {
    #[cfg(windows)]
    if let Ok(person) = std::env::var("USERPROFILE") {
        unsafe { std::env::set_var("HOME", person.replace('\\', "/")) };
    }
}

/// The one directory with everything the daemon keeps. `None` without a home directory.
pub fn home() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v: &OsString| !v.is_empty());
    set(HOME_VAR).map(PathBuf::from).or_else(|| {
        #[cfg(windows)]
        return Some(PathBuf::from(set("LOCALAPPDATA")?).join("battlecruiser"));
        #[cfg(not(windows))]
        set("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(set("HOME")?).join(".local/share")))
            .map(|data| data.join("battlecruiser"))
    })
}

pub fn socket(home: &Path) -> PathBuf {
    home.join("socket")
}

/// The connection of a client. On Windows the system has such sockets as well, but Rust has no name for them.
#[cfg(unix)]
pub type Stream = std::os::unix::net::UnixStream;
#[cfg(windows)]
pub type Stream = std::net::TcpStream;

pub fn connect(socket: &Path) -> io::Result<Stream> {
    #[cfg(unix)]
    return Stream::connect(socket);
    #[cfg(windows)]
    {
        use socket2::{Domain, SockAddr, Socket, Type};
        let stream = Socket::new(Domain::UNIX, Type::STREAM, None)?;
        // Without the folder of the socket, Windows says that the network is down.
        stream
            .connect(&SockAddr::unix(socket)?)
            .map_err(|error| match error.kind() {
                io::ErrorKind::NetworkDown => io::ErrorKind::NotFound.into(),
                _ => error,
            })?;
        Ok(stream.into())
    }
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

/// The saved markdown copy of an inbox link that both the person and the agent can read.
pub fn link(home: &Path, number: u64) -> PathBuf {
    let path = home.join("links").join(format!("{number}.md"));
    std::path::absolute(&path).unwrap_or(path)
}

/// The saved raw HTML snapshot of a captured inbox link, when full content capture is enabled.
pub fn link_html(home: &Path, number: u64) -> PathBuf {
    let path = home.join("links").join(format!("{number}.html"));
    std::path::absolute(&path).unwrap_or(path)
}
