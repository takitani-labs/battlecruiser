use super::*;
use gpui::{TestAppContext, VisualTestContext};
use sha2::{Digest as _, Sha256};

pub(crate) fn png(n: u8) -> Vec<u8> {
    png_of(80, 40, n)
}

pub(crate) fn png_of(width: u32, height: u32, n: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([n, 40, 30]));
    image
        .write_with_encoder(image::codecs::png::PngEncoder::new(&mut bytes))
        .unwrap();
    bytes
}

pub(crate) fn photo(n: u8) -> Picture {
    let file = png(n);
    Picture {
        id: PictureId(Sha256::digest(&file).into()),
        width: 80,
        height: 40,
        bytes: file.len() as u64,
    }
}

fn setup(
    cx: &mut TestAppContext,
) -> (
    Entity<Previews>,
    Entity<Store>,
    smol::channel::Receiver<Vec<u8>>,
    &mut VisualTestContext,
) {
    let mut calls = None;
    let store = cx.new(|cx| {
        let (s, rx) = Store::fake(Default::default(), cx);
        calls = Some(rx);
        s
    });
    let (_, cx) = cx.add_window_view(|_, _| gpui::Empty);
    let cache = cx.update(|w, cx| cx.new(|cx| Previews::new(store.clone(), FEW, w, cx)));
    (cache, store, calls.unwrap(), cx)
}

#[gpui::test]
fn the_cached_frame_and_the_dialog_protect_their_textures(cx: &mut TestAppContext) {
    let (cache, _, calls, cx) = setup(cx);
    let mut frames = |view: View, n: u8| {
        cache.update_in(cx, |cache, window, cx| {
            let id = photo(n).id;
            cache.put(id, picture::small(&png(n), false).unwrap().image, cx);
            cache.drawn[view as usize].replace(vec![photo(n).into()]);
            cache.finish(window, cx);
            assert!(cache.entries.len() <= FEW);
            assert!(cache.entries.contains_key(&photo(0).id));
            assert!(cache.entries.contains_key(&id));
        });
    };
    frames(View::Transcript, 0);
    frames(View::Dialog, 1);
    for n in 2..80 {
        frames(View::Composer, n);
    }
    cache.read_with(cx, |cache, _| {
        assert!(cache.entries.contains_key(&photo(1).id));
        assert!(!cache.entries.contains_key(&photo(65).id));
        assert!(cache.entries.contains_key(&photo(66).id));
    });
    assert!(calls.is_empty());
}

#[gpui::test]
fn a_missing_file_is_marked_and_a_lost_request_retries_once(cx: &mut TestAppContext) {
    use crate::link::{Down, Event};
    use crate::store::next_call;
    let (cache, store, calls, cx) = setup(cx);
    let id = photo(3).id;
    cache.update_in(cx, |cache, w, cx| {
        cache.drawn[0].replace(vec![photo(3).into(), photo(3).into()]);
        cache.finish(w, cx);
        cache.finish(w, cx);
    });
    assert_eq!(next_call(&calls).1, Call::Picture { id, small: true });
    assert!(calls.is_empty());
    store.update(cx, |s, cx| {
        s.receive(vec![Event::Down(Down::Lost("lost".into()))], cx)
    });
    cx.run_until_parked();
    assert!(cache.read_with(cx, |p, _| matches!(p.entries[&id].state, State::Offline)));
    let (send, calls) = smol::channel::unbounded();
    store.update(cx, |s, cx| s.receive(vec![Event::Up { send }], cx));
    cx.run_until_parked();
    assert_eq!(next_call(&calls).1, Call::Watch);
    let (request, call) = next_call(&calls);
    assert_eq!(call, Call::Picture { id, small: true });
    store.update(cx, |s, cx| {
        s.reply(
            request,
            Err(bc_proto::CallError {
                code: ErrorCode::NotFound,
                message: "gone".into(),
            }),
            cx,
        )
    });
    cx.run_until_parked();
    cache.update_in(cx, |cache, w, cx| {
        cache.finish(w, cx);
        assert!(matches!(cache.entries[&id].state, State::Missing(_)));
    });
    assert!(calls.is_empty());
}

#[gpui::test]
fn an_evicted_preview_of_a_pending_picture_can_be_rebuilt_locally(cx: &mut TestAppContext) {
    let (cache, _, calls, cx) = setup(cx);
    let picture = photo(1);
    cache.update_in(cx, |cache, w, cx| {
        cache.drawn[0].replace(vec![Photo {
            picture,
            file: Some(Arc::new(png(1))),
        }]);
        cache.finish(w, cx);
    });
    cx.run_until_parked();
    assert!(calls.is_empty());
    assert!(cache.read_with(cx, |p, _| matches!(
        p.entries[&picture.id].state,
        State::Ready(_)
    )));
}
