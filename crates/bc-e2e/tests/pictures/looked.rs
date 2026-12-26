//! What an agent looked at.

use super::*;
use std::time::{Duration, Instant};

pub const SMALL: &str = "R0lGODlhAQABAAAAACw=";

pub fn looks(t: &Transcript) -> Vec<&Look> {
    let albums = t.albums.iter();
    albums.flat_map(|album| &album.looks).collect()
}

pub fn ids(t: &Transcript) -> Vec<PictureId> {
    let kept = looks(t).into_iter().flat_map(|look| &look.kept);
    kept.map(|picture| picture.id).collect()
}

pub fn read(w: &mut Window, id: PictureId, small: bool) -> Result<Reply, CallError> {
    w.result(Call::Picture { id, small })
}

/// Another one for each `n`, of so many bytes.
pub fn jpeg(n: u8, bytes: usize) -> Vec<u8> {
    let mut file = vec![n; bytes];
    file[..3].copy_from_slice(b"\xff\xd8\xff");
    file
}

#[test]
fn the_pictures_of_a_call_outlive_the_daemon() {
    let mut home = Home::new(&format!(
        "in m1\nout begin\nout read\nout look text:before image/png:{PNG} image/svg+xml:PHN2Zz4= \
         text:after image/x:{JPEG} image/png:{PNG}\nout done\neof"
    ));
    let mut w = home.start();
    w.start(&home);
    let t = w.listed(1);
    let [_, call] = &t.page.items[..] else {
        panic!("{:?}", t.page.items)
    };
    let parts = call.parts.iter().enumerate();
    let said = parts.map(|(index, part)| match &part.picture {
        Some(look) => look
            .kept
            .as_ref()
            .map_or_else(Clone::clone, |p| p.bytes.to_string()),
        None => {
            let part = index as u32;
            let Reply::Body(text) = w.call(Call::Body {
                item: call.id,
                part,
            }) else {
                panic!()
            };
            text
        }
    });
    let said: Vec<_> = said.collect();
    let refused = "A picture of a kind that cannot be shown (image/svg+xml, 5 bytes).";
    assert_eq!(said, ["before", "8", refused, "after", "4", "8"]);
    let [album] = &t.albums[..] else {
        panic!("{:?}", t.albums)
    };
    assert_eq!(
        (album.item, album.call.as_deref()),
        (call.id, Some("Look at it"))
    );
    assert_eq!(album.turn.as_ref().unwrap().title.as_deref(), Some("m1"));
    let own: Vec<_> = call
        .parts
        .iter()
        .filter_map(|part| part.picture.clone())
        .collect();
    assert_eq!(album.looks, own);
    let all = ids(&t);
    let [png, jpeg, again] = all[..] else {
        panic!("{all:?}")
    };
    assert_eq!(png, again);
    let files = fs::read_dir(home.path("state/pictures")).unwrap();
    assert_eq!(files.count(), 2, "the same one is there once");
    // The first window that shows it hands over a small version, and every later look has that.
    assert_eq!(read(&mut w, png, true), Ok(Reply::Data(PNG.into())));
    let small = SMALL.to_owned();
    assert_eq!(w.call(Call::KeepSmall { id: png, small }), Reply::Done);
    home.stop(true);
    let mut w = home.start();
    assert_eq!(w.open(T), t);
    for (id, small, data) in [(png, false, PNG), (png, true, SMALL), (jpeg, true, JPEG)] {
        assert_eq!(read(&mut w, id, small), Ok(Reply::Data(data.into())));
    }
    // Somebody cleaned up, and wrote something into the other one.
    for (id, gone) in [(png, true), (jpeg, false)] {
        let path = home.path(&format!("state/pictures/{id}.seen"));
        match gone {
            true => fs::remove_file(path).unwrap(),
            false => fs::write(path, "\u{ff}").unwrap(),
        }
        let error = read(&mut w, id, false).unwrap_err();
        assert_eq!(error.message, "This picture is no longer there.");
        assert_eq!(error.code, ErrorCode::NotFound);
    }
    home.stop(true);
}

#[test]
fn two_windows_follow_the_same_list() {
    let look = |n: u8| {
        let file = BASE64_STANDARD.encode(jpeg(n, 2000));
        format!("gate {n}\nout look image/jpeg:{file}\n")
    };
    let script = [
        "in m1\nout begin\nout read\n",
        &look(1),
        &look(2),
        &look(3),
        "out done\neof",
    ];
    let mut home = Home::new(&script.concat());
    let mut one = home.start();
    one.start(&home);
    let mut two = home.window();
    let mut windows = [(one.open(T), one), (two.open(T), two)];
    for n in 1..=3 {
        home.gate(&n.to_string());
        for (t, w) in &mut windows {
            w.fold(t, |t| t.albums.len() == n);
        }
    }
    let [(first, mut one), (second, _)] = windows;
    assert_eq!(first.albums, second.albums);
    assert_eq!(one.ended().albums, first.albums);
    home.stop(true);
}

#[test]
fn a_file_that_is_only_named_is_read_once_and_only_if_it_is_one() {
    let mut home = Home::new("");
    let path = |name: &str| home.path(name).display().to_string();
    fs::write(path("shot.jpg"), jpeg(1, 5000)).unwrap();
    std::os::unix::fs::symlink(path("shot.jpg"), path("link.jpg")).unwrap();
    // It has holes, so that it takes no room.
    let large = fs::File::create(path("large.jpg")).unwrap();
    large.set_len(MAX_PICTURE_BYTES as u64 + 1).unwrap();
    let pipe = std::ffi::CString::new(path("pipe")).unwrap();
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    let _socket = std::os::unix::net::UnixListener::bind(path("socket")).unwrap();
    let names = [
        "shot.jpg",
        "link.jpg",
        "large.jpg",
        "pipe",
        "socket",
        "project",
        "none.png",
    ];
    let named = names.map(|name| format!(" named:{}", path(name)));
    let zero = " named:/dev/zero";
    home.write(
        "a/script",
        &format!(
            "in m1\nout begin\nout read\nout look{}{zero}\nout done\neof",
            named.concat()
        ),
    );
    let mut w = home.start();
    w.start(&home);
    let t = w.listed(1);
    fs::remove_file(home.path("shot.jpg")).unwrap();
    let said = looks(&t).into_iter().map(|look| match &look.kept {
        Ok(picture) => picture.bytes.to_string(),
        Err(why) => why.clone(),
    });
    let large = "The picture has more than 20 MB, which is the most that is kept.";
    let (gone, no_file) = ("The file is no longer there.", "This is not a file.");
    assert_eq!(
        said.collect::<Vec<_>>(),
        [
            "5000", "5000", large, no_file, no_file, no_file, gone, no_file
        ]
    );
    let first = looks(&t)[0];
    assert_eq!(
        first.file.as_deref(),
        Some(home.path("shot.jpg").to_str().unwrap())
    );
    let data = BASE64_STANDARD.encode(jpeg(1, 5000));
    assert_eq!(read(&mut w, ids(&t)[0], false), Ok(Reply::Data(data)));
    home.stop(true);
}

#[test]
fn what_is_too_long_to_read_leaves_words_in_its_place() {
    let mut home = Home::new(&format!(
        "in m1\nout begin\nout read\nout text\nout before\nlong 89128960\nout after\nout finish\n\
         out look image/png:{PNG}\nout done\neof"
    ));
    let mut w = home.start();
    w.start(&home);
    let t = w.listed(1);
    let said = "The agent sent 85.0 MB at once, and the most that can be read is 80 MB. What was in it is \
                missing here.";
    let contents: Vec<_> = t.page.items.iter().map(|item| &item.content).collect();
    assert_eq!(
        contents[1..3],
        [
            &Content::Text("beforeafter".into()),
            &Content::Notice(Notice::Said {
                warning: true,
                text: said.into(),
            }),
        ]
    );
    assert_eq!(contents.len(), 4, "the next line is read as ever");
    home.stop(true);
}

/// Decoding, hashing and writing twenty of the largest that Claude hands over.
#[test]
fn a_result_of_many_megabytes_holds_up_nobody_else() {
    let all = (0..20).map(|n| {
        let file = BASE64_STANDARD.encode(jpeg(n, 1_000_000));
        format!(" image/jpeg:{file}")
    });
    let all: String = all.collect();
    let mut home = Home::new(&format!(
        "in m1\nout begin\nout read\ngate go\nout look{all}\nout done\neof"
    ));
    home.write(
        "b/script",
        "in other\nout begin\nout read\nout text\ngate end\nout finish\nout done\neof",
    );
    let mut w = home.start();
    w.start(&home);
    let mut watcher = home.window();
    let mut t = watcher.open(T);
    let project = w.project(&home);
    let other = w.call(Call::Start {
        request: RequestId::from_u128(6),
        project,
        config: config(2),
        was: Prompt::default(),
        prompt: "other".into(),
        worktree: false,
    });
    let Reply::Thread(other) = other else {
        panic!()
    };
    let mut second = w.open(other);
    w.fold(&mut second, |t| t.page.items.len() == 2);
    let waiting = std::thread::spawn(move || {
        watcher.fold(&mut t, |t| !t.albums.is_empty());
        t
    });
    home.gate("go");
    let (mut turns, mut longest) = (0, Duration::ZERO);
    while !waiting.is_finished() {
        let start = Instant::now();
        w.call(Call::Seen {
            thread: other,
            turn: second.page.turns[0].id,
        });
        longest = longest.max(start.elapsed());
        turns += 1;
    }
    println!("{turns} round trips meanwhile, the longest took {longest:?}");
    // One that waits for all of it is one or two.
    assert!(turns > 20, "{turns}");
    assert_eq!(ids(&waiting.join().unwrap()).len(), 20);
    home.gate("end");
    w.fold(&mut second, |t| t.page.turns[0].end.is_some());
    w.ended();
    home.stop(true);
}

#[test]
fn a_daemon_that_dies_while_it_writes_leaves_no_half_of_a_picture() {
    let all = (0..20).map(|n| {
        let file = BASE64_STANDARD.encode(jpeg(n, 400_000));
        format!(" image/jpeg:{file}")
    });
    let all: String = all.collect();
    for after in [1, 5, 12] {
        let mut home = Home::new(&format!(
            "in m1\nout begin\nout read\nout look{all}\nout done\neof"
        ));
        let mut w = home.start();
        w.start(&home);
        let dir = home.path("state/pictures");
        let whole = |entry: &fs::DirEntry| entry.path().extension().is_some_and(|e| e == "seen");
        let count = || Some(fs::read_dir(&dir).ok()?.flatten().filter(whole).count());
        until(WAIT, || count().filter(|n| *n >= after));
        home.kill();
        let agent = home.agent_pid("pid-a");
        until(WAIT, || gone(agent).then_some(()));
        for entry in fs::read_dir(&dir).unwrap().flatten().filter(whole) {
            assert_eq!(entry.metadata().unwrap().len(), 400_000);
        }
        home.write("a/script", "in m2\nout begin\nout read\nout done\neof");
        let mut w = home.start();
        assert!(fs::read_dir(&dir).unwrap().flatten().all(|e| whole(&e)));
        let t = w.open(T);
        // Nobody hears of a picture before it is there.
        for id in ids(&t) {
            assert!(read(&mut w, id, false).is_ok());
        }
        assert_eq!(w.call(send(2, 1)), Reply::Done);
        w.ended();
        home.stop(true);
    }
}
