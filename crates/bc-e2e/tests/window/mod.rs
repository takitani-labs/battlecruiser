//! What a window does to daemons: a process of its own has the store of one, and starts what is missing.
use super::*;
use bc_ui::link::Daemon;
use bc_ui::store::Store;
use gpui::{AppContext as _, TestAppContext};
use std::fs::File;
use std::os::fd::{AsRawFd as _, FromRawFd as _};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::Path;
use std::process::{Child, Command};

/// Set for the process that `window` starts.
const ROLE: &str = "TEST_WINDOW";

/// Not a test, but that process.
#[gpui::test]
fn plays_a_window(cx: &mut TestAppContext) {
    if std::env::var_os(ROLE).is_none() {
        return;
    }
    cx.executor().allow_parking();
    let socket = home::socket(&home::home().unwrap());
    let build = home::build_of(Path::new(DAEMON)).unwrap();
    let program = Some((DAEMON.into(), build));
    let daemon = Daemon { socket, program };
    let store = cx.new(|cx| Store::new(move || daemon, cx));
    until(WAIT, || {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        store.read_with(cx, |s, _| s.is_known()).then_some(())
    });
    loop {
        std::thread::park();
    }
}

fn window(home: &Home) -> Command {
    let mut window = home.program(&std::env::current_exe().unwrap());
    window
        .args(["--exact", "window::plays_a_window"])
        .env(ROLE, "");
    unsafe {
        window.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    window
}

/// The program is what the terminal runs, and nobody else has the other end.
fn in_a_terminal(mut program: Command) -> (Child, File) {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    let (pty, tty) = unsafe {
        let pty = libc::posix_openpt(flags);
        assert!(pty >= 0 && libc::unlockpt(pty) == 0);
        let tty = libc::ioctl(pty, libc::TIOCGPTPEER, flags);
        assert!(tty >= 0);
        (File::from_raw_fd(pty), File::from_raw_fd(tty))
    };
    let fd = tty.as_raw_fd();
    unsafe {
        program.pre_exec(move || {
            // A shell that runs the tests in the background made them ignore Ctrl+C.
            for signal in [libc::SIGINT, libc::SIGHUP] {
                libc::signal(signal, libc::SIG_DFL);
            }
            match libc::setsid() {
                -1 => Err(std::io::Error::last_os_error()),
                _ if libc::ioctl(fd, libc::TIOCSCTTY, 0) != 0 => {
                    Err(std::io::Error::last_os_error())
                }
                _ => Ok(()),
            }
        });
    }
    (program.stdin(tty).spawn().unwrap(), pty)
}

/// Of a daemon that no test started itself.
struct Pid(i32);

impl Pid {
    fn of(home: &Home) -> Self {
        let mut peer = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut size = size_of::<libc::ucred>() as libc::socklen_t;
        let socket = home.socket();
        let failed = unsafe {
            libc::getsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&raw mut peer).cast(),
                &mut size,
            )
        };
        assert!(failed == 0 && peer.pid > 1);
        Self(peer.pid)
    }

    fn stop(self, home: &Home) {
        let mut w = home.greet(ClientMsg::Stop { if_idle: true });
        assert_eq!(w.message(), ServerMsg::Stopping);
        w.eof();
        until(WAIT, || gone(self.0).then_some(()));
    }
}

impl Drop for Pid {
    fn drop(&mut self) {
        if !gone(self.0) {
            unsafe {
                libc::kill(self.0, libc::SIGKILL);
            }
        }
    }
}

#[test]
fn a_terminal_that_ends_its_window_leaves_the_daemon_and_the_agents_alone() {
    for (closes, signal) in [(false, libc::SIGINT), (true, libc::SIGHUP)] {
        let home = Home::new("in m1\nout begin\nout read\ngate go\nout done\neof");
        let (mut window, mut terminal) = in_a_terminal(window(&home));
        let mut w = home.window();
        let daemon = Pid::of(&home);
        w.start(&home);
        let mut t = w.open(T);
        w.fold(&mut t, |t| t.live.activity == Activity::Working);
        let agent = home.agent_pid("pid-a");

        if closes {
            drop(terminal);
        } else {
            terminal.write_all(b"\x03").unwrap();
        }
        let ended = until(WAIT, || window.try_wait().unwrap());
        assert_eq!(ended.signal(), Some(signal), "{}", home.read("log"));
        let group = unsafe { libc::getpgid(daemon.0) };
        assert_ne!(group, window.id() as i32);
        assert!(!gone(agent));
        home.gate("go");
        w.fold(&mut t, |t| t.page.turns[0].end.is_some());
        let end = t.page.turns[0].end.as_ref().unwrap();
        assert_eq!(end.outcome, Outcome::Completed);
        daemon.stop(&home);
    }
}
