pub mod looked;

use super::support::*;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_proto::*;
use std::fs;
use std::io::BufRead as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;

pub const PNG: &str = "iVBORw0KGgo=";
const JPEG: &str = "/9j/AA==";

fn message(n: u128, prompt: &Prompt) -> Call {
    Call::Send {
        by: None,
        thread: T,
        request: RequestId::from_u128(n),
        account: AccountId(1),
        was: Prompt::default(),
        prompt: prompt.clone(),
    }
}

#[test]
fn pictures_survive_restart_and_a_missing_file_returns_the_whole_message() {
    let mut home = Home::new(&format!(
        "in image/jpeg {JPEG}, image/png {PNG}, compare\nout begin\nout read\nout done\neof"
    ));
    let mut cmd = home.command();
    unsafe {
        cmd.pre_exec(|| {
            libc::umask(0);
            Ok(())
        });
    }
    let mut w = home.spawn(cmd);
    let png = w.keep(PNG, None);
    let jpeg = w.keep(JPEG, Some(PNG));
    let dir = home.path("state/pictures");
    assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    for file in fs::read_dir(&dir).unwrap() {
        assert_eq!(
            file.unwrap().metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let project = w.project(&home);
    let first = Prompt {
        text: "compare".into(),
        pictures: vec![jpeg, png],
    };
    assert_eq!(
        w.call(Call::Start {
            project,
            request: RequestId::from_u128(1),
            config: config(1),
            was: Prompt::default(),
            prompt: first.clone(),
            worktree: false,
            approach: None,
        }),
        Reply::Thread(T)
    );
    let t = w.listed(1);
    assert_eq!(t.page.items[0].content, Content::User(first));
    assert!(t.live.pending.is_empty());
    let place = Place::Thread(T);
    let draft = Draft::from(Prompt {
        text: String::new(),
        pictures: vec![png],
    });
    assert_eq!(
        w.call(Call::SaveDraft {
            place,
            was: Prompt::default(),
            prompt: draft.clone(),
        }),
        Reply::Done
    );
    home.stop(true);

    home.write("a/script", "in m3\nout begin\nout read\nout done\neof");
    let gate = fs::File::create(home.path("a/gate")).unwrap();
    gate.lock().unwrap();
    let mut w = home.start();
    assert_eq!(w.open(T), t);
    assert_eq!(w.call(Call::Draft { place }), Reply::Draft(draft));
    for (picture, small, data) in [(jpeg, false, JPEG), (jpeg, true, PNG), (png, false, PNG)] {
        assert_eq!(
            w.call(Call::Picture {
                id: picture.id,
                small
            }),
            Reply::Data(data.into())
        );
    }
    fs::remove_file(dir.join(jpeg.id.to_string())).unwrap();
    let missing = Prompt {
        text: "private question".into(),
        pictures: vec![png, jpeg],
    };
    assert_eq!(w.call(message(2, &missing)), Reply::Done);
    assert_eq!(w.call(send(3, 1)), Reply::Done);
    gate.unlock().unwrap();
    let t = w.ended();
    assert_eq!(t.page.items.len(), 2);
    assert_eq!(t.page.items[1].content, Content::User("m3".into()));
    assert_eq!(
        t.page.turns[1].end.as_ref().unwrap().outcome,
        Outcome::Completed
    );
    assert_eq!(
        t.live.pending,
        [Pending {
            request: RequestId::from_u128(2),
            prompt: missing.clone(),
            state: PendingState::NotSent,
        }]
    );

    assert_eq!(w.call(message(4, &missing)), Reply::Done);
    let last = w.ended();
    assert_eq!(
        last.page.turns[2].end.as_ref().unwrap().outcome,
        Outcome::Stopped
    );
    assert_eq!(last.page.items, t.page.items);
    assert_eq!(last.live.pending.len(), 2);
    assert_eq!(last.live.pending[1].state, PendingState::NotSent);
    assert_eq!(last.live.pending[1].prompt, missing);
    home.stop(true);
    let log = home.read("log");
    assert!(log.contains("No such file or directory"), "{log}");
    assert!(!log.contains(&missing.text));
}

#[test]
fn the_largest_picture_leaves_room_for_updates_to_the_same_window() {
    let mut home = Home::new("");
    let mut w = home.start();
    let mut other = home.window();
    let place = Place::NewIn(other.project(&home));
    w.call(Call::Watch);
    let mut bytes = vec![0x5a; MAX_PICTURE_BYTES];
    bytes[..6].copy_from_slice(b"GIF89a");
    let data = BASE64_STANDARD.encode(bytes);
    let picture = w.keep(&data, Some(PNG));
    assert_eq!(picture.bytes, MAX_PICTURE_BYTES as u64);
    assert_eq!(
        w.call(Call::Picture {
            id: picture.id,
            small: true
        }),
        Reply::Data(PNG.into())
    );

    w.request(Call::Picture {
        id: picture.id,
        small: false,
    });
    // The reply has started, but cannot fit in the socket until this window reads.
    assert!(until(WAIT, || w.reader.fill_buf().ok().map(<[u8]>::len)) > 0);
    for (before, after) in [("", "a"), ("a", "ab")] {
        assert_eq!(
            other.call(Call::SaveDraft {
                place,
                was: before.into(),
                prompt: after.into(),
            }),
            Reply::Done
        );
    }
    let ServerMsg::Reply {
        result: Ok(Reply::Data(received)),
        ..
    } = w.message()
    else {
        panic!("missing picture")
    };
    assert!(received == data);
    for prompt in ["a", "ab"] {
        assert_eq!(
            w.message(),
            ServerMsg::Draft {
                place,
                prompt: prompt.into()
            }
        );
    }
    assert_eq!(w.call(Call::Draft { place }), Reply::Draft("ab".into()));
    home.stop(true);
}

#[test]
fn picture_reads_hold_the_agents_place_in_line_without_holding_other_threads() {
    let mut bytes = vec![0xa5; 1024 * 1024];
    bytes[..3].copy_from_slice(b"\xff\xd8\xff");
    let data = BASE64_STANDARD.encode(&bytes);
    let line = format!("in image/jpeg {data}, look");
    let mut home = Home::new(&format!(
        "in m1\nout begin\nout read\nout ask\n{line}\nin m3\n{line}\nin answer\n{line}\nin interrupt\n\
         out read\nout read\nout read\nout read\nout done\neof"
    ));
    home.write("b/script", "in other\nout begin\nout read\nout done\neof");
    let mut w = home.start();
    w.start(&home);
    let mut t = w.open(T);
    w.fold(&mut t, |t| !t.live.asks.is_empty());
    let picture = w.keep(&data, None);
    let prompt = Prompt {
        text: "look".into(),
        pictures: vec![picture],
    };

    // A pipe lets the test know exactly when the agent task is waiting for bytes.
    let path = home.path(&format!("state/pictures/{}", picture.id));
    fs::remove_file(&path).unwrap();
    let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    assert_eq!(w.call(message(2, &prompt)), Reply::Done);
    let writer = until(WAIT, || {
        fs::File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .ok()
    });
    assert_eq!(w.call(send(3, 1)), Reply::Done);
    assert_eq!(w.call(message(4, &prompt)), Reply::Done);
    assert_eq!(
        w.call(Call::Answer {
            thread: T,
            ask: t.live.asks[0].id,
            answer: Answer::Deny
        }),
        Reply::Done
    );
    assert_eq!(w.call(message(5, &prompt)), Reply::Done);
    assert_eq!(
        w.call(Call::Stop {
            thread: T,
            force: false
        }),
        Reply::Done
    );
    assert_eq!(w.open(T).live.pending.len(), 4);

    let mut other = home.window();
    let project = other.project(&home);
    let Reply::Thread(id) = other.call(Call::Start {
        request: RequestId::from_u128(6),
        project,
        config: config(2),
        was: Prompt::default(),
        prompt: "other".into(),
        worktree: false,
        approach: None,
    }) else {
        panic!()
    };
    let mut second = other.open(id);
    other.fold(&mut second, |t| t.page.turns[0].end.is_some());
    assert_eq!(second.page.items[0].content, Content::User("other".into()));

    fs::write(&path, &bytes).unwrap();
    fs::remove_file(&path).unwrap();
    fs::write(path, bytes).unwrap();
    drop(writer);
    let t = w.ended();
    assert_eq!(
        t.page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Completed
    );
    assert!(t.live.pending.is_empty());
    let items = t
        .page
        .items
        .into_iter()
        .map(|i| i.content)
        .collect::<Vec<_>>();
    assert_eq!(
        items,
        [
            Content::User("m1".into()),
            Content::User(prompt.clone()),
            Content::User("m3".into()),
            Content::User(prompt.clone()),
            Content::User(prompt),
        ]
    );
    home.stop(true);
}
