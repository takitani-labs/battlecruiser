use super::*;
use crate::link::{Down, Event};
use crate::store::next_call;
use bc_proto::{CallError, ErrorCode, MAX_PICTURE_BYTES, Reply, Shell};
use gpui::{AppContext as _, Entity, TestAppContext};
use smol::channel::Receiver;
use smol::future::{block_on, poll_once};

const LARGE: u64 = 17_000_000;

fn setup(cx: &mut TestAppContext) -> (Entity<Store>, Receiver<Vec<u8>>) {
    let mut sent = None;
    let store = cx.new(|cx| {
        let (store, calls) = Store::fake(Shell::default(), cx);
        sent = Some(calls);
        store
    });
    (store, sent.unwrap())
}

fn picture(n: u8, bytes: u64) -> Picture {
    Picture {
        id: PictureId([n; 32]),
        width: 1,
        height: 1,
        bytes,
    }
}

fn ask(
    store: &Entity<Store>,
    picture: Picture,
    small: bool,
    cx: &mut TestAppContext,
) -> impl Future<Output = Answered> + Send + use<> {
    store.update(cx, |store, _| store.picture(picture, small))
}

/// The number of the call, and of the picture that it asks for.
fn asked(sent: &Receiver<Vec<u8>>) -> (u64, u8) {
    match next_call(sent) {
        (call, Call::Picture { id, .. }) => (call, id.0[0]),
        other => panic!("{other:?}"),
    }
}

fn answer(store: &Entity<Store>, call: u64, cx: &mut TestAppContext) {
    let result = Ok(Reply::Data(call.to_string()));
    store.update(cx, |store, cx| store.reply(call, result, cx));
}

#[gpui::test]
fn no_more_is_asked_for_at_once_than_a_connection_holds(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let most = MAX_PICTURE_BYTES as u64;
    // The last one lies.
    let mut sizes = vec![LARGE; 24];
    sizes.extend([most, most, 1, 100_000, most, 3_000_000, u64::MAX]);
    sizes.extend([400_000; 200]);
    let answers: Vec<_> = (0u8..)
        .zip(&sizes)
        .map(|(n, bytes)| ask(&store, picture(n, *bytes), true, cx))
        .collect();
    let mut coming: Vec<(u64, u8)> = vec![];
    let mut together = 0;
    for n in 0..sizes.len() {
        while !sent.is_empty() {
            coming.push(asked(&sent));
        }
        let lines = |of: &(u64, u8)| u128::from(sizes[usize::from(of.1)]) * 4 / 3;
        let bytes: u128 = coming.iter().map(lines).sum();
        assert!(
            coming.len() == 1 || bytes <= MAX_QUEUED as u128 / 2,
            "{bytes} bytes in {} pictures",
            coming.len()
        );
        together = together.max(coming.len());
        // They come in the order in which somebody asked for them.
        let (call, first) = coming.remove(0);
        assert_eq!(usize::from(first), n);
        answer(&store, call, cx);
    }
    assert!(together > 50, "{together}");
    for answer in answers {
        assert!(matches!(block_on(poll_once(answer)), Some(Ok(_))));
    }
}

#[gpui::test]
fn one_that_nobody_waits_for_still_comes_or_is_never_asked_for(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let first = ask(&store, picture(1, LARGE), true, cx);
    let second = ask(&store, picture(2, LARGE), true, cx);
    let _third = ask(&store, picture(3, LARGE), true, cx);
    let (call, n) = asked(&sent);
    assert_eq!(n, 1);
    drop((first, second));
    let _fourth = ask(&store, picture(4, LARGE), true, cx);
    assert!(sent.is_empty(), "the first one is still on its way");
    let gone = CallError {
        code: ErrorCode::NotFound,
        message: "gone".into(),
    };
    store.update(cx, |store, cx| store.reply(call, Err(gone), cx));
    assert_eq!(asked(&sent).1, 3);
    assert!(sent.is_empty());
}

#[gpui::test]
fn the_picture_that_is_looked_at_does_not_wait_for_a_list(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let _list: Vec<_> = (0..9)
        .map(|n| ask(&store, picture(n, LARGE), true, cx))
        .collect();
    let _viewer = ask(&store, picture(100, LARGE), false, cx);
    let (call, n) = asked(&sent);
    assert_eq!(n, 0);
    answer(&store, call, cx);
    assert_eq!(asked(&sent).1, 100);
}

#[gpui::test]
fn a_new_connection_begins_with_an_empty_line(cx: &mut TestAppContext) {
    let (store, _sent) = setup(cx);
    let coming = ask(&store, picture(1, LARGE), true, cx);
    let waiting = ask(&store, picture(2, LARGE), true, cx);
    let down = Event::Down(Down::Lost("lost".into()));
    store.update(cx, |store, cx| store.receive(vec![down], cx));
    let offline = ask(&store, picture(3, LARGE), true, cx);
    assert_eq!(block_on(coming), Err(CallFailed::Unanswered));
    assert_eq!(block_on(waiting), Err(CallFailed::Offline));
    assert_eq!(block_on(offline), Err(CallFailed::Offline));
    let (send, sent) = smol::channel::unbounded();
    store.update(cx, |store, cx| store.receive(vec![Event::Up { send }], cx));
    let _again = ask(&store, picture(4, LARGE), true, cx);
    assert_eq!(next_call(&sent).1, Call::Watch);
    assert_eq!(asked(&sent).1, 4);
    assert!(sent.is_empty());
}
