//! What a window does to daemons: a process of its own has the store of one, and starts what is missing.
use super::*;
use bc_ui::link::{Daemon, Down};
use bc_ui::store::{Link, Store};
use gpui::{AppContext as _, Entity, TestAppContext};
use rusqlite::Connection;
use std::fs::File;
use std::os::fd::{AsRawFd as _, FromRawFd as _};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

/// What the process that `window` starts should do.
const ROLE: &str = "TEST_WINDOW";

/// Not a test, but that process.
#[gpui::test]
fn plays_a_window(cx: &mut TestAppContext) {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    cx.executor().allow_parking();
    let socket = home::socket(&home::home().unwrap());
    let build = home::build_of(Path::new(DAEMON)).unwrap();
    let daemon = Daemon {
        socket: socket.clone(),
        program: Some((DAEMON.into(), build)),
        asks: true,
        remote: None,
    };
    let store = cx.new(|cx| Store::new(daemon, cx));
    let asked = until_known(&store, true, cx);
    match &*role {
        "stays" => loop {
            std::thread::park();
        },
        "agrees" => {
            let backup = asked.unwrap();
            assert!(!backup.exists() && !socket.exists());
            assert_eq!(version(&socket.with_file_name("state.db")), 2);
            store.read_with(cx, |s, _| s.restart_daemon());
            until_known(&store, false, cx);
            assert_eq!(version(&backup), 2);
        }
        _ => assert_eq!(asked, None),
    }
}

/// Or until it asks about an upgrade that leaves this copy.
fn until_known(store: &Entity<Store>, or_asked: bool, cx: &mut TestAppContext) -> Option<PathBuf> {
    until(WAIT, || {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        store.read_with(cx, |s, _| match s.link() {
            Link::Down(Down::OtherVersion { running: 0, backup }) if or_asked => {
                Some(backup.clone())
            }
            _ => s.is_known().then_some(None),
        })
    })
}

fn version(database: &Path) -> u32 {
    let db = Connection::open(database).unwrap();
    db.query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

fn window(home: &Home, role: &str) -> Command {
    let mut window = home.program(&std::env::current_exe().unwrap());
    window
        .args(["--exact", "window::plays_a_window"])
        .env(ROLE, role);
    end_with_the_test(&mut window);
    window
}

#[cfg(target_os = "linux")]
fn terminal() -> (File, File) {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    unsafe {
        let pty = libc::posix_openpt(flags);
        assert!(pty >= 0 && libc::unlockpt(pty) == 0);
        let tty = libc::ioctl(pty, libc::TIOCGPTPEER, flags);
        assert!(tty >= 0);
        (File::from_raw_fd(pty), File::from_raw_fd(tty))
    }
}

#[cfg(target_os = "macos")]
fn terminal() -> (File, File) {
    use std::ptr::null_mut;
    let (mut pty, mut tty) = (-1, -1);
    unsafe {
        let made = libc::openpty(&mut pty, &mut tty, null_mut(), null_mut(), null_mut());
        assert_eq!(made, 0);
        for fd in [pty, tty] {
            assert_eq!(libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC), 0);
        }
        (File::from_raw_fd(pty), File::from_raw_fd(tty))
    }
}

/// The program is what the terminal runs, and nobody else has the other end.
fn in_a_terminal(mut program: Command) -> (Child, File) {
    let (pty, tty) = terminal();
    let fd = tty.as_raw_fd();
    unsafe {
        program.pre_exec(move || {
            // A shell that runs the tests in the background made them ignore Ctrl+C.
            for signal in [libc::SIGINT, libc::SIGHUP] {
                libc::signal(signal, libc::SIG_DFL);
            }
            match libc::setsid() {
                -1 => Err(std::io::Error::last_os_error()),
                _ if libc::ioctl(fd, libc::TIOCSCTTY as _, 0) != 0 => {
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
        // The process is the first thing in what Linux says, and all that a Mac says.
        #[cfg(target_os = "linux")]
        let (level, name, mut peer) = (libc::SOL_SOCKET, libc::SO_PEERCRED, [0; 3]);
        #[cfg(target_os = "macos")]
        let (level, name, mut peer) = (libc::SOL_LOCAL, libc::LOCAL_PEERPID, [0; 1]);
        let mut size = size_of_val(&peer) as libc::socklen_t;
        let (socket, to) = (home.socket(), peer.as_mut_ptr().cast());
        let failed = unsafe { libc::getsockopt(socket.as_raw_fd(), level, name, to, &mut size) };
        assert!(failed == 0 && peer[0] > 1);
        Self(peer[0])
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
        let (mut window, mut terminal) = in_a_terminal(window(&home, "stays"));
        home.window().choose_all();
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

#[test]
fn old_data_is_upgraded_once_somebody_agrees() {
    let home = Home::new("");
    let opens = |role| {
        let status = window(&home, role).status().unwrap();
        if !status.success() {
            let _ = home.command().arg("stop").status();
            panic!("{role}: {}", home.read("log"));
        }
        Pid::of(&home).stop(&home);
    };
    opens("is not asked about an empty folder");

    fs::remove_dir_all(home.path("state")).unwrap();
    fs::create_dir(home.path("state")).unwrap();
    let database = home.path("state/state.db");
    let db = Connection::open(&database).unwrap();
    for sql in [
        "PRAGMA journal_mode=WAL",
        include_str!("../../../bc-daemon/src/db/schema.sql"),
        include_str!("../../../bc-daemon/src/db/pictures.sql"),
        "PRAGMA foreign_keys=OFF; DELETE FROM ids; PRAGMA user_version=2",
        include_str!("../../../bc-daemon/src/db/tests/version_two.sql"),
    ] {
        db.execute_batch(sql).unwrap();
    }
    drop(db);
    opens("agrees");
    assert!(version(&database) > 2);
    opens("is not asked again");
}
