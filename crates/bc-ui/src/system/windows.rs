use bc_proto::home;
use gpui::{App, Bounds, DEFAULT_WINDOW_SIZE, WindowBounds};
use std::fs::{self, File};
use std::io;
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};

pub use smol::net::TcpStream as Stream;

pub async fn connect(socket: &Path) -> io::Result<Stream> {
    let socket = socket.to_owned();
    smol::unblock(move || home::connect(&socket))
        .await?
        .try_into()
}

/// A path as another program printed it.
pub fn path(bytes: &[u8]) -> PathBuf {
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// The folder of the person lets nobody else in, and what is made in there neither.
pub fn own_folder(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)
}

pub fn open_plain(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// Without the black window of a console.
pub fn quiet(command: &mut Command) -> &mut Command {
    command.creation_flags(CREATE_NO_WINDOW)
}

/// What ends the program that starts it does not reach it.
pub fn apart(command: &mut Command) -> &mut Command {
    command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
}

/// What to start so that a new build can take the place of this program while it runs. The system locks the file of
/// a program that runs, so that is a copy.
pub fn may_be_replaced(exe: &Path, home: &Path) -> io::Result<PathBuf> {
    let folder = home.join("running");
    fs::create_dir_all(&folder)?;
    let copy = folder.join(format!("battlecruiserd-{}.exe", home::build_of(exe)?));
    for old in fs::read_dir(&folder)?.flatten() {
        // It fails for one that runs, and that is fine.
        if old.path() != copy {
            let _ = fs::remove_file(old.path());
        }
    }
    if !copy.exists() {
        fs::copy(exe, &copy)?;
    }
    Ok(copy)
}

pub fn print_nothing() {}

/// A window without a size of its own gets one as tall as the screen, and the taskbar covers the end of it.
pub fn first_bounds(cx: &App) -> Option<WindowBounds> {
    let free = cx.primary_display()?.visible_bounds();
    let size = DEFAULT_WINDOW_SIZE.min(&free.size.map(|side| side * 0.9));
    let bounds = Bounds::centered_at(free.center(), size);
    Some(WindowBounds::Windowed(bounds))
}
