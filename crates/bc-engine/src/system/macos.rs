use crate::Env;
use libc::{c_int, c_void, pid_t};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// From `sys/proc_info.h`, where the `libc` crate has gaps.
const PROX_FDTYPE_VNODE: u32 = 1;
const PROC_PIDFDVNODEPATHINFO: c_int = 2;

#[repr(C)]
struct VnodeFdInfoWithPath {
    /// `proc_fileinfo`.
    flags: u32,
    _file: [u32; 5],
    vnode: libc::vnode_info_path,
}

/// `T` is what the kernel fills in for `flavor`, and only holds numbers.
unsafe fn info<T>(pid: i32, flavor: c_int) -> Option<T> {
    let mut info = std::mem::MaybeUninit::<T>::zeroed();
    let size = size_of::<T>() as c_int;
    let got = unsafe { libc::proc_pidinfo(pid, flavor, 0, info.as_mut_ptr().cast(), size) };
    (got == size).then(|| unsafe { info.assume_init() })
}

fn path(of: &libc::vnode_info_path) -> Option<PathBuf> {
    let bytes = of.vip_path.as_flattened().iter().map(|c| *c as u8);
    let bytes: Vec<_> = bytes.take_while(|byte| *byte != 0).collect();
    (!bytes.is_empty()).then(|| OsString::from_vec(bytes).into())
}

fn sysctl(name: &mut [c_int], to: &mut [u8]) -> Option<usize> {
    let mut size = to.len();
    let done = unsafe {
        libc::sysctl(
            name.as_mut_ptr(),
            name.len() as u32,
            to.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (done == 0).then_some(size)
}

/// Its words, and then its variables, each with a zero at the end. In front the number of the words. The kernel gives
/// the variables of a program of Apple to nobody.
fn began_with(pid: i32) -> Option<(usize, Vec<u8>)> {
    let mut most = [0; size_of::<c_int>()];
    sysctl(&mut [libc::CTL_KERN, libc::KERN_ARGMAX], &mut most)?;
    let mut all = vec![0; usize::try_from(c_int::from_ne_bytes(most)).ok()?];
    let name = &mut [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let size = sysctl(name, &mut all)?;
    all.truncate(size);
    let (count, rest) = all.split_first_chunk()?;
    let count = usize::try_from(c_int::from_ne_bytes(*count)).ok()?;
    // The path of the program comes first, with as many zeros behind it as make the next word lie well.
    let end = rest.iter().position(|byte| *byte == 0)?;
    let next = rest[end..].iter().position(|byte| *byte != 0)?;
    Some((count, rest[end + next..].to_vec()))
}

/// What it was started with. `None` once it is over.
pub fn words(pid: i32) -> Option<Vec<String>> {
    let (count, all) = began_with(pid)?;
    let words = all.split(|byte| *byte == 0).take(count);
    let words: Vec<_> = words
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect();
    words
        .first()
        .is_some_and(|word| !word.is_empty())
        .then_some(words)
}

pub fn vars(pid: i32) -> Env {
    let Some((count, all)) = began_with(pid) else {
        return Env::default();
    };
    let vars = all.split(|byte| *byte == 0).skip(count);
    // What comes after an empty one is for the program's loader.
    let vars = vars.take_while(|set| !set.is_empty()).filter_map(|set| {
        let at = set.iter().position(|byte| *byte == b'=')?;
        let text = |bytes: &[u8]| OsString::from_vec(bytes.to_vec());
        Some((text(&set[..at]), text(&set[at + 1..])))
    });
    vars.collect()
}

pub fn cwd(pid: i32) -> Option<PathBuf> {
    let info: libc::proc_vnodepathinfo = unsafe { info(pid, libc::PROC_PIDVNODEPATHINFO) }?;
    path(&info.pvi_cdir)
}

fn file(pid: i32, fd: i32) -> Option<VnodeFdInfoWithPath> {
    let mut info = std::mem::MaybeUninit::<VnodeFdInfoWithPath>::zeroed();
    let size = size_of::<VnodeFdInfoWithPath>() as c_int;
    let to = info.as_mut_ptr().cast();
    let got = unsafe { libc::proc_pidfdinfo(pid, fd, PROC_PIDFDVNODEPATHINFO, to, size) };
    if got != size {
        return None;
    }
    Some(unsafe { info.assume_init() })
}

fn descriptors(pid: i32) -> impl Iterator<Item = VnodeFdInfoWithPath> {
    let list = |to: *mut c_void, size: usize| unsafe {
        libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, to, size as c_int)
    };
    let one = size_of::<libc::proc_fdinfo>();
    let size = usize::try_from(list(std::ptr::null_mut(), 0)).unwrap_or(0);
    // It can open more until the next line.
    let mut all = Vec::<libc::proc_fdinfo>::with_capacity(size / one + 32);
    let got = list(all.as_mut_ptr().cast(), all.capacity() * one);
    unsafe { all.set_len(usize::try_from(got).unwrap_or(0) / one) };
    all.into_iter()
        .filter(|open| open.proc_fdtype == PROX_FDTYPE_VNODE)
        .filter_map(move |open| file(pid, open.proc_fd))
}

/// What it has open that has a path, in any order.
pub fn files(pid: i32) -> Vec<PathBuf> {
    descriptors(pid)
        .filter_map(|info| path(&info.vnode))
        .collect()
}

pub fn writers(pid: i32, wanted: impl Fn(&Path) -> bool) -> Vec<(PathBuf, (u64, u64))> {
    const FWRITE: u32 = 2;
    descriptors(pid)
        .filter(|info| info.flags & FWRITE != 0)
        .filter_map(|info| {
            let path = path(&info.vnode)?;
            let stat = info.vnode.vip_vi.vi_stat;
            wanted(&path).then_some((path, (u64::from(stat.vst_dev), stat.vst_ino)))
        })
        .collect()
}

/// Where to look at the terminal that it has open as `fd`. To look at any other file can take forever, for example over
/// a network.
pub fn terminal(pid: i32, fd: i32) -> Option<PathBuf> {
    path(&file(pid, fd)?.vnode).filter(|path| {
        path.to_str()
            .is_some_and(|path| path.starts_with("/dev/ttys"))
    })
}

/// `list` writes numbers of processes, as many as it can, and says how many those are.
fn pids(list: impl Fn(*mut c_void, c_int) -> c_int) -> Vec<i32> {
    let mut all = Vec::<pid_t>::with_capacity(256);
    loop {
        let size = (all.capacity() * size_of::<pid_t>()) as c_int;
        let got = usize::try_from(list(all.as_mut_ptr().cast(), size)).unwrap_or(0);
        if got < all.capacity() {
            unsafe { all.set_len(got) };
            return all;
        }
        all.reserve(all.capacity() * 2);
    }
}

pub fn all() -> Vec<i32> {
    pids(|to, size| unsafe { libc::proc_listallpids(to, size) })
}

pub fn children(pid: i32) -> Vec<i32> {
    pids(|to, size| unsafe { libc::proc_listchildpids(pid, to, size) })
}

/// As `now` says it. A later program with the same number has another one. `None` once it is over.
pub fn started(pid: i32) -> Option<u64> {
    let info: libc::proc_bsdinfo = unsafe { info(pid, libc::PROC_PIDTBSDINFO) }?;
    // Only its parent has not asked how it ended.
    (info.pbi_status != libc::SZOMB)
        .then_some(info.pbi_start_tvsec * second() + info.pbi_start_tvusec)
}

/// How much `now` grows in a second.
pub fn second() -> u64 {
    1_000_000
}

pub fn at(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()?
        .as_micros()
        .try_into()
        .ok()
}

pub fn now() -> u64 {
    at(SystemTime::now()).unwrap_or(0)
}

/// The process that leads the session of the terminal with this device number.
pub fn session_on(device: u32) -> Option<i32> {
    /// From `sys/proc_info.h`.
    const PROC_TTY_ONLY: u32 = 3;
    let size = size_of::<pid_t>() as c_int;
    let all =
        pids(|to, room| unsafe { libc::proc_listpids(PROC_TTY_ONLY, device, to, room) / size });
    all.into_iter()
        .find(|pid| unsafe { libc::getsid(*pid) } == *pid)
}
