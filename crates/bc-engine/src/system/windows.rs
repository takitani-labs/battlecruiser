use crate::Env;
use std::ffi::{OsStr, OsString, c_void};
use std::fs::{File, Metadata};
use std::io;
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
use windows_sys::Win32::Foundation::{
    FILETIME, INVALID_HANDLE_VALUE, LocalFree, STILL_ACTIVE, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_BASIC_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};
use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

/// Paths as the bytes that git and the agents write, which are UTF-8.
pub trait OsStrExt {
    fn from_bytes(bytes: &[u8]) -> &Self;
    fn as_bytes(&self) -> &[u8];
}

impl OsStrExt for OsStr {
    /// What is no text is the name of no file.
    fn from_bytes(bytes: &[u8]) -> &Self {
        Self::new(std::str::from_utf8(bytes).unwrap_or("\u{fffd}"))
    }

    fn as_bytes(&self) -> &[u8] {
        self.as_encoded_bytes()
    }
}

pub trait OsStringExt {
    fn from_vec(bytes: Vec<u8>) -> Self;
    fn into_vec(self) -> Vec<u8>;
}

impl OsStringExt for OsString {
    fn from_vec(bytes: Vec<u8>) -> Self {
        String::from_utf8_lossy(&bytes).into_owned().into()
    }

    fn into_vec(self) -> Vec<u8> {
        self.into_encoded_bytes()
    }
}

/// People have no numbers here.
pub fn uid() -> u32 {
    0
}

pub fn is_program(file: &Metadata) -> bool {
    file.is_file()
}

/// Without links and dots.
pub fn real(path: &Path) -> io::Result<PathBuf> {
    let path = path.canonicalize()?;
    // Few programs take the form that the system returns.
    let plain = path.to_str().and_then(|path| {
        let path = path.strip_prefix(r"\\?\")?;
        Some(match path.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}").into(),
            None => path.into(),
        })
    });
    Ok(plain.unwrap_or(path))
}

/// A path as the windows know it: with the same separator as on every other system, which git writes too.
pub fn text(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The path that a window means.
pub fn native(path: &str) -> PathBuf {
    path.replace('/', r"\").into()
}

/// The names that a program can have in a folder.
pub fn names(program: &str) -> Vec<String> {
    if Path::new(program).extension().is_some() {
        return vec![program.into()];
    }
    ["exe", "cmd", "bat"]
        .map(|end| format!("{program}.{end}"))
        .into()
}

/// The same for two links to one file.
pub fn identity(path: &Path, _: &Metadata) -> Option<(u64, u64)> {
    let file = File::open(path).ok()?;
    let mut found: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut found) } == 0 {
        return None;
    }
    let number = u64::from(found.nFileIndexHigh) << 32 | u64::from(found.nFileIndexLow);
    Some((found.dwVolumeSerialNumber.into(), number))
}

fn open(pid: i32, access: u32) -> Option<OwnedHandle> {
    let handle = unsafe { OpenProcess(access, 0, u32::try_from(pid).ok()?) };
    (!handle.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// What another process was started with, out of its memory. There is no other way to learn all of it.
struct Began {
    process: OwnedHandle,
    at: usize,
}

impl Began {
    // These have been the same in every version of Windows with 64 bits.
    const PARAMETERS: usize = 0x20;
    const FOLDER: usize = 0x38;
    const LINE: usize = 0x70;
    const VARS: usize = 0x80;
    const VARS_SIZE: usize = 0x3f0;

    fn of(pid: i32) -> Option<Self> {
        let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ)?;
        let mut basic: PROCESS_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let asked = unsafe {
            NtQueryInformationProcess(
                process.as_raw_handle(),
                ProcessBasicInformation,
                (&raw mut basic).cast(),
                size_of_val(&basic) as u32,
                null_mut(),
            )
        };
        if asked != 0 || basic.PebBaseAddress.is_null() {
            return None;
        }
        let mut this = Self {
            process,
            at: basic.PebBaseAddress as usize,
        };
        this.at = this.read::<usize>(Self::PARAMETERS)?;
        (this.at != 0).then_some(this)
    }

    fn copy(&self, from: usize, to: *mut c_void, size: usize) -> bool {
        let process = self.process.as_raw_handle();
        let mut got = 0;
        let read = unsafe { ReadProcessMemory(process, from as _, to, size, &mut got) };
        read != 0 && got == size
    }

    fn read<T: Copy>(&self, offset: usize) -> Option<T> {
        let mut value = std::mem::MaybeUninit::<T>::uninit();
        let read = self.copy(self.at + offset, value.as_mut_ptr().cast(), size_of::<T>());
        read.then(|| unsafe { value.assume_init() })
    }

    fn wide(&self, from: usize, bytes: usize) -> Option<Vec<u16>> {
        /// No program can be started with more.
        const MOST: usize = 4 * 1024 * 1024;
        let mut text = vec![0u16; bytes.min(MOST) / 2];
        let read = self.copy(from, text.as_mut_ptr().cast(), text.len() * 2);
        read.then_some(text)
    }

    fn text(&self, offset: usize) -> Option<Vec<u16>> {
        let text: UNICODE_STRING = self.read(offset)?;
        self.wide(text.Buffer as usize, text.Length.into())
    }
}

/// What it was started with. `None` once it is over.
pub fn words(pid: i32) -> Option<Vec<String>> {
    started(pid)?;
    let mut line = Began::of(pid)?.text(Began::LINE)?;
    line.push(0);
    let mut count = 0;
    let first = unsafe { CommandLineToArgvW(line.as_ptr(), &mut count) };
    if first.is_null() {
        return None;
    }
    let words = (0..count as usize).map(|at| unsafe {
        let word = *first.add(at);
        let length = (0..).take_while(|n| *word.add(*n) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(word, length))
    });
    let words: Vec<_> = words.collect();
    unsafe { LocalFree(first.cast()) };
    words
        .first()
        .is_some_and(|w| !w.is_empty())
        .then_some(words)
}

pub fn vars(pid: i32) -> Env {
    let vars = || {
        let began = Began::of(pid)?;
        let size = began.read::<usize>(Began::VARS_SIZE)?;
        began.wide(began.read(Began::VARS)?, size)
    };
    let all = vars().unwrap_or_default();
    let all = all.split(|unit| *unit == 0).filter_map(|set| {
        // Some that the system keeps for itself begin with this character.
        let at = set
            .iter()
            .skip(1)
            .position(|unit| *unit == u16::from(b'='))?
            + 1;
        Some((
            OsString::from_wide(&set[..at]),
            OsString::from_wide(&set[at + 1..]),
        ))
    });
    all.collect()
}

pub fn cwd(pid: i32) -> Option<PathBuf> {
    let folder = OsString::from_wide(&Began::of(pid)?.text(Began::FOLDER)?);
    // It ends with a separator, which only the root of a disk keeps.
    Some(PathBuf::from(folder).components().collect())
}

/// The system tells nobody what another process has open.
pub fn files(_: i32) -> Vec<PathBuf> {
    vec![]
}

pub fn writers(_: i32, _: impl Fn(&Path) -> bool) -> Vec<(PathBuf, (u64, u64))> {
    vec![]
}

fn snapshot(mut each: impl FnMut(i32, i32)) {
    let all = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if all == INVALID_HANDLE_VALUE {
        return;
    }
    let all = unsafe { OwnedHandle::from_raw_handle(all) };
    let mut one: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    one.dwSize = size_of_val(&one) as u32;
    let mut more = unsafe { Process32FirstW(all.as_raw_handle(), &mut one) };
    while more != 0 {
        each(one.th32ProcessID as i32, one.th32ParentProcessID as i32);
        more = unsafe { Process32NextW(all.as_raw_handle(), &mut one) };
    }
}

pub fn all() -> Vec<i32> {
    let mut all = vec![];
    snapshot(|pid, _| all.push(pid));
    all
}

pub fn children(pid: i32) -> Vec<i32> {
    let Some(began) = began(pid) else {
        return vec![];
    };
    let mut all = vec![];
    snapshot(|child, parent| {
        if parent == pid && child != pid {
            all.push(child);
        }
    });
    // Its number can have been the one of another program, whose children stay.
    all.retain(|child| self::began(*child).is_some_and(|child| child >= began));
    all
}

fn began(pid: i32) -> Option<u64> {
    times(&open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?)
}

fn times(process: &OwnedHandle) -> Option<u64> {
    let mut times = [FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    }; 4];
    let [began, ended, kernel, user] = &mut times;
    let asked = unsafe { GetProcessTimes(process.as_raw_handle(), began, ended, kernel, user) };
    (asked != 0).then(|| ticks(times[0]))
}

fn ticks(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

/// As `now` says it. A later program with the same number has another one. `None` once it is over.
pub fn started(pid: i32) -> Option<u64> {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut code = 0;
    let asked = unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) };
    // Somebody can still hold on to one that is over.
    if asked == 0 || code != STILL_ACTIVE as u32 {
        return None;
    }
    times(&process)
}

/// How much `now` grows in a second.
pub fn second() -> u64 {
    10_000_000
}

/// A time as `now` says it.
pub fn at(time: SystemTime) -> Option<u64> {
    /// The system counts from the year 1601.
    const EPOCH: u64 = 11_644_473_600;
    let since = time.duration_since(UNIX_EPOCH).ok()?;
    Some((since.as_secs() + EPOCH) * second() + u64::from(since.subsec_nanos()) / 100)
}

pub fn now() -> u64 {
    let mut now = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    unsafe { GetSystemTimePreciseAsFileTime(&mut now) };
    ticks(now)
}

/// A line for PowerShell that signs in to an account: `var` set to its home, or to nothing for the usual one, then
/// `command`.
pub fn sign_in(var: &str, home: Option<&Path>, _person: Option<&Path>, command: &str) -> String {
    let home = home.map_or_else(
        || "$null".into(),
        |home| {
            format!(
                "'{}'",
                native(&text(home)).to_string_lossy().replace('\'', "''")
            )
        },
    );
    format!("$env:{var}={home}; {command}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_command_can_be_pasted_into_powershell() {
        let command =
            |home: Option<&str>| sign_in("A_HOME", home.map(Path::new), None, "agent login");
        assert_eq!(command(None), "$env:A_HOME=$null; agent login");
        assert_eq!(
            command(Some("C:/Users/O'Neil/a b")),
            r"$env:A_HOME='C:\Users\O''Neil\a b'; agent login"
        );
    }
}
