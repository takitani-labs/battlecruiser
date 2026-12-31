use super::{GRACE, enter, not_started};
use crate::system::{Job, Open, Own, Process, did, wide};
use bc_engine::Env;
use bc_engine::system::native;
use bc_proto::CallError;
use bc_proto::terminal::Size;
use std::cell::RefCell;
use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;
use tokio::sync::mpsc::{Receiver, Sender, channel};
use tokio::time::{Instant, sleep, timeout};
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
};
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
};

/// A console that shows nothing by itself: it tells us what it would show. It hangs up when the last `Arc` goes.
pub type Pty = Arc<Console>;

pub struct Console {
    /// `None` once it hung up.
    open: Mutex<Option<HPCON>>,
    /// All that runs in it, also what has a window of its own.
    job: Job,
}

/// Our ends of its pipes.
pub struct Inside {
    keys: File,
    shows: File,
}

pub struct Shell {
    pub process: Process,
    pub inside: Option<Inside>,
}

fn coord(size: Size) -> COORD {
    COORD {
        X: size.columns.min(i16::MAX as u16) as i16,
        Y: size.rows.min(i16::MAX as u16) as i16,
    }
}

fn went_well(answer: i32) -> io::Result<()> {
    match answer {
        0.. => Ok(()),
        // The lower half is the number that the other calls have for the same error.
        _ => Err(io::Error::from_raw_os_error(answer & 0xffff)),
    }
}

impl Console {
    fn open(&self) -> std::sync::MutexGuard<'_, Option<HPCON>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells its programs to end. It says the last of what they printed.
    fn hang_up(&self) {
        if let Some(open) = self.open().take() {
            // It can wait until all of that is read.
            let _ = thread::Builder::new().spawn(move || unsafe { ClosePseudoConsole(open) });
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.hang_up();
    }
}

pub fn open(size: Size) -> io::Result<(Pty, Inside)> {
    let job = Job::new(false)?;
    let (typed, keys) = io::pipe()?;
    let (shows, shown) = io::pipe()?;
    let mut open = 0;
    went_well(unsafe {
        CreatePseudoConsole(
            coord(size),
            typed.as_raw_handle(),
            shown.as_raw_handle(),
            0,
            &mut open,
        )
    })?;
    let console = Console {
        open: Mutex::new(Some(open)),
        job,
    };
    let inside = Inside {
        keys: File::from(OwnedHandle::from(keys)),
        shows: File::from(OwnedHandle::from(shows)),
    };
    Ok((Arc::new(console), inside))
}

pub fn pty(_: Open) -> io::Result<Pty> {
    Err(io::ErrorKind::Unsupported.into())
}

pub fn resize(pty: &Pty, size: Size) -> io::Result<()> {
    match *pty.open() {
        Some(open) => went_well(unsafe { ResizePseudoConsole(open, coord(size)) }),
        None => Err(io::ErrorKind::BrokenPipe.into()),
    }
}

/// Each terminal knows its own.
pub fn connected() -> Vec<()> {
    vec![]
}

pub fn is_busy(pty: &Pty, _: &[()]) -> bool {
    has_program(pty)
}

/// Whether something besides the shell runs in it.
pub fn has_program(pty: &Pty) -> bool {
    pty.job.running() > 1
}

/// What is typed into a terminal and what it shows. The pipes of a console can only be waited for, so each has a thread.
pub struct Wire {
    pty: Pty,
    keys: Sender<Vec<u8>>,
    shown: RefCell<Receiver<Vec<u8>>>,
}

impl Wire {
    pub fn new(pty: &Pty, shell: &mut Shell) -> io::Result<Self> {
        let inside = shell.inside.take();
        let Inside {
            mut keys,
            mut shows,
        } = inside.ok_or(io::ErrorKind::BrokenPipe)?;
        let (type_in, mut typed) = channel::<Vec<u8>>(1);
        thread::Builder::new().name("keys".into()).spawn(move || {
            while let Some(bytes) = typed.blocking_recv()
                && keys.write_all(&bytes).is_ok()
            {}
        })?;
        let (show, shown) = channel(4);
        thread::Builder::new().name("shows".into()).spawn(move || {
            let mut buf = vec![0; 32 * 1024];
            // Also when nobody listens any more: the console waits for this before it closes.
            while let Ok(n) = shows.read(&mut buf)
                && n > 0
            {
                let _ = show.blocking_send(buf[..n].to_vec());
            }
        })?;
        Ok(Self {
            pty: pty.clone(),
            keys: type_in,
            shown: shown.into(),
        })
    }

    pub async fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        let room = self.keys.reserve().await;
        room.map_err(|_| io::ErrorKind::BrokenPipe)?
            .send(bytes.to_vec());
        Ok(bytes.len())
    }

    pub async fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let next = std::future::poll_fn(|cx| self.shown.borrow_mut().poll_recv(cx));
        let next = next.await.ok_or(io::ErrorKind::UnexpectedEof)?;
        buf[..next.len()].copy_from_slice(&next);
        Ok(next.len())
    }

    /// What is left to read, now that the shell is over.
    pub async fn rest(&self, buf: &mut [u8]) -> io::Result<usize> {
        self.pty.hang_up();
        timeout(GRACE, self.read(buf)).await?
    }
}

fn program(env: &Env) -> PathBuf {
    let find = |name| bc_engine::find_program(name, "", &[], env).ok();
    let shell = find("pwsh").or_else(|| find("powershell"));
    shell.unwrap_or_else(|| "cmd.exe".into())
}

/// What a process gets beyond the usual.
struct Attributes {
    list: Vec<usize>,
}

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size) };
        let mut this = Self {
            list: vec![0; size.div_ceil(size_of::<usize>())],
        };
        did(unsafe { InitializeProcThreadAttributeList(this.raw(), count, 0, &mut size) })?;
        Ok(this)
    }

    fn raw(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.list.as_mut_ptr().cast()
    }

    /// The value has to live until the process is there.
    fn set(&mut self, name: u32, value: *const std::ffi::c_void) -> io::Result<()> {
        did(unsafe {
            UpdateProcThreadAttribute(
                self.raw(),
                0,
                name as usize,
                value,
                size_of::<usize>(),
                null_mut(),
                null(),
            )
        })
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.raw()) };
    }
}

fn spawn(
    console: &Console,
    program: &Path,
    cwd: &Path,
    env: &Env,
    launch: Option<&bc_engine::Launch>,
) -> io::Result<Own> {
    let open = console.open().ok_or(io::ErrorKind::BrokenPipe)?;
    let job = console.job.raw();
    let mut attributes = Attributes::new(2)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, open as _)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, (&raw const job).cast())?;
    let mut start: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    start.StartupInfo.cb = size_of_val(&start) as u32;
    // Without this it would write to the log of the daemon.
    start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    start.lpAttributeList = attributes.raw();
    let mut line = wide(command_line(program, launch)?);
    let own = [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")];
    let mut block = vec![];
    for (name, value) in env {
        let set = own.iter().any(|(own, _)| name.eq_ignore_ascii_case(own));
        if !set {
            block.extend(wide(name).iter().filter(|unit| **unit != 0));
            block.push(b'='.into());
            block.extend(wide(value));
        }
    }
    for (name, value) in own {
        block.extend(wide(format!("{name}={value}")));
    }
    block.push(0);
    let mut started: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    did(unsafe {
        CreateProcessW(
            null(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            block.as_ptr().cast(),
            wide(cwd).as_ptr(),
            &raw const start.StartupInfo,
            &mut started,
        )
    })?;
    drop(unsafe { OwnedHandle::from_raw_handle(started.hThread) });
    Ok(Own {
        pid: started.dwProcessId,
        handle: unsafe { OwnedHandle::from_raw_handle(started.hProcess) },
    })
}

fn command_line(program: &Path, launch: Option<&bc_engine::Launch>) -> io::Result<String> {
    let Some(launch) = launch else {
        return Ok(format!("\"{}\"", program.display()) + arguments(program));
    };
    if !program
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "An interactive agent requires a native .exe",
        ));
    }
    let mut line = format!("\"{}\"", program.display());
    for arg in &launch.args {
        line.push_str(" \"");
        let mut slashes = 0;
        for ch in arg.to_string_lossy().chars() {
            if ch == '\x00' {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            if ch == '\\' {
                slashes += 1;
                continue;
            }
            // CreateProcess accepts one command line. Double backslashes before each quote.
            let n = if ch == '"' { 2 * slashes + 1 } else { slashes };
            line.extend(std::iter::repeat_n('\\', n));
            slashes = 0;
            line.push(ch);
        }
        line.extend(std::iter::repeat_n('\\', 2 * slashes));
        line.push('"');
    }
    Ok(line)
}

fn arguments(program: &Path) -> &'static str {
    match program.file_stem() {
        Some(name) if name != "cmd" => " -NoLogo",
        _ => "",
    }
}

impl Shell {
    pub fn take(_: i32, _: Open) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub async fn start(
        env: &Env,
        cwd: &Path,
        pty: &Pty,
        inside: Inside,
        _: &Mutex<Option<Instant>>,
        launch: Option<&bc_engine::Launch>,
    ) -> Result<Self, CallError> {
        enter(cwd)?;
        let program = launch.map_or_else(|| program(env), |l| l.program.clone());
        let cwd = native(&cwd.to_string_lossy());
        match spawn(pty, &program, &cwd, env, launch) {
            Ok(own) => Ok(Self {
                process: Process::Own(own),
                inside: Some(inside),
            }),
            Err(error) => Err(not_started(&program, &error)),
        }
    }

    /// Hangs up, as closing the window of a console does. A program with a window of its own stays.
    pub async fn end(self, pty: Pty) {
        let Self { mut process, .. } = self;
        pty.hang_up();
        let until = Instant::now() + GRACE;
        while pty.job.running() > 0 && Instant::now() < until {
            sleep(Duration::from_millis(10)).await;
        }
        if let (Ok(None), Process::Own(own)) = (process.try_wait(), &process) {
            unsafe { TerminateProcess(own.handle.as_raw_handle(), 1) };
        }
    }
}
