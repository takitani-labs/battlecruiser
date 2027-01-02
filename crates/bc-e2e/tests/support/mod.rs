pub mod https;

use bc_proto::*;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

pub const DAEMON: &str = env!("CARGO_BIN_EXE_test-daemon");
pub const AGENT: &str = env!("CARGO_BIN_EXE_fake-agent");
pub const T: ThreadId = ThreadId(1);
pub const WAIT: Duration = Duration::from_secs(15);

#[track_caller]
pub fn until<T>(timeout: Duration, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(result) = check() {
            return result;
        }
        assert!(
            Instant::now() < deadline,
            "Timed out waiting for a condition"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// When a child ends while another thread starts one, that can interrupt a read that has a time limit.
pub fn read(from: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        match from.read(buf) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            done => return done,
        }
    }
}

pub fn gone(pid: i32) -> bool {
    assert!(pid > 1);
    unsafe {
        libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG);
        libc::kill(pid, 0) != 0
    }
}

/// An interrupted test runs no destructor.
#[cfg(target_os = "linux")]
pub fn end_with_the_test(cmd: &mut Command) {
    let test = std::process::id();
    unsafe {
        cmd.pre_exec(move || {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            match std::os::unix::process::parent_id() == test {
                true => Ok(()),
                false => Err(io::ErrorKind::NotFound.into()),
            }
        });
    }
}

/// Nothing does that on a Mac.
#[cfg(target_os = "macos")]
pub fn end_with_the_test(_: &mut Command) {}

/// How much memory a process has.
pub fn kilobytes(pid: u32) -> u64 {
    let ps = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output();
    let said = String::from_utf8(ps.unwrap().stdout).unwrap();
    said.trim().parse().unwrap()
}

pub struct Home {
    pub root: tempfile::TempDir,
    pub tailscale: Option<crate::phone::fake::Tailscale>,
    pub ssl_cert_file: Option<PathBuf>,
    child: Option<Child>,
}

impl Home {
    pub fn new(script: &str) -> Self {
        // On a Mac the system asks how those ended that nobody is left for.
        #[cfg(target_os = "linux")]
        assert_eq!(
            unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) },
            0
        );
        // On a Mac this is a link, and the daemon says where that leads.
        let root = tempfile::tempdir_in(fs::canonicalize("/tmp").unwrap()).unwrap();
        for name in ["a", "b", "project"] {
            fs::create_dir(root.path().join(name)).unwrap();
        }
        let home = Self {
            root,
            tailscale: None,
            ssl_cert_file: None,
            child: None,
        };
        home.write("a/script", script);
        home
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }
    pub fn write(&self, name: &str, data: &str) {
        fs::write(self.path(name), data).unwrap();
    }
    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }
    pub fn gate(&self, name: &str) {
        self.write(&format!("project/{name}"), "");
    }
    pub fn agent_pid(&self, name: &str) -> i32 {
        until(WAIT, || {
            fs::read_to_string(self.path(&format!("project/{name}")))
                .ok()?
                .parse()
                .ok()
        })
    }
    pub fn command(&self) -> Command {
        self.program(Path::new(DAEMON))
    }
    /// As after a build.
    pub fn build(&self, place: &Path) {
        fs::copy(DAEMON, place).unwrap();
        // On a Mac a copy has the time of the original.
        let file = fs::File::options().append(true).open(place).unwrap();
        file.set_modified(SystemTime::now()).unwrap();
        drop(file);
        // What another test started meanwhile can have it open for writing for a moment.
        until(WAIT, || self.program(place).arg("rehearse").status().ok());
    }
    pub fn program(&self, path: &Path) -> Command {
        let mut cmd = Command::new(path);
        cmd.env_clear()
            .env("HOME", self.root.path())
            .env(home::HOME_VAR, self.path("state"))
            .env("TEST_AGENT", AGENT)
            .stdin(Stdio::null())
            .stderr(
                fs::File::options()
                    .create(true)
                    .append(true)
                    .open(self.path("log"))
                    .unwrap(),
            );
        if let Some(tailscale) = &self.tailscale {
            cmd.env("TEST_TAILSCALE", tailscale.path());
        }
        if let Some(cert) = &self.ssl_cert_file {
            cmd.env("SSL_CERT_FILE", cert);
        }
        cmd
    }
    pub fn spawn(&mut self, cmd: Command) -> Window {
        let path = PathBuf::from(cmd.get_program());
        self.unconfigured(cmd).choose_all();
        self.window_of(&path)
    }
    pub fn unconfigured(&mut self, mut cmd: Command) -> Window {
        assert!(self.child.is_none());
        let path = PathBuf::from(cmd.get_program());
        cmd.arg("serve");
        // What a killed daemon was just starting still holds its socket for a moment.
        until(WAIT, || {
            UnixStream::connect(self.path("state/socket")).err()
        });
        end_with_the_test(&mut cmd);
        self.child = Some(until(WAIT, || match cmd.spawn() {
            Ok(child) => Some(child),
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) => None,
            Err(e) => panic!("Could not launch test daemon: {e}"),
        }));
        self.window_of(&path)
    }
    pub fn start(&mut self) -> Window {
        self.spawn(self.command())
    }
    pub fn socket(&self) -> UnixStream {
        let stream = until(WAIT, || UnixStream::connect(self.path("state/socket")).ok());
        stream.set_read_timeout(Some(WAIT)).unwrap();
        stream.set_write_timeout(Some(WAIT)).unwrap();
        stream
    }
    pub fn greet(&self, message: ClientMsg) -> Window {
        let mut stream = self.socket();
        stream.write_all(&encode(&message)).unwrap();
        Window {
            reader: BufReader::new(stream),
            next: 0,
        }
    }
    pub fn window(&self) -> Window {
        self.window_of(Path::new(DAEMON))
    }
    pub fn window_of(&self, path: &Path) -> Window {
        let mut w = self.greet(ClientMsg::Hello {
            proto: PROTO,
            build: "test".into(),
        });
        assert_eq!(
            w.message(),
            ServerMsg::Welcome {
                proto: PROTO,
                build: home::build_of(path).unwrap()
            }
        );
        w
    }
    /// The daemon makes way for `program`, and one of the build of `goes_on` is there after that.
    pub fn hand_over(&self, program: &Path, goes_on: &Path) -> Window {
        let program = program.display().to_string();
        let mut w = self.greet(ClientMsg::HandOver { program });
        assert_eq!(w.message(), ServerMsg::Stopping);
        w.eof();
        self.window_of(goes_on)
    }
    /// The daemon made way without being asked. Who connects before that can lose the connection again.
    pub fn went_on(&self) {
        let log = || self.read("log").contains("Going on as").then_some(());
        until(WAIT, log)
    }
    pub fn pid(&self) -> u32 {
        self.child.as_ref().unwrap().id()
    }
    pub fn kill(&mut self) {
        let mut child = self.child.take().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
    }
    pub fn wait(&mut self) {
        let child = self.child.as_mut().unwrap();
        let status = until(WAIT, || child.try_wait().unwrap());
        self.child = None;
        assert!(status.success(), "{}", self.read("log"));
    }
    pub fn stop(&mut self, idle: bool) {
        let mut w = self.greet(ClientMsg::Stop { if_idle: idle });
        assert_eq!(w.message(), ServerMsg::Stopping);
        w.eof();
        self.wait();
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let failed = std::thread::panicking();
        let running = self.child.is_some();
        if running {
            self.kill();
        }
        if failed {
            let log = fs::read(self.path("log")).unwrap_or_default();
            eprintln!("The daemon said:\n{}", String::from_utf8_lossy(&log));
        }
        let mut left = vec![];
        for name in ["pid-a", "pid-b", "child"] {
            if let Some(pid) = fs::read_to_string(self.path(&format!("project/{name}")))
                .ok()
                .and_then(|v| v.parse::<i32>().ok())
                && pid > 1
                && !gone(pid)
            {
                left.push(pid);
                unsafe {
                    if libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) == 0 {
                        libc::kill(pid, libc::SIGKILL);
                        libc::waitpid(pid, std::ptr::null_mut(), 0);
                    }
                }
            }
        }
        if !failed {
            assert!(
                !running && left.is_empty(),
                "Left a daemon or agents {left:?}"
            );
        }
    }
}

pub struct Window {
    pub reader: BufReader<UnixStream>,
    next: u64,
}
pub fn config(account: i64) -> Config {
    Config {
        mode: None,
        account: AccountId(account),
        model: None,
        effort: None,
        teleport: None,
        ultracode: false,
    }
}
pub fn send(n: u128, account: i64) -> Call {
    Call::Send {
        by: None,
        request: RequestId::from_u128(n),
        thread: T,
        account: AccountId(account),
        was: Prompt::default(),
        prompt: format!("m{n}").into(),
    }
}

impl Window {
    pub fn choose_all(&mut self) {
        let Reply::Shell(shell) = self.call(Call::Watch) else {
            panic!()
        };
        if shell.search.is_none() {
            let accounts = shell.accounts.into_iter().map(|a| (a.id, true)).collect();
            assert_eq!(
                self.call(Call::Choose {
                    accounts,
                    search: true
                }),
                Reply::Done
            );
        }
    }
    #[track_caller]
    pub fn message(&mut self) -> ServerMsg {
        let mut line = vec![];
        assert_ne!(
            self.reader.read_until(b'\n', &mut line).unwrap(),
            0,
            "Daemon closed"
        );
        serde_json::from_slice(&line).unwrap()
    }
    #[track_caller]
    pub fn eof(&mut self) {
        assert_eq!(read(&mut self.reader, &mut [0]).unwrap(), 0);
    }
    pub fn request(&mut self, call: Call) {
        self.next += 1;
        self.reader
            .get_mut()
            .write_all(&encode(&ClientMsg::Call {
                id: self.next,
                call,
            }))
            .unwrap();
    }
    #[track_caller]
    pub fn result(&mut self, call: Call) -> Result<Reply, CallError> {
        self.request(call);
        loop {
            if let ServerMsg::Reply { id, result } = self.message() {
                assert_eq!(id, self.next);
                return result;
            }
        }
    }
    #[track_caller]
    pub fn call(&mut self, call: Call) -> Reply {
        self.result(call).unwrap()
    }
    pub fn keep(&mut self, data: &str, small: Option<&str>) -> Picture {
        let Reply::Picture(picture) = self.call(Call::KeepPicture {
            data: data.into(),
            small: small.map(str::to_owned),
            width: 16,
            height: 16,
        }) else {
            panic!("expected a picture")
        };
        picture
    }
    pub fn project(&mut self, home: &Home) -> ProjectId {
        let path = home.path("project").display().to_string();
        let Reply::Project(id) = self.call(Call::AddProject { path }) else {
            panic!()
        };
        id
    }
    pub fn start(&mut self, home: &Home) {
        let project = self.project(home);
        assert_eq!(
            self.call(Call::Start {
                request: RequestId::from_u128(1),
                project,
                config: config(1),
                was: Prompt::default(),
                prompt: "m1".into(),
                worktree: false,
                approach: None,
            }),
            Reply::Thread(T)
        );
    }
    #[track_caller]
    pub fn open(&mut self, thread: ThreadId) -> Transcript {
        let Reply::Opened(t) = self.call(Call::Open { thread }) else {
            panic!()
        };
        t
    }
    #[track_caller]
    pub fn fold(&mut self, t: &mut Transcript, condition: impl Fn(&Transcript) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !condition(t) {
            assert!(Instant::now() < deadline);
            match self.message() {
                ServerMsg::Change(change) => t.apply(change),
                ServerMsg::Append(append) => t.append(&append).unwrap(),
                ServerMsg::Subagents(news) => news.apply(&mut t.subagents),
                ServerMsg::Albums(news) => news.apply(&mut t.albums),
                _ => {}
            }
        }
    }
    #[track_caller]
    pub fn ended(&mut self) -> Transcript {
        let mut t = self.open(T);
        self.fold(&mut t, |t| t.page.turns.last().unwrap().end.is_some());
        t
    }
    /// The list of pictures comes after the change that ends the turn.
    #[track_caller]
    pub fn listed(&mut self, albums: usize) -> Transcript {
        let mut t = self.ended();
        self.fold(&mut t, |t| t.albums.len() == albums);
        t
    }
}
