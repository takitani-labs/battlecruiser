use rustix::fs::inotify::{CreateFlags, WatchFlags, add_watch, init};
use smol::Async;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;

/// What happens to the files in a folder.
pub struct News(Async<OwnedFd>);

impl News {
    pub fn new() -> io::Result<Self> {
        let events = init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        Ok(Self(Async::new(events)?))
    }

    pub fn watch(&self, folder: &Path) {
        let flags = WatchFlags::CREATE
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO;
        let _ = add_watch(&self.0, folder, flags);
    }

    /// Returns once something happened since the last time.
    pub async fn next(&self) -> io::Result<()> {
        let mut what = [0; 4096];
        let read = |events: &OwnedFd| Ok(rustix::io::read(events, &mut what)?);
        self.0.read_with(read).await.map(|_| ())
    }
}
