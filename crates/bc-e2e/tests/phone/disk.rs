//! A disk that is full. Whoever only looks writes nothing.

use super::access::{DONE, open};
use super::*;
use std::process::Command;

const NAME: &str = "phone::disk::a_phone_that_looks_at_a_full_disk_ends_nothing";
const INSIDE: &str = "BATTLECRUISER_TEST_SMALL_DISK";

/// `/tmp` is a disk of 4 MB for this program, and stays what it is for everybody else.
fn on_a_small_disk(program: &Path) -> Command {
    let mut command = Command::new("unshare");
    command.args(["--map-root-user", "--mount", "sh", "-c"]);
    command.arg("mount -t tmpfs -o size=4m tmpfs /tmp && exec \"$@\"");
    command.arg("sh").arg(program);
    command
}

#[test]
fn a_phone_that_looks_at_a_full_disk_ends_nothing() {
    if std::env::var_os(INSIDE).is_some() {
        return look();
    }
    let probe = on_a_small_disk(Path::new("true")).output();
    if !probe.is_ok_and(|probe| probe.status.success()) {
        eprintln!("SKIPPED: this machine does not let a test have a disk of its own");
        return;
    }
    let mut inside = on_a_small_disk(&std::env::current_exe().unwrap());
    inside
        .args(["--exact", NAME, "--nocapture"])
        .env(INSIDE, "1");
    let out = inside.output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    let wrong = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}{wrong}");
    assert!(said.contains("1 passed"), "{said}");
}

fn look() {
    let (mut home, mut window, site) = open(DONE);
    // The second one never came while there was room to write that down.
    let both = [site.pair(&mut window), site.pair(&mut window)];
    // A visit that ends in the millisecond of the pairing looks like none.
    loop {
        site.talk(&both[0]).call(Call::Watch);
        let first = phones(&mut window, |now| !now.paired[0].here)
            .paired
            .remove(0);
        if first.seen > first.paired {
            break;
        }
    }
    let mut fill = fs::File::create(home.path("fill")).unwrap();
    while fill.write_all(&[0; 4096]).is_ok() {}
    for _ in 0..200 {
        for pass in &both {
            let shell = site.talk(pass).call(Call::Watch);
            assert!(matches!(shell, Reply::Shell(_)));
        }
    }
    let seen = |phones: Phones| phones.paired.iter().map(|p| p.seen).collect::<Vec<_>>();
    let last = phones(&mut window, |now| now.paired.iter().all(|p| !p.here));
    assert!(last.paired.iter().all(|p| p.seen > p.paired));

    fs::remove_file(home.path("fill")).unwrap();
    drop(fill);
    let title = "There is room again".into();
    assert_eq!(window.call(Call::Rename { thread: T, title }), Reply::Done);
    home.stop(true);
    let mut window = home.start();
    assert_eq!(seen(phones(&mut window, |_| true)), seen(last));
    home.stop(true);
}
