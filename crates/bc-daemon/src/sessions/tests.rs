use super::*;
use bc_engine::{Engine, Key, Past, Session as Agent, Spec};
use bc_proto::Failure;
use std::cell::RefCell;
use std::io;
use std::sync::Arc;

const LONG: usize = 700 * 1024;

/// Has two sessions of 5,000 short pieces of text and then ten long ones. The second one breaks off.
struct Old(PathBuf);

impl Engine for Old {
    fn name(&self) -> &'static str {
        "old"
    }

    fn title(&self) -> &'static str {
        "Old"
    }

    fn shares(&self) -> bool {
        false
    }

    fn accounts(&self, _: &Path) -> Vec<bc_engine::Found> {
        vec![]
    }

    fn tell(&self, _: &Path, id: &str) -> io::Result<Option<(Past, Told)>> {
        let past = Past {
            id: id.into(),
            title: String::new(),
            folder: Some(self.0.clone()),
            last: 0,
            person: true,
            running: false,
            homes: vec![],
        };
        let sizes = std::iter::repeat_n(1, 5000).chain([LONG; 10]);
        let text = |(at, size)| {
            let text = "x".repeat(size);
            (at, Event::Append { key: Key(1), text })
        };
        let broken = (id == "2").then(|| Err(io::ErrorKind::UnexpectedEof.into()));
        let told = (0..).zip(sizes).map(text).map(Ok).chain(broken);
        Ok(Some((past, Box::new(told))))
    }

    fn session(&self, _: Spec) -> Result<Agent, Failure> {
        Err(Failure::NoSession)
    }
}

/// How many events and bytes came at once, while somebody had room for `room` more, and whether that was all.
fn parts(id: &str, room: usize) -> (Vec<(usize, usize)>, Option<bool>) {
    let folder = tempfile::tempdir().unwrap();
    let engines: Engines = Arc::new(vec![Box::new(Old(folder.path().into()))]);
    let parts = RefCell::new(vec![]);
    let over = read(&engines, folder.path(), id, |news| {
        if let News::Told(part, more) = news {
            let bytes = part.iter().map(|(_, event)| size(event)).sum();
            parts.borrow_mut().push((part.len(), bytes));
            if parts.borrow().len() <= room {
                more.send(()).unwrap();
            }
        }
    });
    (parts.into_inner(), over.map(|over| over.is_ok()))
}

#[test]
fn a_long_conversation_comes_in_small_parts() {
    let (parts, over) = parts("1", usize::MAX);
    assert_eq!(over, Some(true));
    let events: usize = parts.iter().map(|part| part.0).sum();
    let bytes: usize = parts.iter().map(|part| part.1).sum();
    assert_eq!((events, bytes), (5010, 5000 + 10 * LONG));
    for (events, bytes) in parts {
        assert!(events <= EVENTS && bytes < BYTES + LONG);
    }
}

#[test]
fn no_part_comes_before_there_is_room_and_none_when_nobody_wants_more() {
    let (parts, over) = parts("1", 3);
    assert_eq!((parts.len(), over), (4, None));
}

#[test]
fn a_conversation_that_breaks_off_is_an_error() {
    assert_eq!(parts("2", usize::MAX).1, Some(false));
}
