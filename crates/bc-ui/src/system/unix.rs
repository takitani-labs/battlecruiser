use gpui::{App, WindowBounds};
use rustix::fs::OFlags;
use std::ffi::OsStr;
use std::fs::{DirBuilder, File};
use std::io;
use std::os::fd::AsRawFd as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

pub use smol::net::unix::UnixStream as Stream;

pub async fn connect(socket: &Path) -> io::Result<Stream> {
    Stream::connect(socket).await
}

/// A path as another program printed it.
pub fn path(bytes: &[u8]) -> PathBuf {
    OsStr::from_bytes(bytes).into()
}

/// Makes a folder that nobody else can look into.
pub fn own_folder(folder: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(folder)
}

/// Opening a pipe would wait for its other end.
pub fn open_plain(path: &Path) -> io::Result<File> {
    let flags = OFlags::NONBLOCK.bits().cast_signed();
    File::options().read(true).custom_flags(flags).open(path)
}

/// Without a window of its own.
pub fn quiet(command: &mut Command) -> &mut Command {
    command
}

/// What ends the program that starts it does not reach it.
pub fn apart(command: &mut Command) -> &mut Command {
    command.process_group(0)
}

/// What to start so that a new build can take the place of this program while it runs.
pub fn may_be_replaced(exe: &Path, _home: &Path) -> io::Result<PathBuf> {
    Ok(exe.into())
}

/// From here on, what is printed goes nowhere.
pub fn print_nothing() {
    if let Ok(nothing) = File::options().write(true).open("/dev/null") {
        unsafe { libc::dup2(nothing.as_raw_fd(), libc::STDOUT_FILENO) };
    }
}

/// Where the first window goes. `None` for whatever the desktop chooses.
pub fn first_bounds(_: &App) -> Option<WindowBounds> {
    None
}
