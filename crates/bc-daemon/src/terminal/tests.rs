use super::*;
use crate::hub::Incoming;
use bc_proto::terminal::{Frame, Input as Did, Key, Lines, Mods, Row, Screen, Update};
use rustix::process::{Pid, test_kill_process};
use std::cell::RefCell;
use std::fs::File;
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio::time::timeout;

const T: ThreadId = ThreadId(1);
const WAIT: Duration = Duration::from_secs(20);
const SIZE: Size = Size {
    columns: 80,
    rows: 24,
};

/// The shells of a daemon, in one folder.
struct Home {
    folder: tempfile::TempDir,
    terminals: Arc<Terminals>,
    /// What the terminals ask and tell the hub.
    hub: RefCell<mpsc::Receiver<Incoming>>,
    rt: Runtime,
}

/// A client that has one terminal open.
struct Window<'a> {
    home: &'a Home,
    client: Client,
    thread: ThreadId,
    last: u64,
    way: super::Window,
    rx: UnboundedReceiver<Arc<Vec<u8>>>,
    screen: Screen,
}

fn home(shell: &str) -> Home {
    home_with(shell, &[])
}

fn home_with(shell: &str, more: &[(&str, &str)]) -> Home {
    let folder = tempfile::tempdir().unwrap();
    let at = folder.path().to_str().unwrap();
    let env = [
        ("SHELL", shell),
        ("PATH", &format!("{at}/bin:/usr/bin:/bin")),
        ("HOME", at),
        // What a program prints begins a line, also when its command was typed before the prompt.
        ("PS1", ">\n"),
        ("LC_ALL", "C.UTF-8"),
        ("KEPT", "as it is"),
        ("TERM", "dumb"),
        ("ALACRITTY_WINDOW_ID", "1"),
        ("WINDOWID", "1"),
        ("COLUMNS", "7"),
        ("TERM_PROGRAM", "other"),
        ("CLAUDECODE", "1"),
    ];
    let env = env.iter().chain(more);
    let env = env.map(|(name, value)| (name.into(), value.into()));
    let (tell, hub) = mpsc::channel(1000);
    let home = folder.path().to_owned();
    let terminals = Arc::new(Terminals::new(
        env.collect(),
        tell,
        [home, "battlecruiserd".into()],
        tokio::sync::watch::channel(Default::default()).1,
        Arc::new(crate::pictures::Pictures::new(
            folder.path().join("pictures"),
        )),
    ));
    Home {
        folder,
        terminals,
        hub: hub.into(),
        rt: tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    }
}

impl Home {
    fn window(&self, client: Client) -> Window<'_> {
        let (tx, rx) = unbounded_channel();
        Window {
            home: self,
            client,
            thread: T,
            last: 0,
            way: super::Window {
                tx,
                queued: Arc::default(),
                full: Arc::default(),
            },
            rx,
            screen: Screen::default(),
        }
    }

    /// What goes to the next daemon, which takes it from there.
    fn next_daemon(&mut self) {
        self.terminals.hand_over();
        let left = serde_json::to_vec(&self.terminals.left()).unwrap();
        self.start();
        self.terminals.take(serde_json::from_slice(&left).unwrap());
    }

    /// The computer was off in between.
    fn restart(&mut self) {
        self.terminals.stop();
        self.terminals.wait();
        self.start();
    }

    fn start(&mut self) {
        let (tell, hub) = mpsc::channel(1000);
        let (env, home) = (self.terminals.env.clone(), self.terminals.home.clone());
        self.terminals = Arc::new(Terminals::new(
            env,
            tell,
            [home, self.terminals.exe.clone()],
            tokio::sync::watch::channel(Default::default()).1,
            self.terminals.pictures.clone(),
        ));
        self.hub = hub.into();
    }

    /// What runs in the place of systemd.
    #[cfg(target_os = "linux")]
    fn systemd_run(&self, script: &str) {
        let bin = self.folder.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // Another program writes it, or a shell that starts meanwhile could still have it open.
        let write = r#"printf '#!/bin/sh\n%s' "$1" >"$0"; chmod +x "$0""#;
        let mut writer = std::process::Command::new("/bin/sh");
        writer.args(["-c", write]).arg(bin.join("systemd-run"));
        assert!(writer.arg(script).status().unwrap().success());
    }

    fn busy(&self) -> Vec<ThreadId> {
        self.terminals.busy().into_iter().collect()
    }

    /// The next time a program came to the front or left it.
    fn program(&self) -> (ThreadId, bool) {
        let mut hub = self.hub.borrow_mut();
        let told = async { timeout(WAIT, hub.recv()).await };
        match self.rt.block_on(told) {
            Ok(Some(Incoming {
                input: Input::Program(thread, runs),
                ..
            })) => (thread, runs),
            _ => panic!("no word of a program"),
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        self.terminals.stop();
        self.terminals.wait();
        let running = &self.terminals.lock().running;
        let ended = running.iter().all(|(_, thread)| thread.is_finished());
        assert!(ended || std::thread::panicking());
    }
}

/// What is found in a line that has ended. What is typed before that gets onto it.
fn printed<T>(screen: &Screen, found: impl Fn(&str) -> Option<T>) -> Option<T> {
    let rows = texts(&screen.rows);
    let ended = |at| screen.frame.cursor.is_none_or(|cursor| cursor.row > at);
    let mut rows = (0..).zip(&rows).filter(|(at, _)| ended(*at));
    rows.find_map(|(_, row)| found(row))
}

impl Window<'_> {
    fn send(&mut self, call: Call) {
        self.last += 1;
        let caller = Caller::new(Token(self.client, self.last), self.way.clone());
        let asks = match call {
            Call::Open(_) => true,
            Call::Show(_) => self.home.terminals.comes_back(self.thread),
            _ => false,
        };
        let call = self.home.terminals.call(caller, self.thread, call);
        // The hub knows the folder of each thread.
        let mut hub = self.home.hub.borrow_mut();
        let answer = async {
            while asks && let Some(asked) = hub.recv().await {
                if let Input::Folder(_, answer) = asked.input {
                    let folder = self.home.folder.path().join("here");
                    return answer.send(Ok(folder.display().to_string())).unwrap();
                }
            }
        };
        self.home.rt.block_on(async { tokio::join!(call, answer) });
    }

    fn reply(&mut self) -> (u64, Result<Reply, CallError>) {
        let line = async { timeout(WAIT, self.rx.recv()).await };
        let line = self.home.rt.block_on(line).expect("no reply").unwrap();
        let Ok(ServerMsg::Reply { id, result }) = serde_json::from_slice(&line) else {
            panic!("not a reply")
        };
        (id, result)
    }

    fn call(&mut self, call: Call) -> Result<Reply, CallError> {
        self.send(call);
        let (id, result) = self.reply();
        assert_eq!(id, self.last);
        result
    }

    fn code(&mut self, call: Call) -> ErrorCode {
        self.call(call).unwrap_err().code
    }

    fn update(&mut self, call: Call) -> Update {
        match self.call(call) {
            Ok(Reply::Terminal(update)) => update,
            other => panic!("{other:?}"),
        }
    }

    fn open(&mut self, size: Size) {
        self.screen = Screen::default();
        let all = self.update(Call::Open(size));
        self.screen.apply(all);
    }

    fn next(&mut self) {
        let update = self.update(Call::Next);
        self.screen.apply(update);
    }

    fn until(&mut self, seen: impl Fn(&Screen) -> bool) {
        let until = Instant::now() + WAIT;
        while !seen(&self.screen) {
            assert!(Instant::now() < until, "{:#?}", texts(&self.screen.rows));
            self.next();
        }
    }

    fn until_line(&mut self, line: &str) {
        self.until(|screen| printed(screen, |row| (row == line).then_some(())).is_some());
    }

    fn until_prompt(&mut self) {
        self.until(|screen| {
            let rows = texts(&screen.rows);
            rows.iter().rfind(|row| !row.is_empty()) == Some(&">".into())
        });
    }

    fn input(&mut self, input: Did) {
        assert_eq!(self.call(Call::Input(input)), Ok(Reply::Done));
    }

    fn key(&mut self, key: Key) {
        self.input(Did::Key {
            key,
            mods: Mods::default(),
        });
    }

    fn control(&mut self, key: char) {
        self.input(Did::Key {
            key: Key::Char(key),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        });
    }

    fn run(&mut self, line: &str) {
        self.input(Did::Text(line.into()));
        self.key(Key::Enter);
    }

    /// Runs it and returns the number that it prints after `=`.
    fn number(&mut self, line: &str) -> i32 {
        // Not one that is there already.
        let mark = format!("{}.{}=", self.client, self.last);
        self.run(&line.replace("echo =", &format!("echo {mark}")));
        let found = |screen: &Screen| printed(screen, |row| row.strip_prefix(&mark)?.parse().ok());
        self.until(|screen| found(screen).is_some());
        found(&self.screen).unwrap()
    }

    /// From there on, in as many answers as that takes.
    fn scrollback(&mut self, from: u64) -> Lines {
        let mut all = self.lines(from, u64::MAX);
        loop {
            let more = self.lines(all.from + all.rows.len() as u64, u64::MAX).rows;
            if more.is_empty() {
                return all;
            }
            all.rows.extend(more);
        }
    }

    fn lines(&mut self, from: u64, to: u64) -> Lines {
        match self.call(Call::Lines { from, to }) {
            Ok(Reply::Lines(lines)) => lines,
            other => panic!("{other:?}"),
        }
    }
}

fn texts(rows: &[Row]) -> Vec<String> {
    let text = |row: &Row| row.runs.iter().map(|run| run.text.as_str()).collect();
    rows.iter().map(text).collect()
}

fn home_with_folder(shell: &str) -> Home {
    let home = home(shell);
    std::fs::create_dir(home.folder.path().join("here")).unwrap();
    home
}

fn wait_for(mut happened: impl FnMut() -> bool) {
    let until = Instant::now() + WAIT;
    while !happened() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Also not as a zombie.
fn gone(pid: i32) -> bool {
    test_kill_process(Pid::from_raw(pid).unwrap()).is_err()
}

#[test]
fn a_shell_starts_in_its_folder_and_stays() {
    let home = home_with_folder("/bin/sh");
    let mut a = home.window(1);
    a.open(SIZE);
    a.run(
        "pwd -P; sh -c 'echo $TERM, $COLORTERM, $KEPT, $WINDOWID$TERM_PROGRAM$CLAUDECODE$COLUMNS.'",
    );
    a.until_line("xterm-256color, truecolor, as it is, .");
    let folder = home.folder.path().canonicalize().unwrap().join("here");
    a.until_line(folder.to_str().unwrap());
    let shell = a.number("echo =$$");

    a.run("i=0; while [ $i -lt 7000 ]; do i=$((i+1)); echo line $i; done; printf '\\033[31mred\\033[m\\n'");
    a.until_line("red");
    a.until_prompt();
    let seen = a.screen.clone();
    let oldest = a.scrollback(0);
    assert_eq!(oldest.rows.len(), 5_000);
    assert_eq!(a.call(Call::Close), Ok(Reply::Done));
    assert_eq!(a.code(Call::Next), ErrorCode::Gone);

    // The window goes away, and another one comes.
    a.open(SIZE);
    home.terminals.leave(1);
    assert_eq!(a.code(Call::Next), ErrorCode::Gone);
    let mut b = home.window(2);
    b.open(SIZE);
    assert_eq!(b.screen, seen);
    assert_eq!(b.scrollback(oldest.from), oldest);
    assert_eq!(b.number("echo =$$"), shell);
    assert_eq!(home.terminals.lock().running.len(), 1);
}

#[test]
fn the_program_knows_the_size() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(Size {
        columns: 91,
        rows: 17,
    });
    w.run("stty size");
    w.until_line("17 91");
    w.run("sh -c 'trap \"stty size; kill \\$!; exit\" WINCH; sleep 1000 & echo ready; wait'");
    w.until_line("ready");
    let size = Size {
        columns: 100,
        rows: 30,
    };
    assert_eq!(w.call(Call::Resize(size)), Ok(Reply::Done));
    w.until_line("30 100");
    assert_eq!(w.screen.frame.size, size);
    // Opening takes the size of who opens.
    let mut other = home.window(2);
    other.open(SIZE);
    w.until(|screen| screen.frame.size == SIZE);
    // One that no terminal has. Without a prompt, because bash can crash in the smallest when `PS1` ends a line.
    w.run("echo =held; exec cat");
    w.until_line("=held");
    for (columns, rows) in [(0, 0), (u16::MAX, u16::MAX)] {
        let size = Size { columns, rows };
        assert_eq!(w.call(Call::Resize(size)), Ok(Reply::Done));
        w.until(|screen| screen.frame.size == emulator::fit(size));
    }
}

#[test]
fn a_full_screen_program_and_back() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    w.run("echo before; echo =1");
    w.until_line("=1");
    let program = "printf '\\033[?1049h\\033[2J\\033[?1h\\033[5;3H\\033[7mfull\\033[m'; \
        stty raw -echo; keys=$(dd bs=1 count=6 2>/dev/null | od -An -c); stty sane; \
        printf '\\033[?1l\\033[?1049l'; echo $keys";
    std::fs::write(home.folder.path().join("here/full"), program).unwrap();
    w.run("sh ./full");
    w.until(|screen| screen.frame.alternate && texts(&screen.rows)[4] == "  full");
    let row = &w.screen.rows[4];
    assert!(row.runs[1].style.inverse);
    assert_eq!(w.screen.frame.oldest, w.screen.frame.top);
    let mut other = home.window(2);
    other.open(SIZE);
    assert_eq!(other.screen, w.screen);
    // It asked for application cursor keys, and has the wheel.
    w.key(Key::Up);
    w.input(Did::Wheel {
        up: false,
        lines: 1,
        column: 0,
        row: 0,
    });
    w.until_line("033 O A 033 O B");
    assert!(!w.screen.frame.alternate);
    w.until_line("before");
    w.until_line("=1");
    assert_eq!(w.number("echo =2"), 2);
}

#[test]
fn a_program_gets_the_wheel_and_the_focus_if_it_asked_for_them() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    let both = |w: &mut Window| {
        w.input(Did::Wheel {
            up: true,
            lines: 2,
            column: 6,
            row: 1,
        });
        w.input(Did::Focus(true));
        w.input(Did::Focus(false));
    };
    // Not a shell at its prompt.
    w.until_prompt();
    both(&mut w);
    let program = "printf '\\033[?1002;1006;1004h'; stty raw -echo; printf '=2\\r\\n'; \
        got=$(dd bs=1 count=26 2>/dev/null | od -An -c); stty sane; \
        printf '\\033[?1002;1006;1004l'; echo $got";
    std::fs::write(home.folder.path().join("here/asks"), program).unwrap();
    assert!(!w.screen.frame.mouse);
    w.run("sh ./asks");
    w.until(|screen| screen.frame.mouse && texts(&screen.rows).contains(&"=2".into()));
    both(&mut w);
    w.until_line("033 [ < 6 4 ; 7 ; 2 M 033 [ < 6 4 ; 7 ; 2 M 033 [ I 033 [ O");
    assert!(!w.screen.frame.mouse);
}

#[test]
fn a_paste_reaches_the_program_as_one() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    w.run("printf '\\033[?2004h'; stty -echo; echo =1; cat -v");
    w.until_line("=1");
    w.input(Did::Paste("one\r\ntwo\x1b[201~\x03".into()));
    w.key(Key::Enter);
    w.until_line("^[[200~one");
    w.until_line("two[201~^[[201~");
}

#[test]
fn a_key_erases_a_whole_character() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    w.number("sh -c 'echo =1; exec cat'");
    w.input(Did::Text("aé".into()));
    w.key(Key::Backspace);
    w.run("b");
    // What the terminal shows, and what the program got.
    w.until(|screen| {
        texts(&screen.rows)
            .iter()
            .filter(|row| *row == "ab")
            .count()
            == 2
    });
}

#[test]
fn after_its_end_a_new_one_starts() {
    let home = home_with_folder("/bin/sh");
    let (mut a, mut b, mut late) = (home.window(1), home.window(2), home.window(3));
    a.open(SIZE);
    b.open(SIZE);
    late.open(SIZE);
    assert_eq!(a.code(Call::Submit("message".into())), ErrorCode::Denied);
    let first = a.number("echo =$$");
    b.send(Call::Next);
    a.run("echo the last; exit");
    a.until(|screen| screen.frame.ended);
    a.until_line("the last");
    assert!(gone(first));
    assert_eq!(a.code(Call::Next), ErrorCode::Gone);
    assert_eq!(a.code(Call::Input(Did::Text("x".into()))), ErrorCode::Gone);
    assert_eq!(a.code(Call::End), ErrorCode::Gone);
    // One had asked before, and one asks only now.
    let (_, update) = b.reply();
    let Ok(Reply::Terminal(update)) = update else {
        panic!("{update:?}")
    };
    b.screen.apply(update);
    b.until(|screen| screen.frame.ended);
    late.next();
    assert_eq!(late.screen, a.screen);
    assert_eq!(late.code(Call::Next), ErrorCode::Gone);
    assert!(home.terminals.lock().all.is_empty());

    a.open(SIZE);
    assert!(!a.screen.frame.ended);
    assert_ne!(a.number("echo =$$"), first);
    // The others do not type into a shell that they do not see.
    let input = Did::Text("x".into());
    for call in [Call::Next, Call::Input(input), Call::Close, Call::End] {
        assert_eq!(b.code(call), ErrorCode::Gone);
    }
}

#[test]
fn what_was_asked_of_a_shell_that_ends_goes_to_the_next() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    let mut last = w.number("echo =$$");
    for _ in 0..20 {
        w.send(Call::Next);
        w.send(Call::End);
        w.send(Call::Open(SIZE));
        let mut replies: Vec<_> = (0..3).map(|_| w.reply()).collect();
        replies.sort_by_key(|(id, _)| *id);
        assert_eq!(replies[1].1, Ok(Reply::Done));
        let Ok(Reply::Terminal(all)) = &replies[2].1 else {
            panic!("{replies:?}")
        };
        w.screen = Screen::default();
        w.screen.apply(all.clone());
        assert!(!w.screen.frame.ended);
        let shell = w.number("echo =$$");
        assert_ne!(shell, last);
        last = shell;
    }
}

#[test]
fn a_client_that_leaves_in_the_last_moment_is_forgotten() {
    let home = home("/bin/sh");
    let (tell, commands) = unbounded_channel();
    tell.send(Command::Leave(1)).ok().unwrap();
    let last = Update {
        frame: Frame::default(),
        rows: vec![],
    };
    let left = HashMap::from([(1, last)]);
    home.terminals.ended(T, Path::new("/"), commands, left);
    assert!(home.terminals.lock().all.is_empty());
}

#[test]
fn an_emulator_that_fails_ends_its_shell_only() {
    let home = home_with_folder("/bin/sh");
    // A wide character finds no room. No client gets this size.
    let size = Size {
        columns: 1,
        rows: 5,
    };
    let (tell, commands) = unbounded_channel();
    let (pty, inside) = shell::open(size).unwrap();
    let mut program = File::from(inside.try_clone().unwrap());
    program.write_all("日".as_bytes()).unwrap();
    drop(program);
    let up = Terminal::Up {
        tell,
        pty: pty.clone(),
    };
    home.terminals.lock().all.insert(T, up);
    let cwd = home.folder.path().join("here");
    let begin = Begin::New(inside, size);
    session::run(&home.terminals, T, &cwd, pty, begin, commands);
    let mut w = home.window(1);
    w.open(SIZE);
    assert_eq!(w.number("echo =1"), 1);
}

#[test]
fn what_a_program_held_back_is_not_lost() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    // It waits for the answer, and nothing else happens.
    w.run(
        "stty raw -echo; printf '\\033[2J\\033[H\\033[?2026h\\033[6n'; \
        answer=$(dd bs=1 count=6 2>/dev/null | od -An -c); stty sane; echo; echo $answer",
    );
    w.until_line("033 [ 1 ; 1 R");
    w.run("printf '\\033[?2026hthe last'; exit");
    w.until(|screen| screen.frame.ended);
    assert!(
        texts(&w.screen.rows)
            .iter()
            .any(|row| row.starts_with("the last"))
    );
}

#[test]
fn ending_a_shell_ends_what_it_runs() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    let shell = w.number("echo =$$");
    assert_eq!(home.busy(), []);
    // It can still put its things in order.
    let line = "sh -c 'trap \"echo 1 >left; exit\" HUP; echo =$$; while :; do read x; done'";
    let front = w.number(line);
    assert_eq!(home.busy(), [T]);
    assert_eq!(w.call(Call::End), Ok(Reply::Done));
    w.until(|screen| screen.frame.ended);
    wait_for(|| gone(shell) && gone(front));
    assert!(home.folder.path().join("here/left").exists());
    assert_eq!(home.busy(), []);
}

#[test]
fn shells_are_cleared_away_only_when_none_of_them_runs_something() {
    let home = home_with_folder("/bin/sh");
    let (mut w, mut idle) = (home.window(1), home.window(2));
    idle.thread = ThreadId(2);
    idle.open(SIZE);
    w.open(SIZE);
    let (shell, other) = (w.number("echo =$$"), idle.number("echo =$$"));
    w.number("sh -c 'echo =1; exec cat'");
    assert!(!home.terminals.clear(&[T, ThreadId(2)]));
    assert_eq!(idle.number("echo =7"), 7);
    // Nothing of it is left when this returns.
    assert!(home.terminals.clear(&[ThreadId(2), ThreadId(3)]));
    assert!(gone(other) && !gone(shell));
    idle.until(|screen| screen.frame.ended);
    assert!(home.terminals.clear(&[ThreadId(2)]));
    assert_eq!(home.busy(), [T]);
}

#[test]
fn what_does_not_hang_up_is_killed_after_a_moment() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    let shell = w.number("trap '' HUP TERM; echo =$$");
    // Should this test be killed, they end too.
    let on = format!("while kill -0 {}; do sleep 1; done", std::process::id());
    let front = w.number(&format!("sh -c 'echo =$$; {on}'"));
    // Here what is in front ends, but not the shell.
    let mut other = home.window(2);
    other.thread = ThreadId(2);
    other.open(SIZE);
    let stays = other.number("trap '' HUP TERM; echo =$$");
    other.number(&format!("sh -c 'echo =1; exec cat'; {on}"));
    assert_eq!(other.call(Call::End), Ok(Reply::Done));
    assert_eq!(w.call(Call::End), Ok(Reply::Done));
    // A new one does not wait for that.
    w.until(|screen| screen.frame.ended);
    w.open(SIZE);
    assert!(!gone(front));
    assert_eq!(w.number("echo =7"), 7);
    wait_for(|| gone(shell) && gone(front) && gone(stays));
}

#[test]
fn a_shell_at_its_prompt_is_not_busy() {
    let home = home_with_folder("/bin/sh");
    let (mut w, mut idle) = (home.window(1), home.window(2));
    idle.thread = ThreadId(2);
    idle.open(SIZE);
    w.open(SIZE);
    w.until_prompt();
    assert_eq!(home.busy(), []);
    w.number("sh -c 'echo =1; exec cat'");
    assert_eq!(home.busy(), [T]);
    w.control('c');
    wait_for(|| home.busy().is_empty());

    // In the background, and stopped.
    w.number("sleep 1000 & echo =$!");
    assert_eq!(home.busy(), [T]);
    w.run("kill -9 %1; wait");
    wait_for(|| home.busy().is_empty());
    w.number("sh -c 'echo =1; exec sleep 1000'");
    w.control('z');
    w.number("echo =1");
    assert_eq!(home.busy(), [T]);
    w.run("kill -9 %1; wait");
    wait_for(|| home.busy().is_empty());
    // What a script leaves behind has another parent, or even a session of its own.
    // A Mac has no program for the second.
    let starts = if cfg!(target_os = "linux") {
        &["", "setsid "][..]
    } else {
        &[""]
    };
    for start in starts {
        let left = w.number(&format!("({start}sh -c 'echo =$$; exec sleep 1000' &)"));
        w.number("echo =1");
        assert_eq!(home.busy(), [T]);
        w.run(&format!("kill -9 {left}"));
        wait_for(|| home.busy().is_empty());
    }
    // What the shell keeps running for itself has nothing to do with the terminal. The other one is as `wl-copy`.
    for errors in ["2>&1", ""] {
        let line = format!("sleep 1000 </dev/null >/dev/null {errors} & echo =$!");
        let helper = w.number(&line);
        wait_for(|| home.busy().is_empty());
        w.number(&format!("kill -9 {helper}; echo =1"));
    }
}

#[test]
fn without_a_shell_nobody_looks_at_the_processes() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    let passes = || shell::PASSES.get();
    assert_eq!((home.busy(), passes()), (vec![], 0));
    w.open(SIZE);
    assert_eq!((home.busy(), passes()), (vec![], 1));
    // Another window has yet to hear that it ended.
    home.window(2).open(SIZE);
    assert_eq!(w.call(Call::End), Ok(Reply::Done));
    w.until(|screen| screen.frame.ended);
    assert!(!home.terminals.lock().all.is_empty());
    assert_eq!((home.busy(), passes()), (vec![], 1));
}

#[test]
fn the_hub_hears_of_a_program_in_front() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    w.number("sh -c 'echo =1; exec sleep 1000'");
    assert_eq!(home.program(), (T, true));
    // Not in front any more, but it goes on.
    w.control('z');
    assert_eq!(home.program(), (T, false));
    assert_eq!(home.busy(), [T]);
    w.run("fg");
    assert_eq!(home.program(), (T, true));
    assert_eq!(w.call(Call::End), Ok(Reply::Done));
    assert_eq!(home.program(), (T, false));
}

#[test]
fn the_hub_hears_of_a_program_that_ends_while_nobody_looks() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    w.number("mkfifo pipe; sh -c 'echo =1; read line <pipe'");
    assert_eq!(home.program(), (T, true));
    assert_eq!(w.call(Call::Close), Ok(Reply::Done));
    std::fs::write(home.folder.path().join("here/pipe"), "\n").unwrap();
    assert_eq!(home.program(), (T, false));
}

#[test]
fn a_shell_goes_on_in_the_next_daemon_with_what_runs_in_it() {
    let mut home = home_with_folder("/bin/sh");
    let mut a = home.window(1);
    a.open(SIZE);
    a.run("seq 3000; kept=yes");
    a.until_line("3000");
    let shell = a.number("echo =$$");
    let front = a.number("sh -c 'echo =$$; exec cat'");
    assert_eq!(home.program(), (T, true));
    a.input(Did::Text("half".into()));
    a.until(|screen| texts(&screen.rows).contains(&"half".into()));
    let (seen, lines) = (a.screen.clone(), a.scrollback(0));

    for _ in 0..3 {
        home.next_daemon();
        assert_eq!(home.program(), (T, true));
        assert_eq!(home.busy(), [T]);
    }
    let mut b = home.window(2);
    b.open(SIZE);
    assert_eq!(b.screen, seen);
    assert_eq!(b.scrollback(0), lines);
    b.run(" a line");
    b.until(|screen| {
        let rows = texts(&screen.rows);
        rows.iter().filter(|row| *row == "half a line").count() == 2
    });
    b.control('d');
    assert_eq!(home.program(), (T, false));
    wait_for(|| gone(front));
    assert_eq!(b.number("echo =$$"), shell);
    b.run("echo $kept, it is");
    b.until_line("yes, it is");
    b.control('d');
    b.until(|screen| screen.frame.ended);
    wait_for(|| gone(shell));
}

const NEW_SHELL: &str = "This is a new shell. Above is what the one before it showed.";

#[test]
fn a_new_shell_starts_under_what_the_one_before_the_restart_showed() {
    let mut home = home_with_folder("/bin/sh");
    let mut a = home.window(1);
    a.open(SIZE);
    a.run("seq 3000; kept=yes");
    a.until_line("3000");
    let long = "0123456789".repeat(10);
    a.run(&format!("printf '\\033[31m%s\\033[m\\n' {long}"));
    a.until_line(&long[80..]);
    a.until_prompt();
    let seen = a.scrollback(0).rows;
    let shell = a.number("echo =$$");
    a.run("printf '\\033[?1049h\\033[2;5rfull'; cat");
    a.until(|screen| texts(&screen.rows).iter().any(|row| row.ends_with("full")));

    let wide = Size {
        columns: 120,
        ..SIZE
    };
    // Nobody does anything in the second one.
    for _ in 0..3 {
        home.restart();
        assert!(gone(shell));
        // The tab was open.
        let mut b = home.window(2);
        let shown = b.update(Call::Show(wide));
        b.screen.apply(shown);
        b.until_prompt();
        let all = b.scrollback(0).rows;
        assert_eq!(all[..2900], seen[..2900]);
        let rows = [texts(&all), texts(&b.screen.rows)].concat();
        let count = |text: &str| rows.iter().filter(|row| *row == text).count();
        assert_eq!((count("3000"), count(NEW_SHELL), count("full")), (1, 1, 0));
        // In the wider window it is one row.
        assert_eq!(count(&long), 1);
        assert!(!b.screen.frame.ended);
    }
    let mut b = home.window(2);
    b.open(wide);
    b.run("echo .$kept.");
    b.until_line("..");
    let screens = home.folder.path().join("screens");
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&screens), 0o700);
    assert_eq!(mode(&screens.join("1")), 0o600);

    // It was used, so the next one has both.
    home.restart();
    let mut b = home.window(2);
    b.open(wide);
    b.until_prompt();
    let rows = texts(&b.screen.rows);
    assert_eq!(rows.iter().filter(|row| *row == NEW_SHELL).count(), 2);
    assert_eq!(std::fs::read_dir(&screens).unwrap().count(), 1);

    // Whoever ends it is done with it.
    b.run("exit");
    b.until(|screen| screen.frame.ended);
    wait_for(|| !screens.join("1").exists());
    assert_eq!(b.code(Call::Show(wide)), ErrorCode::Gone);
    b.open(wide);
    b.until_prompt();
    assert_eq!(texts(&b.screen.rows).concat(), ">");
}

#[test]
fn a_screen_that_cannot_be_read_is_as_if_there_was_none() {
    let home = home_with_folder("/bin/sh");
    let screens = home.folder.path().join("screens");
    std::fs::create_dir(&screens).unwrap();
    std::fs::write(screens.join("1"), "{\"size\":").unwrap();
    let mut a = home.window(1);
    a.open(SIZE);
    a.until_prompt();
    assert_eq!(texts(&a.screen.rows).concat(), ">");
    // Its folder goes.
    assert!(home.terminals.clear(&[T]));
    assert!(!screens.join("1").exists());
}

#[test]
fn a_shell_that_ends_while_no_daemon_looks_has_ended_in_the_next() {
    let mut home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    let shell = w.number("echo =$$");
    home.terminals.hand_over();
    let left = home.terminals.left();
    assert_eq!(unsafe { libc::kill(shell, libc::SIGKILL) }, 0);
    home.start();
    home.terminals.take(left);
    let mut w = home.window(1);
    wait_for(|| {
        home.terminals
            .lock()
            .running
            .iter()
            .all(|(_, thread)| thread.is_finished())
    });
    assert!(gone(shell));
    w.open(SIZE);
    assert_ne!(w.number("echo =$$"), shell);
}

#[test]
fn to_show_a_shell_starts_none() {
    let home = home_with_folder("/bin/sh");
    let mut a = home.window(1);
    assert_eq!(a.code(Call::Show(SIZE)), ErrorCode::Gone);
    a.open(SIZE);
    let shell = a.number("echo =$$");
    let mut b = home.window(2);
    let Ok(Reply::Terminal(update)) = b.call(Call::Show(SIZE)) else {
        panic!("no screen");
    };
    b.screen.apply(update);
    b.run("echo =$$");
    assert_eq!(b.number("echo =$$"), shell);
    a.control('d');
    a.until(|screen| screen.frame.ended);
    assert_eq!(b.code(Call::Show(SIZE)), ErrorCode::Gone);
}

#[test]
fn a_folder_that_is_gone() {
    let home = home("/bin/sh");
    let mut w = home.window(1);
    let error = w.call(Call::Open(SIZE)).unwrap_err();
    let folder = home.folder.path().join("here");
    let message = format!("The folder {} is gone.", folder.display());
    let code = ErrorCode::NotFound;
    assert_eq!(error, CallError { code, message });
    assert_eq!(w.code(Call::Next), ErrorCode::Gone);
    std::fs::create_dir(&folder).unwrap();
    w.open(SIZE);
    // A thread that nobody knows, and a terminal that this client has not opened.
    let mut other = home.window(2);
    assert_eq!(other.code(Call::Next), ErrorCode::Gone);
    home.hub.borrow_mut().close();
    let caller = Caller::new(Token(2, 9), other.way.clone());
    let call = home.terminals.call(caller, T, Call::Open(SIZE));
    home.rt.block_on(call);
    assert_eq!(other.reply().1.unwrap_err().code, ErrorCode::Stopping);
}

#[test]
fn a_folder_that_nobody_may_enter() {
    let home = home_with_folder("/bin/sh");
    let folder = home.folder.path().join("here");
    let may = |mode| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode));
    may(0o600).unwrap();
    // Root may.
    if folder.join(".").metadata().is_err() {
        let error = home.window(1).call(Call::Open(SIZE)).unwrap_err();
        let message = format!("The folder {} can't be opened.", folder.display());
        let code = ErrorCode::Denied;
        assert_eq!(error, CallError { code, message });
    }
    may(0o700).unwrap();
}

#[test]
fn signals_do_in_a_shell_what_they_always_do() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    unsafe {
        let (mut set, mut was) = (std::mem::zeroed(), std::mem::zeroed());
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut was);
        let usr1 = libc::signal(libc::SIGUSR1, libc::SIG_IGN);
        w.open(SIZE);
        w.until_prompt();
        libc::signal(libc::SIGUSR1, usr1);
        libc::pthread_sigmask(libc::SIG_SETMASK, &was, std::ptr::null_mut());
    }
    let killed = w.number("sh -c 'kill -USR1 $$'; echo =$?");
    assert_eq!(killed, 128 + libc::SIGUSR1);
    w.number("sh -c 'echo =1; exec sleep 1000'");
    w.control('c');
    wait_for(|| home.busy().is_empty());
}

#[test]
#[cfg(target_os = "linux")]
fn under_systemd_a_shell_gets_a_unit_of_its_own_if_it_can() {
    let daemon = std::process::id().to_string();
    // Some shells drop a prompt from the environment on the way to the next one.
    let more = [("SYSTEMD_EXEC_PID", &daemon[..]), ("ENV", "../prompt")];
    let home = home_with("/bin/sh", &more);
    let path = |name| home.folder.path().join(name);
    std::fs::write(path("prompt"), "PS1='>\n'").unwrap();
    std::fs::create_dir(path("here")).unwrap();
    let shell = |id| {
        let mut w = home.window(1);
        w.thread = ThreadId(id);
        w.open(SIZE);
        w.until_prompt();
        assert_eq!(texts(&w.screen.rows)[0], ">", "nothing else is said");
        assert_eq!(home.busy(), []);
        assert_eq!(w.number("test -t 2; echo =$?"), 0);
    };
    // Nobody answers there, if it is there at all.
    shell(1);
    home.systemd_run("echo 'Failed to connect to the bus' >&2\nexit 1\n");
    shell(2);
    home.systemd_run(
        "echo \"$@\" >asked\nwhile [ $1 != -- ]; do shift; done\nshift\nexec \"$@\"\n",
    );
    shell(3);
    assert_eq!(
        std::fs::read_to_string(path("here/asked")).unwrap(),
        "--user --scope --quiet --collect --property=OOMPolicy=continue --property=Before=battlecruiserd.service -- /bin/sh -c echo >&2; exec \"$0\" 2>&1 /bin/sh\n"
    );
}

#[test]
#[cfg(target_os = "linux")]
fn a_systemd_that_does_not_answer_is_left_alone_for_long() {
    let daemon = std::process::id().to_string();
    let home = home_with("/bin/sh", &[("SYSTEMD_EXEC_PID", &daemon)]);
    std::fs::create_dir(home.folder.path().join("here")).unwrap();
    home.systemd_run("echo asked >>asked\nexec sleep 1000\n");
    let asked = |id| {
        let mut w = home.window(1);
        w.thread = ThreadId(id);
        w.open(SIZE);
        let asked = std::fs::read_to_string(home.folder.path().join("here/asked"));
        asked.unwrap().lines().count()
    };
    assert_eq!([asked(1), asked(2), asked(3)], [1; 3]);
    let long_ago = tokio::time::Instant::now() - shell::SILENCE;
    *home.terminals.silent.lock().unwrap() = Some(long_ago);
    assert_eq!([asked(4), asked(5)], [2; 2]);
}

#[test]
fn a_shell_that_cannot_start_says_why() {
    let home = home_with_folder("/does/not/exist");
    let mut w = home.window(1);
    for _ in 0..3 {
        let error = w.call(Call::Open(SIZE)).unwrap_err();
        assert!(
            error
                .message
                .starts_with("Could not start /does/not/exist: "),
            "{error:?}"
        );
    }
    assert!(home.terminals.lock().all.is_empty());
}

#[test]
fn clients_see_the_same_and_one_that_does_not_read_costs_nothing() {
    let home = home_with_folder("/bin/sh");
    let (mut a, mut b, mut slow) = (home.window(1), home.window(2), home.window(3));
    a.open(SIZE);
    b.open(SIZE);
    slow.open(SIZE);
    let first = a.number("echo =1");
    assert_eq!(first, 1);
    // It has asked for one and gets one, however much there is.
    slow.send(Call::Next);
    let start = Instant::now();
    let mut updates = 0;
    a.run("seq 200000; echo =2");
    while !texts(&a.screen.rows).contains(&"=2".into()) {
        a.next();
        updates += 1;
    }
    let took = start.elapsed();
    // One comes at once for each of the two inputs, and one before it is clear that this is a flood.
    assert!(
        8 * updates <= took.as_millis() + 4 * 8,
        "{updates} in {took:?}"
    );
    b.until_line("=2");
    a.run("echo =3; cat");
    a.until_line("=3");
    b.until_line("=3");
    assert_eq!(a.screen, b.screen);
    let (_, update) = slow.reply();
    assert!(slow.rx.is_empty(), "more than it asked for");
    let Ok(Reply::Terminal(update)) = update else {
        panic!("{update:?}")
    };
    slow.screen.apply(update);
    slow.until_line("=3");
    assert_eq!(slow.screen, a.screen);
    // Nothing happens, so nothing comes.
    a.send(Call::Next);
    b.input(Did::Text("é".into()));
    assert!(matches!(a.reply().1, Ok(Reply::Terminal(_))));
    // Asking twice is a mistake of the client, and ends the first.
    b.until(|screen| texts(&screen.rows).contains(&"é".into()));
    b.send(Call::Next);
    let asked = b.last;
    b.send(Call::Next);
    let (id, result) = b.reply();
    assert_eq!((id, result.unwrap_err().code), (asked, ErrorCode::Gone));
}

#[test]
fn a_key_does_not_wait_for_the_update_before_it() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    w.number("sh -c 'echo =1; exec cat'");
    let mut soon = 0;
    for _ in 0..200 {
        w.send(Call::Next);
        let start = Instant::now();
        w.send(Call::Input(Did::Text("x".into())));
        let mut replies = [w.reply(), w.reply()];
        soon += usize::from(start.elapsed() < Duration::from_millis(4));
        replies.sort_by_key(|(id, _)| *id);
        assert!(matches!(replies[0].1, Ok(Reply::Terminal(_))));
    }
    // All of them, if the machine has the time.
    assert!(soon > 100, "{soon}");
}

#[test]
fn an_update_follows_a_single_one_at_once() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    w.until_prompt();
    let name = match &home.terminals.lock().all[&T] {
        Terminal::Up { pty, .. } => rustix::pty::ptsname(pty, vec![]).unwrap(),
        Terminal::Ended(_) => panic!(),
    };
    // A program that prints, without a key before it.
    let mut program = File::options();
    let program = program.write(true).custom_flags(libc::O_NOCTTY);
    let mut program = program.open(name.to_str().unwrap()).unwrap();
    let mut soon = 0;
    for _ in 0..50 {
        std::thread::sleep(2 * session::PACE);
        program.write_all(b"a").unwrap();
        w.next();
        let start = Instant::now();
        program.write_all(b"b").unwrap();
        w.next();
        soon += usize::from(start.elapsed() < session::PACE / 2);
    }
    // Never, if it waited for its turn. A machine that is busy makes many of them late.
    assert!(soon > 5, "{soon}");
}

#[test]
fn a_client_with_too_much_unread_gets_no_more() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    w.way.queued.store(MAX_QUEUED + 1, Relaxed);
    let (from, to) = (0, u64::MAX);
    w.send(Call::Lines { from, to });
    let told = async { timeout(WAIT, w.way.full.notified()).await };
    home.rt.block_on(told).unwrap();
    assert!(w.rx.is_empty());
}

#[test]
fn a_program_that_does_not_read_fills_no_memory() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    let front = w.number("stty raw -echo; sh -c 'echo =$$; exec sleep 1000'");
    let text = "x".repeat(300_000);
    let mut sent = 0;
    while w.call(Call::Input(Did::Paste(text.clone()))) == Ok(Reply::Done) {
        sent += 1;
        assert!(sent < 10);
    }
    let more = Call::Input(Did::Text("x".into()));
    assert_eq!(w.code(more), ErrorCode::Busy);
    assert_eq!(w.call(Call::End), Ok(Reply::Done));
    wait_for(|| gone(front));
}

#[test]
fn stopping_ends_all_and_starts_no_more() {
    let home = home_with_folder("/bin/sh");
    let mut pids = vec![];
    for id in 1..=8 {
        let mut w = home.window(id);
        w.thread = ThreadId(id as i64);
        w.open(SIZE);
        pids.push(w.number("echo =$$"));
        pids.push(w.number("sh -c 'echo =$$; exec sleep 1000'"));
    }
    assert_eq!(home.busy().len(), 8);
    home.terminals.stop();
    home.terminals.wait();
    assert!(pids.into_iter().all(gone));
    assert_eq!(home.window(9).code(Call::Open(SIZE)), ErrorCode::Stopping);
}

#[test]
fn a_program_that_redraws_all_at_once_shows_no_half() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    let program = "i=0; while [ $i -lt 300 ]; do i=$((i+1)); \
        printf '\\033[?2026h\\033[H\\033[2J%s\\n' $i; echo $i; printf '\\033[?2026l'; done; echo =1";
    std::fs::write(home.folder.path().join("here/redraw"), program).unwrap();
    w.run("sh ./redraw");
    while !texts(&w.screen.rows).contains(&"=1".into()) {
        w.next();
        let rows = texts(&w.screen.rows);
        if rows[0].parse::<u32>().is_ok() {
            assert_eq!(rows[0], rows[1]);
        }
    }
    // One that never says that it is done is shown after a moment.
    w.run("printf '\\033[?2026h'; echo =2");
    w.until_line("=2");
}

#[test]
fn turning_off_the_terminal_keeps_the_screens_and_ends_every_program() {
    let home = home_with_folder("/bin/sh");
    let mut pids = vec![];
    let mut windows = [home.window(1), home.window(2)];
    for (i, w) in windows.iter_mut().enumerate() {
        w.thread = ThreadId(i as i64 + 1);
        w.open(SIZE);
        pids.push(w.number("echo =$$"));
        w.run("echo before");
        w.until_line("before");
        if i == 1 {
            pids.push(w.number("sh -c 'echo =$$; exec sleep 1000'"));
        }
    }
    assert_eq!(home.terminals.count(), 2);
    home.terminals.switch(false);
    for w in &mut windows {
        w.until(|screen| screen.frame.ended);
    }
    home.terminals.wait();
    assert!(pids.into_iter().all(gone));
    assert_eq!(home.terminals.count(), 0);
    home.terminals.switch(true);
    for w in &mut windows {
        w.open(SIZE);
        w.until_prompt();
        let rows = [texts(&w.scrollback(0).rows), texts(&w.screen.rows)].concat();
        let at = |s| rows.iter().position(|row| row == s).unwrap();
        assert!(at("before") < at(NEW_SHELL));
    }
    home.terminals.switch(false);
    home.terminals.switch(true);
    windows[0].open(SIZE);
    windows[0].until_prompt();
    windows[0].until_line("before");
}

#[test]
fn neither_a_folder_nor_an_ending_shell_can_start_one_after_the_switch() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    let caller = |id| Caller::new(Token(1, id), w.way.clone());
    let here = home.folder.path().join("here");
    let open = home.terminals.call(caller(1), T, Call::Open(SIZE));
    let mut hub = home.hub.borrow_mut();
    home.rt.block_on(async {
        let answer = async {
            let Input::Folder(_, answer) = hub.recv().await.unwrap().input else {
                panic!()
            };
            home.terminals.switch(false);
            answer.send(Ok(here.display().to_string())).unwrap();
        };
        tokio::join!(open, answer);
    });
    let (tell, commands) = unbounded_channel();
    tell.send(Command::Call(caller(2), Call::Open(SIZE)))
        .ok()
        .unwrap();
    home.terminals.ended(T, &here, commands, HashMap::new());
    for id in 1..=2 {
        let (got, reply) = w.reply();
        assert_eq!(got, id);
        assert_eq!(reply.unwrap_err().code, ErrorCode::Gone);
    }
    assert_eq!(home.terminals.count(), 0);
}

#[test]
fn an_end_reaches_only_the_shell_open_at_the_time() {
    for open_last in [false, true] {
        let home = home_with_folder("/bin/sh");
        let mut w = home.window(1);
        let here = home.folder.path().join("here");
        let caller = Caller::new(Token(1, 1), w.way.clone());
        let open = Command::Call(caller, Call::Open(SIZE));
        let order = if open_last {
            [Command::End, open]
        } else {
            [open, Command::End]
        };
        let (tell, commands) = unbounded_channel();
        for command in order {
            tell.send(command).ok().unwrap();
        }
        home.terminals.ended(T, &here, commands, HashMap::new());
        assert!(matches!(w.reply().1, Ok(Reply::Terminal(_))));
        if open_last {
            assert_eq!(home.terminals.count(), 1);
        } else {
            home.terminals.wait();
            assert_eq!(home.terminals.count(), 0);
        }
    }
}

#[test]
fn interactive_pty_blocks_clear_even_without_a_shell() {
    let home = home("/bin/sh");
    let (tell, mut commands) = unbounded_channel();
    home.terminals
        .lock()
        .agents
        .insert(RequestId::new_v4(), (T, tell));
    assert!(home.terminals.busy_shells().is_empty());
    assert_eq!(home.busy(), [T]);
    assert!(!home.terminals.clear(&[T]));
    assert!(commands.try_recv().is_err());
}
