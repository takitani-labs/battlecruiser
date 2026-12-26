use super::*;
use bc_engine::{NewPart, NewPicture, rows};
use bc_proto::{Content, Status};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

/// Long enough for any machine. Only a test that fails waits for all of it.
const LONG: Duration = Duration::from_secs(20);

/// A word that comes from another task on the thread that calls this, so as soon as that thread has time for one.
fn word_of_another() -> Receiver<()> {
    let (tell, told) = channel();
    tokio::spawn(async move { tell.send(()) });
    told
}

struct Waits(Receiver<()>);

impl Protocol for Waits {
    fn open(&mut self, _: &mut Cx) {}
    fn command(&mut self, _: Command, _: &mut Cx) {}
    fn save(&self) -> serde_json::Result<Value> {
        unreachable!()
    }
    fn line(&mut self, _: &[u8], cx: &mut Cx) {
        cx.lines.push(format!("{:?}", self.0.recv_timeout(LONG)));
    }
}

#[tokio::test]
async fn reading_a_long_line_holds_up_no_other_agent() {
    let protocol = Box::new(Waits(word_of_another()));
    let mut line = vec![b'x'; LONG_LINE + 1];
    let (_, cx) = hear(protocol, &mut line, Cx::default()).await;
    assert_eq!(cx.lines, ["Ok(())"]);
}

#[tokio::test]
async fn keeping_a_picture_holds_up_no_other_agent() {
    let home = tempfile::tempdir().unwrap();
    let store = Arc::new(Pictures::new(home.path().join("pictures")));
    let mut parts: Vec<NewPart> = vec![];
    let sent = NewPicture::Sent {
        base64: "/9j/".into(),
        media_type: String::new(),
        file: None,
        original: None,
    };
    rows::add_picture(&mut parts, sent);
    let mut cx = Cx::default();
    cx.events.push(Event::Item {
        key: Key(1),
        parent: None,
        status: Status::Done,
        content: Content::Text(String::new()),
        parts: Some(parts),
    });
    // Another one writes until the word comes.
    let (word, pictures) = (word_of_another(), store.clone());
    let (begin, begun) = channel();
    let writer = thread::spawn(move || {
        let _one = pictures.alone();
        begin.send(()).unwrap();
        word.recv_timeout(LONG)
    });
    begun.recv().unwrap();
    let cx = keep(&store, cx).await;
    assert_eq!(writer.join().unwrap(), Ok(()));
    let [Event::Item { parts, .. }] = &cx.events[..] else {
        panic!()
    };
    let picture = &parts.as_ref().unwrap()[0].picture;
    assert!(matches!(picture, Some(NewPicture::Kept(look)) if look.kept.is_ok()));
}
