use super::Mount;
use bc_engine::system::{session_on, started};
use rustix::event::kqueue::{
    Event, EventFilter, EventFlags, ProcessEvents, UserDefinedFlags, UserFlags, VnodeEvents,
    kevent, kqueue,
};
use rustix::fs::{fcntl_getfl, fcntl_setfl, fstatfs};
use rustix::io::{Errno, FdFlags, fcntl_setfd};
use rustix::process::Pid;
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use std::ffi::{CStr, OsStr};
use std::fs::{self, File};
use std::io;
use std::net::IpAddr;
use std::os::fd::{AsFd, AsRawFd as _, FromRawFd as _, OwnedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::Duration;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

/// A file that is gone with the last one who has it open.
pub fn nameless(_name: &str) -> io::Result<File> {
    tempfile::tempfile()
}

/// The program of this process, for when another one lies in its place. The system runs only what has a name, so this is
/// a copy. Where programs lie as well as here, it shares the space of the original.
pub fn own_program(dir: &Path) -> PathBuf {
    let own = dir.join("running");
    let Ok(exe) = std::env::current_exe() else {
        return own;
    };
    // This process can be the copy.
    if exe == own {
        return own;
    }
    // To write over a program that runs would end it.
    let _ = fs::remove_file(&own);
    match fs::copy(&exe, &own) {
        Ok(_) => own,
        Err(error) => {
            log!("Can't keep a copy of {}: {error}", exe.display());
            exe
        }
    }
}

/// Where Chrome keeps its data unless told otherwise.
pub fn chrome() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|s| !s.is_empty())?;
    Some(Path::new(&home).join("Library/Application Support/Google/Chrome"))
}

fn queue(first: Event) -> io::Result<OwnedFd> {
    let events = kqueue()?;
    fcntl_setfd(&events, FdFlags::CLOEXEC)?;
    add(&events, first)?;
    Ok(events)
}

fn add(events: &OwnedFd, event: Event) -> rustix::io::Result<()> {
    let nothing: &mut [Event] = &mut [];
    unsafe { kevent(events, &[event], nothing, Some(Duration::ZERO)) }.map(|_| ())
}

/// Can be read from once the process is over, or an instant before.
pub fn end_of(pid: i32) -> io::Result<OwnedFd> {
    let pid = Pid::from_raw(pid).ok_or(io::ErrorKind::InvalidInput)?;
    let flags = EventFlags::ADD | EventFlags::ONESHOT;
    let flagged = |flags, user_flags| EventFilter::User {
        ident: 0,
        flags,
        user_flags,
    };
    let events = queue(Event::new(
        flagged(UserFlags::empty(), UserDefinedFlags::new(0)),
        flags,
        null_mut(),
    ))?;
    let end = EventFilter::Proc {
        pid,
        flags: ProcessEvents::EXIT,
    };
    match add(&events, Event::new(end, flags, null_mut())) {
        Ok(()) => {}
        // It is over already, and nobody has asked how it ended.
        Err(Errno::SRCH) => {
            let now = flagged(UserFlags::TRIGGER, UserDefinedFlags::new(0));
            add(&events, Event::new(now, EventFlags::empty(), null_mut()))?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(events)
}

/// A process that is no child of ours. A later one with the same number is another one.
pub struct Other {
    pid: i32,
    started: u64,
}

impl Other {
    pub fn find(pid: i32) -> Option<Self> {
        let started = started(pid)?;
        Some(Self { pid, started })
    }

    /// Whether it was still there. Signal 0 only asks.
    pub fn signal(&self, signal: i32) -> bool {
        started(self.pid) == Some(self.started) && unsafe { libc::kill(self.pid, signal) } == 0
    }
}

/// There is no such thing here. An agent ends by itself when nobody holds the other end of its pipes any more.
pub fn end_with_parent() -> io::Result<()> {
    Ok(())
}

/// Both sides of a new pseudo terminal. No other child of the daemon inherits them.
pub fn terminal() -> io::Result<(OwnedFd, OwnedFd)> {
    let pty = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
    fcntl_setfd(&pty, FdFlags::CLOEXEC)?;
    grantpt(&pty)?;
    unlockpt(&pty)?;
    let name = ptsname(&pty, vec![])?;
    let inside = File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(OsStr::from_bytes(name.as_bytes()))?;
    Ok((pty, inside.into()))
}

/// The process that the terminal belongs to.
pub fn shell_of(pty: impl AsFd) -> Option<Pid> {
    let name = ptsname(pty, vec![]).ok()?;
    let device = fs::metadata(OsStr::from_bytes(name.as_bytes())).ok()?;
    Pid::from_raw(session_on(device.rdev() as u32)?)
}

/// The programs in front, as one group. After the shell there is none.
pub fn front_of(pty: impl AsFd) -> Option<Pid> {
    let front = unsafe { libc::tcgetpgrp(pty.as_fd().as_raw_fd()) };
    (front > 0).then(|| Pid::from_raw(front))?
}

pub fn mounts() -> Vec<Mount> {
    let ask = |to: *mut libc::statfs, size: usize| unsafe {
        // What the system knows already. To ask a server could take for ever.
        libc::getfsstat(to, size as i32, libc::MNT_NOWAIT)
    };
    let count = usize::try_from(ask(null_mut(), 0)).unwrap_or(0) + 8;
    let mut all = Vec::<libc::statfs>::with_capacity(count);
    let got = ask(all.as_mut_ptr(), count * size_of::<libc::statfs>());
    unsafe { all.set_len(usize::try_from(got).unwrap_or(0)) };
    let mount = |one: &libc::statfs| {
        let path = unsafe { CStr::from_ptr(one.f_mntonname.as_ptr()) };
        Mount {
            path: OsStr::from_bytes(path.to_bytes()).into(),
            far: one.f_flags & libc::MNT_LOCAL as u32 == 0,
        }
    };
    all.iter().map(mount).collect()
}

/// Can be read from when an interface got an address or lost one, and for other news of the network too.
pub fn address_news() -> io::Result<OwnedFd> {
    let fd = unsafe { libc::socket(libc::PF_ROUTE, libc::SOCK_RAW, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    fcntl_setfd(&fd, FdFlags::CLOEXEC)?;
    fcntl_setfl(&fd, fcntl_getfl(&fd)? | rustix::fs::OFlags::NONBLOCK)?;
    Ok(fd)
}

/// The level and the name of the option that keeps a socket for this address on one interface.
pub fn one_interface(ip: IpAddr) -> (i32, i32) {
    match ip {
        IpAddr::V4(_) => (libc::IPPROTO_IP, libc::IP_BOUND_IF),
        IpAddr::V6(_) => (libc::IPPROTO_IPV6, libc::IPV6_BOUND_IF),
    }
}

/// The option that says after how many seconds without a word a connection is asked whether it is still there.
pub const TCP_IDLE: i32 = libc::TCP_KEEPALIVE;

/// The option that ends a connection whose other side does not acknowledge what was sent to it, and its value.
pub fn unanswered(after: Duration) -> (i32, i32) {
    /// From `netinet/tcp.h`. The `libc` crate does not have it.
    const TCP_RXT_CONNDROPTIME: i32 = 0x80;
    (TCP_RXT_CONNDROPTIME, after.as_secs() as i32)
}

/// The most bytes that the path of a socket can have.
pub const SOCKET_PATH: usize = 103;

/// Where Tailscale answers questions, if it is the one without a window.
pub const TAILSCALE: &str = "/var/run/tailscaled.socket";

/// Tells when a file changes.
pub struct Watch {
    events: AsyncFd<OwnedFd>,
    /// The file, or its folder as long as there is no file. The queue forgets it once it is closed.
    on: Option<File>,
    /// Whether everybody who changes the file does that on this machine.
    pub sees_all: bool,
}

impl Watch {
    pub fn new() -> io::Result<Self> {
        let events = kqueue()?;
        fcntl_setfd(&events, FdFlags::CLOEXEC)?;
        Ok(Self {
            // A queue can be read from and not written to.
            // SAFETY: it owns the descriptor, which stays open and the same until it is dropped.
            events: unsafe { AsyncFd::register_with_interest(events, Interest::READABLE) }?,
            on: None,
            sees_all: false,
        })
    }

    pub fn is_on(&self) -> bool {
        self.on.is_some()
    }

    /// Another file can have taken its place.
    pub fn set(&mut self, path: &Path) {
        let events = self.events.get_ref();
        let watch = |path: &Path, flags| {
            let open = libc::O_EVTONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
            let file = File::options().read(true).custom_flags(open).open(path);
            let file = file.ok()?;
            let changes = EventFilter::Vnode {
                vnode: file.as_raw_fd(),
                flags,
            };
            let flags = EventFlags::ADD | EventFlags::CLEAR;
            add(events, Event::new(changes, flags, null_mut())).ok()?;
            Some(file)
        };
        let file = || {
            use VnodeEvents as On;
            let file = On::WRITE | On::EXTEND | On::ATTRIBUTES | On::RENAME | On::DELETE;
            watch(path, file)
        };
        let folder = || watch(path.parent()?, VnodeEvents::WRITE);
        // It can come between the two.
        let on = file().or_else(|| {
            let folder = folder();
            file().or(folder)
        });
        let place = on.as_ref().and_then(|on| fstatfs(on).ok());
        self.sees_all = place.is_some_and(|found| found.f_flags & libc::MNT_LOCAL as u32 != 0);
        self.on = on;
    }

    pub async fn news(&self) {
        let Ok(mut ready) = self.events.readable().await else {
            return std::future::pending().await;
        };
        let mut events = Vec::with_capacity(8);
        let mut more = || {
            events.clear();
            let to = rustix::buffer::spare_capacity(&mut events);
            unsafe { kevent(self.events.get_ref(), &[], to, Some(Duration::ZERO)) }
        };
        while more().is_ok_and(|n| n > 0) {}
        ready.clear_ready();
    }
}
