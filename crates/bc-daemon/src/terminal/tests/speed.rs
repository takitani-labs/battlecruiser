//! Where the time of a flood goes: `cargo test --release -p bc-daemon --lib terminal::tests::speed -- --ignored
//! --nocapture`

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;
use std::fmt::Write as _;
use std::io::Read as _;
use std::process::{Command, Stdio};
use std::time::Instant;

use super::*;

#[test]
#[ignore = "measures a release build"]
fn parts_of_a_flood() {
    let mut log = String::new();
    for n in 0.. {
        let (micros, took) = (n * 37 % 999_983, n % 7_919);
        writeln!(
            log,
            "2026-12-24T10:20:30.{micros:06}Z  INFO request{{id={n}}}: finished in {took} us\r"
        )
        .unwrap();
        if log.len() > 100_000_000 {
            break;
        }
    }
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("log");
    std::fs::write(&file, log.replace('\r', "")).unwrap();
    for _ in 0..3 {
        for piece in [64 * 1024, 4096] {
            let config = Config {
                scrolling_history: 5_000,
                ..Config::default()
            };
            let mut term = Term::new(config, &TermSize::new(80, 24), VoidListener);
            let mut parser: Processor = Processor::new();
            let start = Instant::now();
            for bytes in log.as_bytes().chunks(piece) {
                parser.advance(&mut term, bytes);
            }
            let alone = start.elapsed();
            let mut emulator = emulator::Emulator::new(SIZE);
            let start = Instant::now();
            for bytes in log.as_bytes().chunks(piece) {
                emulator.feed(bytes);
            }
            let ours = start.elapsed();
            eprintln!("in pieces of {piece}: the library {alone:?}, our emulator {ours:?}");
        }
        let (pty, inside) = shell::open(SIZE).unwrap();
        rustix::io::ioctl_fionbio(&pty, false).unwrap();
        let start = Instant::now();
        let mut cat = Command::new("cat");
        let cat = cat.arg(&file).stdin(Stdio::null()).stdout(inside).spawn();
        let (mut buf, mut n, mut reads) = ([0; 64 * 1024], 0, 0);
        while let Ok(more) = (&*pty).read(&mut buf) {
            n += more;
            reads += 1;
        }
        assert_eq!(n, log.len());
        eprintln!(
            "cat into a terminal that nobody reads: {:?}, {reads} reads",
            start.elapsed()
        );
        cat.unwrap().wait().unwrap();
    }
}
