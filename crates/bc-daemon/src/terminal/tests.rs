mod speed;

use super::*;
use bc_proto::terminal::{Input as Did, Key, Lines, Mods, Row, Screen, Update};
use rustix::process::{Pid, test_kill_process};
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
    let folder = tempfile::tempdir().unwrap();
    let env = [
        ("SHELL", shell),
        ("PATH", "/usr/bin:/bin"),
        ("HOME", folder.path().to_str().unwrap()),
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
    let env = env.map(|(name, value)| (name.into(), value.into()));
    Home {
        folder,
        terminals: Arc::new(Terminals::new(env.into())),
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

    fn busy(&self) -> Vec<ThreadId> {
        self.terminals.busy().into_iter().collect()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        self.terminals.stop();
        self.terminals.wait();
        let running = &self.terminals.lock().running;
        let ended = running.iter().all(JoinHandle::is_finished);
        assert!(ended || std::thread::panicking());
    }
}

impl Window<'_> {
    fn send(&mut self, call: Call) {
        self.last += 1;
        let caller = Caller::new(Token(self.client, self.last), self.way.clone());
        // The hub, which knows the folder of each thread.
        let (hub, mut asked) = mpsc::channel::<crate::hub::Incoming>(1);
        let folder = self.home.folder.path().join("here");
        let answer = async {
            if let Some(asked) = asked.recv().await
                && let Input::Folder(thread, answer) = asked.input
            {
                let folder = (thread == self.thread).then(|| folder.display().to_string());
                answer.send(folder).unwrap();
            }
        };
        let call = async {
            let terminals = &self.home.terminals;
            terminals.call(&hub, caller, self.thread, call).await;
            drop(hub);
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
        self.until(|screen| texts(&screen.rows).iter().any(|row| row == line));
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
        let mark = format!("{}=", self.last);
        self.run(&line.replace("echo =", &format!("echo {mark}")));
        let found = |screen: &Screen| {
            let rows = texts(&screen.rows);
            rows.iter()
                .find_map(|row| row.strip_prefix(&mark)?.parse().ok())
        };
        self.until(|screen| found(screen).is_some());
        found(&self.screen).unwrap()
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
    let oldest = a.lines(0, u64::MAX);
    assert_eq!(oldest.rows.len(), 5_000);
    assert_eq!(a.call(Call::Close), Ok(Reply::Done));
    assert_eq!(a.code(Call::Next), ErrorCode::Gone);

    // The window goes away, and another one comes.
    home.terminals.leave(1);
    let mut b = home.window(2);
    b.open(SIZE);
    assert_eq!(b.screen, seen);
    let some = b.lines(oldest.from, oldest.from + 5_000);
    assert_eq!(some, oldest);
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
    // One that no terminal has.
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
    });
    w.until_line("033 O A 033 O B");
    assert!(!w.screen.frame.alternate);
    w.until_line("before");
    w.until_line("=1");
    assert_eq!(w.number("echo =2"), 2);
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
fn after_its_end_a_new_one_starts() {
    let home = home_with_folder("/bin/sh");
    let (mut a, mut b, mut late) = (home.window(1), home.window(2), home.window(3));
    a.open(SIZE);
    b.open(SIZE);
    late.open(SIZE);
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
fn what_does_not_hang_up_is_killed_after_a_moment() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
    w.open(SIZE);
    let shell = w.number("trap '' HUP TERM; echo =$$");
    let front = w.number("sh -c 'echo =$$; while :; do sleep 1000; done'");
    assert_eq!(w.call(Call::End), Ok(Reply::Done));
    // A new one does not wait for that.
    w.until(|screen| screen.frame.ended);
    w.open(SIZE);
    assert!(!gone(front));
    assert_eq!(w.number("echo =7"), 7);
    wait_for(|| gone(shell) && gone(front));
}

#[test]
fn a_shell_at_its_prompt_is_not_busy() {
    let home = home_with_folder("/bin/sh");
    let mut w = home.window(1);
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
    w.run("kill -9 $!; wait");
    wait_for(|| home.busy().is_empty());
    w.number("sh -c 'echo =1; exec sleep 1000'");
    w.control('z');
    w.number("echo =1");
    assert_eq!(home.busy(), [T]);
    w.run("kill -9 %1; wait");
    wait_for(|| home.busy().is_empty());
    // What the shell keeps running for itself has nothing to do with the terminal.
    let helper = w.number("sleep 1000 </dev/null >/dev/null 2>&1 & echo =$!");
    wait_for(|| home.busy().is_empty());
    w.number(&format!("kill -9 {helper}; echo =1"));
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
    let (hub, asked) = mpsc::channel(1);
    drop(asked);
    let caller = Caller::new(Token(2, 9), other.way.clone());
    let call = home.terminals.call(&hub, caller, T, Call::Open(SIZE));
    home.rt.block_on(call);
    assert_eq!(other.reply().1.unwrap_err().code, ErrorCode::Stopping);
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
    assert!(
        8 * (updates - 1) <= took.as_millis(),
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
