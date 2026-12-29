use super::{Mount, keep_end};
use bc_engine::system::started;
use serde::{Deserialize, Serialize};
use socket2::{Domain, SockAddr, Socket, Type};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsHandle as _, AsRawHandle, FromRawHandle as _, OwnedHandle};
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child as Plain, Command as Program, ExitStatus};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::thread;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
pub use tokio::net::tcp::OwnedWriteHalf;
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::signal::windows::{ctrl_c, ctrl_logoff, ctrl_shutdown};
use tokio::sync::mpsc;
use windows_sys::Win32::Foundation::{HANDLE, NTSTATUS};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED, INFINITE, OpenProcess,
    PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;

/// What asks a process to end. Here nothing asks: it is over at once.
pub const TERM: i32 = 15;

pub type Open = OwnedHandle;

/// No program becomes another one here, and what a terminal holds can't go to another process.
pub const HANDS_OVER: bool = false;

/// Nothing goes along, so there is never one.
#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct Fd(());

impl Fd {
    /// Nobody asks for this where nothing `HANDS_OVER`.
    pub fn leave(_: impl Sized) -> Self {
        unreachable!("nothing is handed over")
    }

    pub fn take(self) -> Open {
        unreachable!("nothing was handed over")
    }

    pub fn file(_: i32) -> io::Result<File> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn keep(_: impl Iterator<Item = Self>) -> io::Result<()> {
        Ok(())
    }

    pub fn exec(_: &Path, _: File, _: impl Iterator<Item = Self>) -> io::Error {
        io::ErrorKind::Unsupported.into()
    }
}

pub fn stdin() -> io::Result<File> {
    Ok(io::stdin().as_handle().try_clone_to_owned()?.into())
}

/// The folder of the person lets nobody else in, and what is made in there neither.
pub trait DirBuilderExt {
    fn mode(&mut self, _: u32) -> &mut Self;
}

impl DirBuilderExt for fs::DirBuilder {
    fn mode(&mut self, _: u32) -> &mut Self {
        self
    }
}

pub trait OpenOptionsExt {
    fn mode(&mut self, _: u32) -> &mut Self;
}

impl OpenOptionsExt for fs::OpenOptions {
    fn mode(&mut self, _: u32) -> &mut Self {
        self
    }
}

pub fn set_mode(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

/// The file system does it by itself.
pub fn sync_folder(_: &Path) -> io::Result<()> {
    Ok(())
}

/// A link is not followed unless this `follows`.
pub fn open_plain(path: &Path, follows: bool) -> io::Result<File> {
    let flags = if follows {
        0
    } else {
        FILE_FLAG_OPEN_REPARSE_POINT
    };
    File::options().read(true).custom_flags(flags).open(path)
}

/// As the system wants its texts.
pub fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// How many bytes fit beside this file.
pub fn free(file: &Path) -> Option<u64> {
    let folder = wide(file.parent()?);
    let mut free = 0;
    let asked = unsafe { GetDiskFreeSpaceExW(folder.as_ptr(), &mut free, null_mut(), null_mut()) };
    (asked != 0).then_some(free)
}

pub fn mounts() -> Vec<Mount> {
    let drives = unsafe { GetLogicalDrives() };
    let there = (0..26u8).filter(|drive| drives & 1 << drive != 0);
    let mounts = there.map(|drive| {
        let path = format!("{}:\\", char::from(b'A' + drive));
        let kind = unsafe { GetDriveTypeW(wide(&path).as_ptr()) };
        Mount {
            path: path.into(),
            far: kind == DRIVE_REMOTE,
        }
    });
    mounts.collect()
}

/// Where Chrome keeps its data unless told otherwise.
pub fn chrome() -> Option<PathBuf> {
    let data = std::env::var_os("LOCALAPPDATA").filter(|s| !s.is_empty())?;
    Some(Path::new(&data).join(r"Google\Chrome\User Data"))
}

/// The most bytes that the path of a socket can have.
pub const SOCKET_PATH: usize = 107;

/// A file that is gone with the last one who has it open.
pub fn nameless(_name: &str) -> io::Result<File> {
    tempfile::tempfile()
}

/// The program of this process.
pub fn own_program(_dir: &Path) -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

pub fn hear_signals() -> io::Result<()> {
    Ok(())
}

/// Over when the system or a person asks the daemon to end.
pub fn asked_to_end() -> io::Result<impl Future<Output = ()>> {
    let (mut int, mut off, mut out) = (ctrl_c()?, ctrl_shutdown()?, ctrl_logoff()?);
    Ok(async move {
        tokio::select! {
            _ = int.recv() => {},
            _ = off.recv() => {},
            _ = out.recv() => {},
        }
    })
}

/// The system has the sockets of the others, under a type that neither Rust nor Tokio knows. Once connected they work
/// like any other.
pub type Stream = TcpStream;

/// The socket of the daemon. Only the person can open the folder that it is in.
pub struct Listener(mpsc::Receiver<io::Result<Stream>>);

impl Listener {
    pub fn bind(path: &Path) -> io::Result<Self> {
        let socket = Socket::new(Domain::UNIX, Type::STREAM, None)?;
        socket.bind(&SockAddr::unix(path)?)?;
        socket.listen(128)?;
        let (tell, come) = mpsc::channel(16);
        let runtime = tokio::runtime::Handle::current();
        thread::Builder::new()
            .name("socket".into())
            .spawn(move || {
                let _runtime = runtime.enter();
                loop {
                    let stream = socket.accept().and_then(|(stream, _)| {
                        stream.set_nonblocking(true)?;
                        Stream::from_std(stream.into())
                    });
                    if tell.blocking_send(stream).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self(come))
    }

    pub fn take(_: Open) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn copy(&self) -> io::Result<Open> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub async fn accept(&mut self) -> io::Result<Stream> {
        match self.0.recv().await {
            Some(stream) => stream,
            None => std::future::pending().await,
        }
    }
}

/// Processes that belong together, with all that they start.
pub struct Job(OwnedHandle);

impl Job {
    /// One that `ends` them does so as soon as nobody has it open any more, so also with the daemon.
    pub fn new(ends: bool) -> io::Result<Self> {
        let job = unsafe { CreateJobObjectW(null(), null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self(unsafe { OwnedHandle::from_raw_handle(job) });
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        if ends {
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        }
        did(unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        })?;
        Ok(job)
    }

    pub fn raw(&self) -> HANDLE {
        self.0.as_raw_handle()
    }

    /// `process` was started without running yet, so that nothing it starts is missed.
    fn take(&self, process: HANDLE) -> io::Result<()> {
        #[link(name = "ntdll", kind = "raw-dylib")]
        unsafe extern "system" {
            fn NtResumeProcess(process: HANDLE) -> NTSTATUS;
        }
        did(unsafe { AssignProcessToJobObject(self.raw(), process) })?;
        match unsafe { NtResumeProcess(process) } {
            0.. => Ok(()),
            _ => Err(io::Error::other("The program could not be started.")),
        }
    }

    pub fn end(&self) {
        unsafe { TerminateJobObject(self.raw(), 1) };
    }

    /// How many of them run.
    pub fn running(&self) -> u32 {
        let mut all: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
        unsafe {
            QueryInformationJobObject(
                self.raw(),
                JobObjectBasicAccountingInformation,
                (&raw mut all).cast(),
                size_of_val(&all) as u32,
                null_mut(),
            )
        };
        all.ActiveProcesses
    }
}

/// What a call of the system says about itself.
pub fn did(answer: i32) -> io::Result<()> {
    match answer {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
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

    /// Whether it was still there. Signal 0 only asks, and any other one ends it.
    pub fn signal(&self, signal: i32) -> bool {
        let process = unsafe { OpenProcess(PROCESS_TERMINATE, 0, self.pid as u32) };
        if process.is_null() {
            return started(self.pid) == Some(self.started);
        }
        // As long as this is open, no other process gets the number.
        let process = unsafe { OwnedHandle::from_raw_handle(process) };
        let same = started(self.pid) == Some(self.started);
        if same && signal != 0 {
            unsafe { TerminateProcess(process.as_raw_handle(), 1) };
        }
        same
    }
}

/// A child of this process.
pub enum Process {
    Started(Child),
    /// One that was started without the help of Tokio.
    Own(Own),
}

pub struct Own {
    pub pid: u32,
    pub handle: OwnedHandle,
}

impl Own {
    fn over(&self, wait: u32) -> bool {
        unsafe { WaitForSingleObject(self.handle.as_raw_handle(), wait) == 0 }
    }
}

impl Process {
    pub fn take(_: i32) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn leave(self) {}

    /// 0 after its end.
    pub fn id(&self) -> i32 {
        match self {
            Self::Started(child) => child.id().map_or(0, |pid| pid as i32),
            Self::Own(own) => own.pid as i32,
        }
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        let own = match self {
            Self::Started(child) => return child.wait().await,
            Self::Own(own) => own,
        };
        let (pid, handle) = (own.pid, own.handle.try_clone()?);
        let (tell, over) = tokio::sync::oneshot::channel();
        thread::Builder::new().name("waits".into()).spawn(move || {
            Own { pid, handle }.over(INFINITE);
            let _ = tell.send(());
        })?;
        let _ = over.await;
        Ok(ExitStatus::default())
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        match self {
            Self::Started(child) => child.try_wait(),
            Self::Own(own) => Ok(own.over(0).then(ExitStatus::default)),
        }
    }
}

pub fn signal_of(_: ExitStatus) -> Option<i32> {
    None
}

pub fn pipes(_: ChildStdin, _: ChildStdout, _: ChildStderr) -> io::Result<[Open; 3]> {
    Err(io::ErrorKind::Unsupported.into())
}

/// None of them opens the black window of a console.
const QUIET: u32 = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;

/// What it starts belongs to it and not to the daemon.
pub fn apart(command: &mut Command) -> &mut Command {
    command.creation_flags(QUIET)
}

/// Starts an agent, which ends with the daemon.
pub fn spawn(command: &mut Command) -> io::Result<(Child, Tree)> {
    let job = Job::new(true)?;
    let mut child = command.creation_flags(QUIET | CREATE_SUSPENDED).spawn()?;
    let process = child.raw_handle().unwrap_or(null_mut());
    if let Err(error) = job.take(process) {
        let _ = child.start_kill();
        return Err(error);
    }
    Ok((child, Tree(Some(job))))
}

/// An agent and its commands. What is left of them when this drops is killed.
pub struct Tree(Option<Job>);

impl Tree {
    pub fn take(_: i32) -> Self {
        Self(None)
    }

    /// Nobody can ask a program without a window. The end of its input did.
    pub fn end(&self) {
        self.0.iter().for_each(Job::end);
    }

    pub fn end_all(&self) {
        self.end();
    }

    /// The system knows them.
    pub fn find_commands(&mut self) {}
}

pub fn whole(program: &Path) -> Program {
    Program::new(program)
}

/// A program for `follow`.
pub fn start(command: &mut Program) -> io::Result<(Plain, Job)> {
    let job = Job::new(true)?;
    let mut child = command.creation_flags(QUIET | CREATE_SUSPENDED).spawn()?;
    if let Err(error) = job.take(child.as_raw_handle()) {
        let _ = child.kill();
        return Err(error);
    }
    Ok((child, job))
}

enum Heard {
    Out(Vec<u8>),
    Error(Vec<u8>),
    Over,
}

/// Whether it went well, and the end of its errors. `read` gets all else that it prints. `None` when it took too long.
/// Neither it nor its helpers outlive this. They have `grace` to follow it.
pub fn follow(
    (mut child, job): (Plain, Job),
    patience: Duration,
    grace: Duration,
    read: &mut dyn FnMut(&[u8]),
) -> io::Result<Option<(bool, Vec<u8>)>> {
    let (tell, heard) = sync_channel(4);
    let listen = |mut pipe: Box<dyn Read + Send>, as_heard: fn(Vec<u8>) -> Heard| {
        let tell = tell.clone();
        thread::Builder::new().spawn(move || {
            let mut buf = vec![0; 64 * 1024];
            while let Ok(n) = pipe.read(&mut buf)
                && n > 0
                && tell.send(as_heard(buf[..n].to_vec())).is_ok()
            {}
        })
    };
    if let Some(out) = child.stdout.take() {
        listen(Box::new(out), Heard::Out)?;
    }
    if let Some(error) = child.stderr.take() {
        listen(Box::new(error), Heard::Error)?;
    }
    let own = Own {
        pid: child.id(),
        handle: child.as_handle().try_clone_to_owned()?,
    };
    thread::Builder::new().spawn(move || {
        own.over(INFINITE);
        let _ = tell.send(Heard::Over);
    })?;
    let mut said = vec![];
    let mut deadline = Instant::now() + patience;
    let (mut late, mut over) = (false, false);
    loop {
        match heard.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Heard::Out(bytes)) => read(&bytes),
            Ok(Heard::Error(bytes)) => keep_end(&mut said, &bytes),
            Ok(Heard::Over) => {
                over = true;
                // A helper that it left behind can hold the pipes for ever.
                deadline = deadline.min(Instant::now() + grace);
            }
            Err(RecvTimeoutError::Timeout) => {
                late = !over;
                break;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    // Those threads end with the pipes.
    job.end();
    let status = child.wait()?;
    Ok((!late).then_some((status.success(), said)))
}

/// The system can tell of changes in a folder, but not in one file. So whoever follows a file looks again and again.
pub struct Watch {
    pub sees_all: bool,
}

impl Watch {
    pub fn new() -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn is_on(&self) -> bool {
        false
    }

    pub fn set(&mut self, _: &Path) {}

    pub async fn news(&self) {
        std::future::pending().await
    }
}
