use super::Mount;
use rustix::fs::{self, MemfdFlags, inotify, memfd_create};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use rustix::pty::{OpenptFlags, ioctl_tiocgptpeer, openpt, unlockpt};
use rustix::termios::{tcgetpgrp, tcgetsid};
use std::fs::File;
use std::io;
use std::net::IpAddr;
use std::os::fd::{AsFd, AsRawFd, FromRawFd as _, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

/// A file that is gone with the last one who has it open.
pub fn nameless(name: &str) -> io::Result<File> {
    Ok(memfd_create(name, MemfdFlags::CLOEXEC)?.into())
}

/// The program of this process, for when another one lies in its place. The file can be gone, but not what the kernel runs.
pub fn own_program(_dir: &Path) -> PathBuf {
    "/proc/self/exe".into()
}

/// Can be read from once the process is over.
pub fn end_of(pid: i32) -> io::Result<OwnedFd> {
    let pid = Pid::from_raw(pid).ok_or(io::ErrorKind::InvalidInput)?;
    Ok(pidfd_open(pid, PidfdFlags::empty())?)
}

/// A process that is no child of ours. A later one with the same number is another one.
pub struct Other(OwnedFd);

impl Other {
    pub fn find(pid: i32) -> Option<Self> {
        end_of(pid).ok().map(Self)
    }

    /// Whether it was still there. Signal 0 only asks.
    pub fn signal(&self, signal: i32) -> bool {
        let (fd, info) = (self.0.as_raw_fd(), std::ptr::null::<libc::siginfo_t>());
        unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd, signal, info, 0) == 0 }
    }
}

/// For a child, before it becomes another program: it ends when the thread that started it does.
pub fn end_with_parent() -> io::Result<()> {
    let signal = libc::SIGTERM as libc::c_ulong;
    match unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, signal, 0, 0, 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Both sides of a new pseudo terminal. No other child of the daemon inherits them.
pub fn terminal() -> io::Result<(OwnedFd, OwnedFd)> {
    let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
    let pty = openpt(flags)?;
    unlockpt(&pty)?;
    let inside = ioctl_tiocgptpeer(&pty, flags)?;
    Ok((pty, inside))
}

/// The process that the terminal belongs to.
pub fn shell_of(pty: impl AsFd) -> Option<Pid> {
    tcgetsid(pty).ok()
}

/// The programs in front, as one group.
pub fn front_of(pty: impl AsFd) -> Option<Pid> {
    tcgetpgrp(pty).ok()
}

pub fn mounts() -> Vec<Mount> {
    let all = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    all.lines().filter_map(mount).collect()
}

fn mount(line: &str) -> Option<Mount> {
    let (place, source) = line.split_once(" - ")?;
    let kind = source.split(' ').next()?;
    let far = ["nfs", "cifs", "smb", "fuse.", "9p", "ceph", "afs", "autofs"];
    // The kernel writes a space in a name as its number.
    let path = place.split(' ').nth(4)?.replace("\\040", " ");
    Some(Mount {
        path: path.into(),
        far: far.iter().any(|far| kind.starts_with(far)),
    })
}

/// Can be read from when an interface got an address or lost one.
pub fn address_news() -> io::Result<OwnedFd> {
    let kind = libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
    let fd = unsafe { libc::socket(libc::AF_NETLINK, kind, libc::NETLINK_ROUTE) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut to: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    to.nl_family = libc::AF_NETLINK as u16;
    to.nl_groups = (libc::RTMGRP_IPV4_IFADDR | libc::RTMGRP_IPV6_IFADDR) as u32;
    let size = size_of_val(&to) as libc::socklen_t;
    if unsafe { libc::bind(fd.as_raw_fd(), (&raw const to).cast(), size) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(fd)
}

/// The level and the name of the option that keeps a socket for this address on one interface.
pub fn one_interface(_ip: IpAddr) -> (i32, i32) {
    (libc::SOL_SOCKET, libc::SO_BINDTOIFINDEX)
}

/// The option that says after how many seconds without a word a connection is asked whether it is still there.
pub const TCP_IDLE: i32 = libc::TCP_KEEPIDLE;

/// The option that ends a connection whose other side does not acknowledge what was sent to it, and its value.
pub fn unanswered(after: Duration) -> (i32, i32) {
    (libc::TCP_USER_TIMEOUT, after.as_millis() as i32)
}

/// The most bytes that the path of a socket can have.
pub const SOCKET_PATH: usize = 107;

/// Where Tailscale answers questions.
pub const TAILSCALE: &str = "/run/tailscale/tailscaled.sock";

/// Tells when a file changes.
pub struct Watch {
    events: AsyncFd<OwnedFd>,
    /// The file, or its folder as long as there is no file.
    on: Option<i32>,
    /// Whether everybody who changes the file does that on this machine.
    pub sees_all: bool,
}

impl Watch {
    pub fn new() -> io::Result<Self> {
        use inotify::CreateFlags;
        let events = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
        Ok(Self {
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
        use inotify::WatchFlags as On;
        let events = self.events.get_ref();
        let file = On::MODIFY | On::ATTRIB | On::MOVE_SELF | On::DELETE_SELF | On::DONT_FOLLOW;
        let file = || inotify::add_watch(events, path, file).ok();
        let folder = || {
            let folder = path.parent()?;
            inotify::add_watch(events, folder, On::CREATE | On::MOVED_TO | On::ONLYDIR).ok()
        };
        // It can come between the two.
        let on = file().or_else(|| {
            let folder = folder();
            file().or(folder)
        });
        if let Some(old) = self.on.filter(|old| Some(*old) != on) {
            let _ = inotify::remove_watch(events, old);
        }
        self.on = on;
        let place = [Some(path), path.parent()].into_iter().flatten();
        let place = place.filter_map(|path| fs::statfs(path).ok()).next();
        self.sees_all = place.is_some_and(|found| sees_all(found.f_type as u32));
    }

    pub async fn news(&self) {
        let Ok(mut ready) = self.events.readable().await else {
            return std::future::pending().await;
        };
        let mut events = [0; 4096];
        while rustix::io::read(self.events.get_ref(), &mut events).is_ok_and(|n| n > 0) {}
        ready.clear_ready();
    }
}

/// Where Chrome keeps its data unless told otherwise.
pub fn chrome() -> Option<PathBuf> {
    let set = |name| {
        std::env::var_os(name)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    let config = set("XDG_CONFIG_HOME").or_else(|| Some(set("HOME")?.join(".config")))?;
    Some(config.join("google-chrome"))
}

/// Of these file systems another machine can hold the files, and says nothing: NFS, SMB, CIFS, SMB 2, FUSE, 9P, Ceph, AFS.
fn sees_all(kind: u32) -> bool {
    !matches!(
        kind,
        0x6969
            | 0x517B
            | 0xFF53_4D42
            | 0xFE53_4D42
            | 0x6573_5546
            | 0x0102_1997
            | 0x00C3_6400
            | 0x5346_414F
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_another_machine_can_hold_is_known() {
        let (ext4, tmpfs, btrfs, xfs, overlay) =
            (0xEF53, 0x0102_1994, 0x9123_683E, 0x5846_5342, 0x794C_7630);
        assert!([ext4, tmpfs, btrfs, xfs, overlay].into_iter().all(sees_all));
        let (nfs, cifs, fuse, nine_p) = (0x6969, 0xFF53_4D42, 0x6573_5546, 0x0102_1997);
        assert!(![nfs, cifs, fuse, nine_p].into_iter().any(sees_all));
    }
}
