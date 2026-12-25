//! `cargo test --release -p bc-e2e --test daemon terminal::speed -- --ignored --nocapture`

use super::*;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

fn process(home: &Home, what: &str) -> std::path::PathBuf {
    format!("/proc/{}/{what}", home.pid()).into()
}

fn kilobytes(home: &Home, name: &str) -> u64 {
    let status = fs::read_to_string(process(home, "status")).unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix(name));
    let number = line.and_then(|line| line.split_whitespace().next());
    number.unwrap().parse().unwrap()
}

/// How many threads there are, and how often any of them woke up.
fn threads(home: &Home) -> (usize, u64) {
    let tasks = fs::read_dir(process(home, "task")).unwrap();
    let wakes = tasks.map(|task| {
        let status = fs::read_to_string(task.unwrap().path().join("status")).unwrap();
        let line = |line: &str| {
            line.strip_prefix("voluntary_ctxt_switches:")?
                .trim()
                .parse()
                .ok()
        };
        status.lines().find_map(line).unwrap_or(0_u64)
    });
    let wakes: Vec<_> = wakes.collect();
    (wakes.len(), wakes.iter().sum())
}

fn say(what: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |thousandth: usize| times[(times.len() - 1) * thousandth / 1_000];
    let (median, late, last) = (at(500), at(990), at(1_000));
    let n = times.len();
    eprintln!("{what}: median {median:?}, p99 {late:?}, max {last:?} of {n}");
}

/// Another window goes to a thread again and again.
fn visit(home: &Home, on: impl Fn(usize) -> bool) -> Vec<Duration> {
    let mut w = home.window();
    let mut times = vec![];
    while on(times.len()) {
        let start = Instant::now();
        w.open(T);
        times.push(start.elapsed());
        std::thread::sleep(Duration::from_millis(5));
    }
    times
}

impl Terminal {
    /// How long it takes to see a key that comes after a pause.
    fn echo(&mut self, key: char, pause: Duration) -> Duration {
        let ask = |call| Call::Terminal { thread: T, call };
        self.w.request(ask(Do::Next));
        std::thread::sleep(pause);
        let start = Instant::now();
        self.w.request(ask(Do::Input(Input::Text(key.into()))));
        let mut seen = None;
        for _ in 0..2 {
            let ServerMsg::Reply { result, .. } = self.w.message() else {
                panic!()
            };
            if let Reply::Terminal(update) = result.unwrap() {
                seen = Some(start.elapsed());
                self.screen.apply(update);
            }
        }
        seen.unwrap()
    }
}

#[test]
#[ignore = "measures a release build"]
fn keys_and_a_flood() {
    let load = || fs::read_to_string("/proc/loadavg").unwrap();
    let memory = |home: &Home| (kilobytes(home, "VmRSS:"), kilobytes(home, "VmHWM:"));
    let mut home = started();
    eprintln!("load {}", load().trim());
    let (now, most) = memory(&home);
    let count = threads(&home).0;
    eprintln!("no terminal: {now} KB, at most {most}, {count} threads");
    let mut t = Terminal::open(&home);
    t.until(|rows| rows[0] == ">");
    let (now, most) = memory(&home);
    let count = threads(&home).0;
    eprintln!("a terminal: {now} KB, at most {most}, {count} threads");

    t.run("cat");
    t.until(|rows| rows[1] == "cat");
    let keys = ('a'..='z').cycle().take(1_000);
    let times = keys.map(|key| t.echo(key, Duration::from_millis(10)));
    say("from a key to its echo", times.collect());
    let before = threads(&home).1;
    t.echo('.', Duration::from_secs(5));
    let wakes = threads(&home).1 - before;
    eprintln!("{wakes} wakeups in 5 quiet seconds and a key");
    t.call(Do::Input(Input::Text("\x03".into())));

    let mut log = String::new();
    for n in 0.. {
        let (micros, took) = (n * 37 % 999_983, n % 7_919);
        writeln!(
            log,
            "2026-12-24T10:20:30.{micros:06}Z  INFO request{{id={n}}}: finished in {took} us"
        )
        .unwrap();
        if log.len() > 100_000_000 {
            break;
        }
    }
    home.write("project/log", &log);
    let (bytes, lines) = (log.len(), log.lines().count());
    drop(log);
    say("another thread before", visit(&home, |n| n < 200));
    for round in 1..=3 {
        let end = format!("done={round}");
        t.run(&format!("cat log; echo {end}"));
        let (flooding, start) = (AtomicBool::new(true), Instant::now());
        std::thread::scope(|scope| {
            let visits = scope.spawn(|| visit(&home, |_| flooding.load(Relaxed)));
            let mut updates = 0;
            while !texts(&t.screen.rows).contains(&end) {
                t.update(Do::Next);
                updates += 1;
            }
            let took = start.elapsed();
            flooding.store(false, Relaxed);
            eprintln!("{bytes} bytes, {lines} lines: {took:?}, {updates} updates");
            say("another thread meanwhile", visits.join().unwrap());
        });
    }
    let (now, most) = memory(&home);
    eprintln!("after it: {now} KB, at most {most}\nload {}", load().trim());
    home.stop(true);
}
