use rustix::event::kqueue::{Event, EventFilter, EventFlags, VnodeEvents, kevent, kqueue};
use rustix::io::{FdFlags, fcntl_setfd};
use smol::Async;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::path::Path;
use std::ptr::null_mut;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// What happens to the files in a folder. A build puts new files there: to write into one that runs would end it.
pub struct News {
    events: Async<OwnedFd>,
    /// The queue forgets it once it is closed.
    folder: Mutex<Option<File>>,
}

impl News {
    pub fn new() -> io::Result<Self> {
        let events = kqueue()?;
        fcntl_setfd(&events, FdFlags::CLOEXEC)?;
        Ok(Self {
            // A queue never waits by itself, and refuses to be told so.
            events: Async::new_nonblocking(events)?,
            folder: Mutex::default(),
        })
    }

    pub fn watch(&self, folder: &Path) {
        let Ok(folder) = File::open(folder) else {
            return;
        };
        let changes = EventFilter::Vnode {
            vnode: folder.as_raw_fd(),
            flags: VnodeEvents::WRITE,
        };
        let flags = EventFlags::ADD | EventFlags::CLEAR;
        let watch = [Event::new(changes, flags, null_mut())];
        let nothing: &mut [Event] = &mut [];
        let _ = unsafe { kevent(&self.events, &watch, nothing, Some(Duration::ZERO)) };
        *self.folder.lock().unwrap_or_else(PoisonError::into_inner) = Some(folder);
    }

    /// Returns once something happened since the last time.
    pub async fn next(&self) -> io::Result<()> {
        let read = |events: &OwnedFd| {
            let mut what = Vec::with_capacity(8);
            let to = rustix::buffer::spare_capacity(&mut what);
            match unsafe { kevent(events, &[], to, Some(Duration::ZERO)) }? {
                0 => Err(io::ErrorKind::WouldBlock.into()),
                _ => Ok(()),
            }
        };
        self.events.read_with(read).await
    }
}
