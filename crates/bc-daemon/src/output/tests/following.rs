use super::*;
use crate::core::{Client, Input};
use crate::hub::Incoming;
use crate::output::Outputs;
use crate::output::follow::{BLIND, Followed, GAP, sees_all};
use crate::output::held::MOST;
use bc_proto::{Follow, ItemId, Printed};
use rustix::fs::inotify::{self, WatchFlags};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};

const ME: Client = 1;

fn whole(item: i64) -> Follow {
    Follow {
        item: ItemId(item),
        whole: true,
    }
}

fn last(item: i64) -> Follow {
    Follow {
        whole: false,
        ..whole(item)
    }
}

/// The clock of these tests stands still while anything is left to do, and then jumps to the next thing.
struct Trial {
    outputs: Outputs,
    news: mpsc::Receiver<Incoming>,
    queued: Arc<AtomicUsize>,
    /// What a client has.
    text: String,
}

impl Trial {
    fn new() -> Self {
        let (hub, news) = mpsc::channel(1024);
        Self {
            outputs: Outputs::new(hub, Handle::current()),
            news,
            queued: Arc::default(),
            text: String::new(),
        }
    }

    fn follow(&mut self, client: Client, of: Follow, path: &Path) {
        let path = path.to_str().unwrap().into();
        self.outputs.follow(client, of, path, self.queued.clone());
    }

    fn keep(&self, item: i64, path: &Path) {
        let path = path.to_str().unwrap().into();
        self.outputs.keep(ItemId(item), path);
    }

    fn hold(&mut self, item: i64, path: &Path) {
        let path = path.to_str().unwrap().into();
        self.outputs.hold(ItemId(item), path);
    }

    async fn kept(&mut self) -> (i64, Option<Tail>) {
        match self.news.recv().await.unwrap().input {
            Input::Read(item, tail) => (item.0, tail),
            _ => panic!("no end"),
        }
    }

    async fn next(&mut self) -> (Client, Printed) {
        match self.news.recv().await.unwrap().input {
            Input::Printed(client, news) => (client, news),
            _ => panic!("no output"),
        }
    }

    /// The text once the next news is in it, and what is above it.
    async fn text(&mut self) -> (u64, &str) {
        let (_, news) = self.next().await;
        self.text.truncate(news.keep as usize);
        self.text.push_str(&news.text);
        assert!(self.text.len() <= PART);
        (news.before, &self.text)
    }

    async fn until(&mut self, end: &str) {
        while !self.text.ends_with(end) {
            self.text().await;
        }
    }

    /// Nothing comes for a long time.
    async fn is_quiet(&mut self) -> bool {
        timeout(100 * BLIND, self.next()).await.is_err()
    }
}

fn append(path: &Path, text: &str) {
    let mut file = File::options().append(true).open(path).unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

/// Whether somebody opened or read a file.
struct Reads(rustix::fd::OwnedFd);

impl Reads {
    fn of(path: &Path, what: WatchFlags) -> Self {
        let fd = inotify::init(inotify::CreateFlags::NONBLOCK).unwrap();
        inotify::add_watch(&fd, path, what).unwrap();
        Self(fd)
    }

    /// Since the last time.
    fn any(&self) -> bool {
        rustix::io::read(&self.0, &mut [0; 65536]).is_ok()
    }
}

#[tokio::test(start_paused = true)]
async fn it_brings_what_is_there_and_then_what_is_new() {
    let (_dir, path) = file("one\n");
    let mut trial = Trial::new();
    trial.follow(ME, whole(7), &path);
    assert_eq!(trial.text().await, (0, "one\n"));
    append(&path, "tw");
    let (client, news) = trial.next().await;
    let what = (client, news.of, news.keep, &*news.text);
    assert_eq!(what, (ME, whole(7), 4, "tw"));
    trial.text.push_str("tw");
    append(&path, "o\n10%\r");
    trial.until("two\n10%").await;
    append(&path, "\x1b[2Kdone\n");
    trial.until("two\ndone\n").await;
    assert_eq!(trial.text, "one\ntwo\ndone\n");
}

#[tokio::test(start_paused = true)]
async fn the_last_line_comes_only_when_it_is_another_one() {
    let (_dir, path) = file("one\n");
    let mut trial = Trial::new();
    trial.follow(ME, last(7), &path);
    assert_eq!(trial.text().await, (0, "one"));
    append(&path, "\n\none\n");
    assert!(trial.is_quiet().await);
    append(&path, "two\n");
    assert_eq!(trial.text().await, (0, "two"));
}

#[tokio::test(start_paused = true)]
async fn nobody_reads_when_nothing_changes_or_nobody_looks() {
    let (_dir, path) = file("one\n");
    let reads = Reads::of(&path, WatchFlags::OPEN | WatchFlags::ACCESS);
    let mut trial = Trial::new();
    append(&path, "two\n");
    assert!(reads.any(), "the test itself");
    assert!(trial.is_quiet().await);
    assert!(!reads.any());

    trial.follow(ME, whole(7), &path);
    trial.until("two\n").await;
    sleep(2 * GAP).await;
    assert!(reads.any());
    assert!(trial.is_quiet().await);
    assert!(!reads.any());

    let ends: [fn(&mut Outputs); 2] = [|all| all.unfollow(ME, whole(7)), |all| all.gone(ME)];
    for end in ends {
        trial.text.clear();
        trial.follow(ME, whole(7), &path);
        append(&path, "three\n");
        trial.until("three\n").await;
        end(&mut trial.outputs);
        sleep(2 * GAP).await;
        while trial.news.try_recv().is_ok() {}
        append(&path, "four\n");
        assert!(reads.any(), "the test itself");
        assert!(trial.is_quiet().await);
        assert!(!reads.any());
    }
}

#[tokio::test(start_paused = true)]
async fn a_fast_writer_is_collected() {
    let (_dir, path) = file("");
    let mut trial = Trial::new();
    trial.follow(ME, whole(7), &path);
    trial.next().await;
    let line = format!("{}\n", "x".repeat(99));
    let writer = tokio::spawn(async move {
        for _ in 0..10_000 {
            append(&path, &line);
            sleep(std::time::Duration::from_millis(1)).await;
        }
        append(&path, "over\n");
    });
    let began = Instant::now();
    let (mut updates, mut sent) = (0, 0);
    while !trial.text.ends_with("over\n") {
        let (_, news) = trial.next().await;
        updates += 1;
        sent += news.text.len();
        trial.text.truncate(news.keep as usize);
        trial.text.push_str(&news.text);
        assert!(trial.text.len() <= PART);
    }
    writer.await.unwrap();
    let seconds = began.elapsed().as_secs() as usize;
    assert!((10..20).contains(&seconds));
    assert!(updates <= 5 * (seconds + 1), "{updates}");
    // 1 MB was written, and the start of the text moved now and then.
    assert!(sent < 4_000_000, "{sent}");
}

#[tokio::test(start_paused = true)]
async fn it_waits_for_a_window_that_does_not_read() {
    let (_dir, path) = file("one\n");
    let mut trial = Trial::new();
    trial.follow(ME, whole(7), &path);
    trial.until("one\n").await;
    trial.queued.store(PART, Relaxed);
    append(&path, "two\n");
    assert!(trial.is_quiet().await);
    append(&path, "three\n");
    trial.queued.store(0, Relaxed);
    assert_eq!(trial.text().await, (0, "one\ntwo\nthree\n"));
}

#[tokio::test(start_paused = true)]
async fn the_file_can_come_later_and_be_another_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("b1.output");
    let mut trial = Trial::new();
    trial.follow(ME, whole(7), &path);
    assert_eq!(trial.text().await, (0, ""));
    let began = Instant::now();
    fs::write(&path, "one\n").unwrap();
    trial.until("one\n").await;
    assert!(began.elapsed() < BLIND, "the kernel tells of it");
    // Emptied, and longer than before by the next look.
    fs::write(&path, "another one\n").unwrap();
    trial.until("another one\n").await;
    assert_eq!(trial.text, "another one\n");
    let other = dir.path().join("other");
    fs::write(&other, "a third\n").unwrap();
    fs::rename(&other, &path).unwrap();
    trial.until("third\n").await;
    append(&path, "goes on\n");
    trial.until("goes on\n").await;
    assert_eq!(trial.text, "a third\ngoes on\n");
    // What it had stays.
    fs::remove_file(&path).unwrap();
    while !trial.next().await.1.gone {}
    assert!(trial.is_quiet().await);
    fs::write(&path, "").unwrap();
    assert_eq!(trial.text().await, (0, ""));
    append(&path, "back\n");
    trial.until("back\n").await;
}

#[tokio::test(start_paused = true)]
async fn it_looks_again_by_itself_where_another_machine_can_write() {
    let (ext4, tmpfs, btrfs, xfs, overlay) =
        (0xEF53, 0x0102_1994, 0x9123_683E, 0x5846_5342, 0x794C_7630);
    assert!([ext4, tmpfs, btrfs, xfs, overlay].into_iter().all(sees_all));
    let (nfs, cifs, fuse, nine_p) = (0x6969, 0xFF53_4D42, 0x6573_5546, 0x0102_1997);
    assert!(![nfs, cifs, fuse, nine_p].into_iter().any(sees_all));

    let (_dir, path) = file("one\n");
    let mut file = Followed::new(whole(7), path);
    file.look();
    assert!(timeout(100 * BLIND, file.changed()).await.is_err());
    file.watch.as_mut().unwrap().sees_all = false;
    let began = Instant::now();
    timeout(2 * BLIND, file.changed()).await.unwrap();
    assert_eq!(began.elapsed(), BLIND);
}

#[tokio::test(start_paused = true)]
async fn without_a_word_from_the_kernel_it_looks_once_a_second() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("tasks");
    let path = folder.join("b1.output");
    let mut trial = Trial::new();
    trial.follow(ME, whole(7), &path);
    assert_eq!(trial.text().await, (0, ""));
    assert!(trial.is_quiet().await);
    // Nobody can watch a folder that is not there.
    fs::create_dir(&folder).unwrap();
    fs::write(&path, "one\n").unwrap();
    let began = Instant::now();
    trial.until("one\n").await;
    assert!(began.elapsed() <= BLIND + GAP);
}

#[tokio::test(start_paused = true)]
async fn what_cannot_be_read_holds_up_nobody_else() {
    let (_dir, path) = file("one\n");
    let mut trial = Trial::new();
    // A look at this one does not come back.
    let hangs = trial.outputs.look_at(ItemId(7)).lock_owned().await;
    for _ in 0..1000 {
        trial.follow(ME, whole(7), &path);
        trial.follow(2, last(7), &path);
    }
    assert!(trial.is_quiet().await);
    trial.follow(ME, whole(8), &path);
    assert_eq!(trial.text().await, (0, "one\n"));
    drop(hangs);
    trial.next().await;
    trial.next().await;
    assert!(trial.is_quiet().await);
}

#[tokio::test(start_paused = true)]
async fn two_windows_have_the_same() {
    let (_dir, path) = file("one\n");
    let mut trial = Trial::new();
    trial.follow(ME, whole(7), &path);
    trial.follow(2, whole(7), &path);
    let mut texts = [String::new(), String::new()];
    append(&path, "two\n");
    while texts.iter().any(|text| text != "one\ntwo\n") {
        let (client, news) = trial.next().await;
        let text = &mut texts[client as usize - 1];
        text.truncate(news.keep as usize);
        text.push_str(&news.text);
    }
}

#[tokio::test(start_paused = true)]
async fn what_is_over_is_read_once_for_the_daemon() {
    let (dir, path) = file("one\ntwo\n\n[exited with code 0]\n");
    let mut trial = Trial::new();
    trial.keep(7, &path);
    trial.keep(8, &dir.path().join("gone"));
    let mut found = [trial.kept().await, trial.kept().await];
    found.sort_by_key(|(item, _)| *item);
    let text = "one\ntwo\n".into();
    let tail = Tail {
        text,
        ..Tail::default()
    };
    assert_eq!(found, [(7, Some(tail)), (8, None)]);
}

/// How often this program has the file open.
fn open_here(path: &Path) -> usize {
    let all = fs::read_dir("/proc/self/fd").unwrap();
    let all = all.filter_map(|fd| fs::read_link(fd.unwrap().path()).ok());
    all.filter(|open| open == path).count()
}

#[tokio::test(start_paused = true)]
async fn a_file_that_the_agent_deletes_is_read_all_the_same() {
    let (_dir, path) = file("one\n");
    let reads = Reads::of(&path, WatchFlags::ACCESS);
    let mut trial = Trial::new();
    trial.hold(7, &path);
    trial.hold(7, &path);
    sleep(GAP).await;
    assert_eq!(open_here(&path), 1);
    let mut writes = File::options().append(true).open(&path).unwrap();
    writes.write_all(b"two\n").unwrap();
    assert!(!reads.any(), "nobody looks");
    fs::remove_file(&path).unwrap();
    writes.write_all(b"three\n").unwrap();
    trial.keep(7, &path);
    let (_, tail) = trial.kept().await;
    let tail = tail.unwrap();
    assert_eq!((&*tail.text, tail.gone), ("one\ntwo\nthree\n", true));
    // Another file is not the one that it has.
    trial.keep(7, &path.with_extension("other"));
    assert_eq!(trial.kept().await, (7, None));
}

#[tokio::test(start_paused = true)]
async fn only_so_many_files_are_read_at_once() {
    let (_dir, path) = file("one\n");
    let mut trial = Trial::new();
    // As long as these hang.
    let few = trial.outputs.keeping.clone();
    let hang = few.acquire_many(16).await.unwrap();
    trial.hold(7, &path);
    trial.keep(7, &path);
    trial.keep(8, &path);
    assert!(timeout(BLIND, trial.kept()).await.is_err());
    assert_eq!(open_here(&path), 0);
    drop(hang);
    assert!(trial.kept().await.1.is_some() && trial.kept().await.1.is_some());
}

#[tokio::test(start_paused = true)]
async fn only_so_many_files_are_open_and_only_as_long_as_they_have_to() {
    let (dir, path) = file("one\n");
    let mut trial = Trial::new();
    for item in 0..1000 {
        trial.hold(item, &path);
    }
    sleep(GAP).await;
    assert_eq!(open_here(&path), MOST);
    for item in 1..1000 {
        trial.outputs.let_go(ItemId(item));
    }
    assert_eq!(open_here(&path), 1);
    let other = dir.path().join("other");
    fs::write(&other, "two\n").unwrap();
    trial.hold(0, &other);
    sleep(GAP).await;
    assert_eq!((open_here(&path), open_here(&other)), (0, 1));

    // Whoever writes to a pipe goes on when somebody opens it.
    let pipe = dir.path().join("pipe");
    let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
    rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, mode).unwrap();
    trial.hold(1, &pipe);
    sleep(GAP).await;
    assert_eq!(open_here(&pipe), 0);
}

#[tokio::test(start_paused = true)]
async fn an_open_file_goes_to_the_next_daemon() {
    let (dir, path) = file("one\n");
    let mut before = Trial::new();
    before.hold(7, &path);
    before.hold(8, &dir.path().join("missing"));
    sleep(GAP).await;
    let left = before.outputs.left();
    drop(before);
    fs::remove_file(&path).unwrap();
    let mut after = Trial::new();
    assert_eq!(left.len(), 1);
    for left in left {
        after.outputs.take(left);
    }
    // It is told again of all that runs.
    after.hold(7, &path);
    after.keep(7, &path);
    assert_eq!(after.kept().await.1.unwrap().text, "one\n");
}
