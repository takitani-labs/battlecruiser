use super::*;
use rustix::fs::OFlags;
use std::io::Write as _;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use tempfile::TempDir;

mod following;

fn file(content: impl AsRef<[u8]>) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("b1.output");
    fs::write(&path, content).unwrap();
    (dir, path)
}

fn make_pipe(path: &Path) {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
}

fn end(path: &Path, room: usize, from: Option<u64>) -> Option<Tail> {
    tail(&open(path)?, room, from)
}

fn all(path: &Path) -> Option<Tail> {
    end(path, PART, None)
}

fn text(content: impl AsRef<[u8]>) -> String {
    let (_dir, path) = file(content);
    all(&path).unwrap().text
}

#[test]
fn it_reads_as_on_a_terminal() {
    assert_eq!(text("one\ntwo\n"), "one\ntwo\n");
    assert_eq!(text(""), "");
    assert_eq!(text("10%\r20%\r\x1b[32mdone\x1b[0m\n"), "done\n");
    assert_eq!(text("one\n\n[exited with code 3]\n"), "one\n");
    assert_eq!(text(b"a\xff\xfeb\n"), "a??b\n");
    // The rest of the last character is not written yet.
    assert_eq!(text(&"kr\u{e4}\u{1f980}".as_bytes()[..6]), "kr\u{e4}");
}

#[test]
fn only_a_plain_file_is_read() {
    let (dir, path) = file("secret");
    let at = |name: &str| dir.path().join(name);
    symlink(&path, at("link")).unwrap();
    symlink("/dev/zero", at("zero")).unwrap();
    symlink(at("loop"), at("loop")).unwrap();
    let _socket = UnixListener::bind(at("socket")).unwrap();
    let pipe = at("pipe");
    make_pipe(&pipe);
    for name in [
        "",
        "link",
        "zero",
        "loop",
        "socket",
        "pipe",
        "missing",
        "b1.output/x",
    ] {
        assert_eq!(all(&at(name)), None, "{name}");
    }
    for path in [
        "/dev/zero",
        "/dev/tty",
        "Cargo.toml",
        "",
        "/a\0b",
        "/proc/self/mem",
    ] {
        assert_eq!(
            all(Path::new(path)).filter(|t| !t.text.is_empty()),
            None,
            "{path}"
        );
    }
    // Nobody opened it, so whoever writes to it still finds no reader.
    let flags = OFlags::WRONLY | OFlags::NONBLOCK;
    let write = rustix::fs::open(&pipe, flags, rustix::fs::Mode::empty());
    assert_eq!(write.unwrap_err(), rustix::io::Errno::NXIO);
}

#[test]
fn what_may_not_be_read_is_not_there() {
    let (_dir, path) = file("secret");
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o0);
    fs::set_permissions(&path, mode).unwrap();
    let is_root = rustix::process::geteuid().is_root();
    assert_eq!(all(&path).is_some(), is_root);
}

/// Of these the kernel says that they are empty, and it writes them while they are read.
#[cfg(target_os = "linux")]
#[test]
fn it_reads_no_more_than_there_was_when_it_began() {
    let empty = Tail::default();
    assert_eq!(all(Path::new("/proc/self/status")), Some(empty));
}

#[test]
fn of_gigabytes_only_the_end_is_read() {
    let (_dir, path) = file("start\n");
    let mut file = File::options().append(true).open(&path).unwrap();
    // Without a line, and larger than any memory. It takes no room.
    file.set_len(1 << 40).unwrap();
    file.write_all(b"\nthe end\n").unwrap();
    drop(file);
    let len = fs::metadata(&path).unwrap().len();
    for room in [PART, LINE_ROOM] {
        let found = end(&path, room, None).unwrap();
        assert_eq!(found.before, len - room as u64);
        assert_eq!(found.text.len(), room);
        assert!(found.text.ends_with("\0\nthe end\n"));
    }
}

const LINE_ROOM: usize = 8 * 1024;

#[test]
fn a_cut_is_between_lines_or_else_between_characters() {
    let line = "\u{1f980} and more\n";
    let lines = line.repeat(40_000);
    let (_dir, path) = file(&lines);
    let found = all(&path).unwrap();
    assert!(found.text.len() > PART - line.len() && found.text.len() <= PART);
    assert_eq!(found.text.len() % line.len(), 0);
    assert_eq!(found.before + found.text.len() as u64, lines.len() as u64);

    for shift in 0..4 {
        let one = format!("{}{}", "x".repeat(shift), "\u{1f980}".repeat(PART / 2));
        let (_dir, path) = file(&one);
        let found = all(&path).unwrap();
        assert!(!found.text.contains('\u{fffd}') && found.text.len() > PART - 4);
        assert!(one.ends_with(&found.text));
        assert_eq!(found.before + found.text.len() as u64, one.len() as u64);
    }
}

#[test]
fn bytes_that_are_no_text_stay_within_a_part() {
    let (_dir, path) = file(vec![0xFF; 2 * PART]);
    let found = all(&path).unwrap();
    assert_eq!(found.before, PART as u64);
    assert!(found.text == "?".repeat(PART));
}

#[test]
fn it_starts_where_it_started_as_long_as_a_part_can_hold_it() {
    let line = "0123456789abcde\n";
    let (_dir, path) = file(line.repeat(PART / 16 * 2));
    let first = end(&path, PART / 2, None).unwrap();
    let mut file = File::options().append(true).open(&path).unwrap();
    let mut last = first.before;
    let mut moved = 0;
    for _ in 0..100 {
        file.write_all(line.repeat(256).as_bytes()).unwrap();
        let next = end(&path, PART / 2, Some(last)).unwrap();
        assert!(next.text.len() <= PART);
        moved += usize::from(next.before != last);
        last = next.before;
    }
    // 400 KB in windows that move by 128 KB each time.
    assert_eq!(moved, 3);
    // Somebody emptied it.
    file.set_len(5).unwrap();
    let next = end(&path, PART / 2, Some(last)).unwrap();
    assert_eq!((next.before, &*next.text), (0, "01234"));
}

#[test]
fn the_last_line_is_one_that_says_something() {
    assert_eq!(last_line("one\n  two  \n\n \t\n"), "two");
    assert_eq!(last_line(""), "");
    assert_eq!(last_line("\n\n"), "");
    assert_eq!(last_line(&"x".repeat(5000)).chars().count(), 201);
}
