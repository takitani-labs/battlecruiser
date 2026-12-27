//! All pictures of a thread, in their tab.

use super::panel::{TILED, WIDE, resize};
use super::shortcuts::ONE;
use super::*;
use crate::panel::Tab;
use crate::panel::pictures::Pictures;
use crate::previews::tests::{photo, png, png_of};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_proto::{
    Album, Albums, Content, End, Heading, Item, ItemId, Look, Outcome, Part, Picture, PictureId,
    Status, Subagent, Tool, ToolKind, Transcript, Turn, TurnId,
};
use gpui::{Bounds, Pixels, ScrollDelta, ScrollWheelEvent};
use std::collections::HashSet;
use std::time::Duration;

const KEY: &str = "ctrl-shift-g";
/// The items of a turn have ids after that of the turn, and so many are free.
const STEP: i64 = 10_000;

pub fn look(picture: Picture, file: &str) -> Look {
    Look {
        file: Some(file.into()),
        ..picture.into()
    }
}

pub fn heading(turn: i64, title: &str) -> Heading {
    Heading {
        id: TurnId(turn * STEP),
        at: turn * 60_000,
        title: Some(title.into()),
    }
}

/// What a call of this turn looked at. The message of the turn is the first item.
pub fn album(turn: i64, call: i64, looks: Vec<Look>) -> Album {
    Album {
        item: ItemId(turn * STEP + 1 + call),
        subagent: None,
        at: turn * 60_000,
        call: Some("Take a screenshot".into()),
        tool: Some("Read".into()),
        turn: Some(heading(turn, &format!("Message {turn}"))),
        looks,
    }
}

/// The thread that has these, with their messages and calls.
pub fn thread_of(albums: Vec<Album>) -> Transcript {
    let mut t = Transcript::default();
    for album in &albums {
        let turn = album.turn.as_ref().unwrap();
        if t.page.turns.last().is_none_or(|last| last.id != turn.id) {
            t.page.turns.push(Turn {
                id: turn.id,
                account: Some(AccountId(1)),
                by_agent: false,
                at: turn.at,
                end: Some(End {
                    at: turn.at,
                    outcome: Outcome::Completed,
                }),
            });
        }
        if album.subagent.is_some() {
            continue;
        }
        let content = match &album.call {
            None => Content::User(bc_proto::Prompt {
                text: turn.title.clone().unwrap(),
                pictures: album.looks.iter().flat_map(|l| l.kept.clone()).collect(),
            }),
            Some(label) => Content::Tool(Tool {
                name: "Read".into(),
                kind: ToolKind::Read,
                label: label.clone(),
                detail: String::new(),
                note: String::new(),
                changed: None,
                outside: None,
            }),
        };
        let parts = album.looks.iter().map(|look| Part {
            format: bc_proto::Format::Plain,
            before: 0,
            bytes: 0,
            total: 0,
            file: None,
            picture: Some(look.clone()),
        });
        t.page.items.push(Item {
            id: album.item,
            turn: Some(turn.id),
            at: album.at,
            ended: Some(album.at),
            status: Status::Done,
            parts: parts.filter(|_| album.call.is_some()).collect(),
            content,
        });
    }
    t.albums = albums;
    t
}

/// Another one for each number.
pub fn distinct(n: i64) -> Picture {
    let mut picture = photo(1);
    picture.id.0[..8].copy_from_slice(&n.to_le_bytes());
    picture
}

/// So many turns, each with so many calls that looked at a picture of their own.
pub fn many(turns: i64, calls: i64) -> Transcript {
    let of = |turn| {
        (1..=calls).map(move |call| {
            let n = turn * calls + call;
            album(
                turn,
                call,
                vec![look(distinct(n), &format!("/tmp/m{n}.png"))],
            )
        })
    };
    thread_of((0..turns).flat_map(of).collect())
}

/// A frame that uses a view of the last one again has none of its names, so all of it is drawn anew.
pub fn place(cx: &mut VisualTestContext, name: impl Into<String>) -> Option<Bounds<Pixels>> {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.debug_bounds(name.into().leak())
}

fn open(cx: &mut TestAppContext, width: f32, t: Transcript) -> (Fixture, &mut VisualTestContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, width);
    app.opened(ONE, t, cx);
    key(cx, KEY);
    assert_eq!(app.tab(cx), Some(Tab::Pictures));
    (app, cx)
}

impl Fixture {
    pub fn tiles(&self, cx: &VisualTestContext) -> Entity<crate::panel::pictures::Grid> {
        let view = self
            .shell
            .read_with(cx, |s, _| s.panel.made().unwrap().view());
        let view: Entity<Pictures> = view.downcast().unwrap();
        view.read_with(cx, |v, _| v.grid().clone())
    }

    fn marked(&self, cx: &VisualTestContext) -> Option<i64> {
        let marked = self.tiles(cx).read_with(cx, |g, _| g.marked());
        marked.map(|(item, _)| item)
    }

    /// Where it is, and where its end is.
    pub fn scrolled(&self, cx: &VisualTestContext) -> (Pixels, Pixels) {
        self.tiles(cx).read_with(cx, |g, _| g.place())
    }

    pub fn albums(&self, changed: Vec<Album>, removed: Vec<ItemId>, cx: &mut VisualTestContext) {
        let news = Albums {
            thread: ONE,
            changed,
            removed,
        };
        self.push(ServerMsg::Albums(news), cx);
    }

    /// Answers all that asks for a small version, and says which ones did.
    pub fn serve(&self, cx: &mut VisualTestContext) -> Vec<PictureId> {
        let mut served = vec![];
        while !self.sent.is_empty() {
            let (id, call) = next_call(&self.sent);
            let Call::Picture { id: picture, small } = call else {
                panic!("{call:?}");
            };
            assert!(small);
            served.push(picture);
            self.reply(id, Reply::Data(BASE64_STANDARD.encode(png(1))), cx);
        }
        served
    }
}

fn wheel(cx: &mut VisualTestContext, by: f32) {
    let position = place(cx, "panel").unwrap().center();
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(by))),
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn it_has_a_group_for_each_message_and_opens_at_the_end(cx: &mut TestAppContext) {
    for width in [WIDE, TILED] {
        let (app, cx) = open(cx, width, many(30, 4));
        let (at, end) = app.scrolled(cx);
        assert!(at == end && end > px(1000.));
        assert!(place(cx, "turn Message 29").is_some());
        assert!(place(cx, "turn Message 0").is_none());
        assert_eq!(app.marked(cx), Some(29 * STEP + 5));
        key(cx, "home");
        assert_eq!(app.scrolled(cx).0, px(0.));
        let head = place(cx, "turn Message 0").unwrap();
        let first = place(cx, "tile 2 0").unwrap();
        assert!(head.bottom() <= first.top());
        let panel = place(cx, "panel").unwrap();
        for n in 0..4 {
            let tile = place(cx, format!("tile {} 0", 2 + n)).unwrap();
            assert_eq!(tile.top() == first.top(), n < 3, "{n}");
            assert!(tile.left() >= panel.left() && tile.right() <= panel.right());
        }
    }
}

#[gpui::test]
fn a_picture_of_any_shape_is_whole_in_its_tile(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, many(1, 1));
    let (id, _) = next_call(&app.sent);
    let file = BASE64_STANDARD.encode(png_of(60, 90, 1));
    app.reply(id, Reply::Data(file), cx);
    let tile = place(cx, "tile 2 0").unwrap();
    let image = place(cx, "image").unwrap();
    assert_eq!(
        (image.origin, image.size.width),
        (tile.origin, tile.size.width)
    );
    // Its name and its time stand below.
    assert!(image.bottom() <= tile.bottom() - px(32.));
}

#[gpui::test]
fn a_heading_says_what_began_the_turn(cx: &mut TestAppContext) {
    let titles = [Some("Look"), Some(""), None];
    let mut albums: Vec<_> = (1..=3)
        .map(|turn| album(turn, 1, vec![photo(turn as u8).into()]))
        .collect();
    for (album, title) in albums.iter_mut().zip(titles) {
        album.turn.as_mut().unwrap().title = title.map(Into::into);
    }
    let mut first = album(0, 1, vec![photo(9).into()]);
    let mut t = thread_of([vec![first.clone()], albums].concat());
    first.turn = None;
    t.albums[0] = first;
    let (_, cx) = open(cx, WIDE, t);
    key(cx, "home");
    for title in [
        "Before the first message",
        "Look",
        "A message without words",
        "The agent went on by itself",
    ] {
        assert!(place(cx, format!("turn {title}")).is_some(), "{title}");
        key(cx, "down");
    }
}

#[gpui::test]
fn new_ones_push_it_along_unless_somebody_scrolled_away(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, many(10, 4));
    let mut next = 0;
    let mut another = |cx: &mut VisualTestContext| {
        next += 1;
        app.albums(
            vec![album(20 + next, 1, vec![distinct(1000 + next).into()])],
            vec![],
            cx,
        );
        ((20 + next) * STEP + 2, app.scrolled(cx))
    };
    let was = app.scrolled(cx).1;
    let (newest, (at, end)) = another(cx);
    assert!(at == end && end > was);
    assert_eq!(app.marked(cx), Some(newest));
    assert!(place(cx, format!("tile {newest} 0")).is_some());
    wheel(cx, 300.);
    let (at, end) = app.scrolled(cx);
    assert!((end - px(300.) - at).abs() < px(1.));
    assert_eq!(another(cx).1.0, at);
    wheel(cx, -5000.);
    let (_, (at, end)) = another(cx);
    assert_eq!(at, end);
    // The keyboard is on another one than the newest.
    key(cx, "left left");
    let (marked, (at, _)) = (app.marked(cx), app.scrolled(cx));
    assert_eq!(another(cx).1.0, at);
    assert_eq!(app.marked(cx), marked);
    key(cx, "end");
    let (newest, (at, end)) = another(cx);
    assert!(at == end && app.marked(cx) == Some(newest));
    // One that is taken back leaves with its turn.
    app.albums(vec![], vec![ItemId(newest)], cx);
    assert!(place(cx, format!("tile {newest} 0")).is_none());
}

/// The rows have a height with a fraction, and GPUI rounds the end that comes of it.
#[gpui::test]
fn it_stays_at_the_end_in_a_panel_of_any_width(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, many(40, 9));
    let mut n = 0;
    for width in (1200..1240).step_by(3) {
        resize(cx, width as f32);
        for _ in 0..5 {
            n += 1;
            let looks = vec![distinct(1000 + n).into()];
            app.albums(vec![album(50 + n, 1, looks)], vec![], cx);
            let (at, end) = app.scrolled(cx);
            assert_eq!(at, end, "{n} at {width}");
        }
    }
}

#[gpui::test]
fn the_field_filters_by_file_call_and_whose_it_is(cx: &mut TestAppContext) {
    let mut t = many(20, 4);
    let mut own = album(20, 0, vec![photo(3).into()]);
    own.call = None;
    let mut inside = album(20, 5, vec![photo(4).into()]);
    inside.subagent = Some(ItemId(20 * STEP + 2));
    inside.call = Some("playwright: take_screenshot".into());
    let mut described = album(20, 6, vec![photo(5).into()]);
    described.call = Some("Look at the settings".into());
    described.tool = Some("Bash".into());
    t.albums.extend([own, inside, described]);
    let subagent = |title: &str| Subagent {
        title: title.into(),
        ..subagents::agent(20 * STEP + 2, 0, Status::Running)
    };
    t.subagents = vec![subagent("Check the café")];
    let (app, cx) = open(cx, WIDE, t);
    let shown = |cx: &VisualTestContext| app.tiles(cx).read_with(cx, |g, _| g.shown());
    let last = 20 * STEP;
    for (keys, found) in [
        ("m 1 2 . p", vec![(2 * STEP + 5, 0)]),
        ("y o u", vec![(last + 1, 0)]),
        ("t a k e _", vec![(last + 6, 0)]),
        ("c a f e", vec![(last + 6, 0)]),
        ("b a s h", vec![(last + 7, 0)]),
        ("x y z", vec![]),
    ] {
        key(cx, keys);
        assert_eq!(shown(cx), found, "{keys}");
        key(cx, "escape");
        assert_eq!(shown(cx).len(), 83);
    }
    assert!(place(cx, "turn Message 20").is_some());
    key(cx, "c a f e");
    app.news(vec![subagent("Something else")], vec![], cx);
    assert!(shown(cx).is_empty());
    key(cx, "escape escape");
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn what_the_person_sent_has_a_sign(cx: &mut TestAppContext) {
    let mut own = album(1, 0, vec![photo(1).into()]);
    (own.call, own.tool) = (None, None);
    let agents = album(1, 1, vec![photo(2).into()]);
    let (_, cx) = open(cx, WIDE, thread_of(vec![own, agents]));
    let sign = place(cx, "yours").unwrap();
    let [own, agents] = [1, 2].map(|n| place(cx, format!("tile {} 0", STEP + n)).unwrap());
    assert!(own.contains(&sign.center()) && !agents.contains(&sign.center()));
}

#[gpui::test]
fn everything_can_be_reached_with_keys(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, many(12, 4));
    let id = |turn: i64, call: i64| Some(turn * STEP + 1 + call);
    // Three in a line, so the fourth stands alone.
    for (keys, at) in [
        ("home", id(0, 1)),
        ("left up", id(0, 1)),
        ("right right", id(0, 3)),
        ("down", id(0, 4)),
        ("down", id(1, 1)),
        ("right down", id(1, 4)),
        ("up", id(1, 1)),
        ("end", id(11, 4)),
        ("right down pagedown", id(11, 4)),
        ("up", id(11, 1)),
    ] {
        key(cx, keys);
        assert_eq!(app.marked(cx), at, "{keys}");
        let (item, _) = app.tiles(cx).read_with(cx, |g, _| g.marked().unwrap());
        assert!(place(cx, format!("tile {item} 0")).is_some(), "{keys}");
    }
    key(cx, "home pagedown");
    let page = app.marked(cx).unwrap() / STEP;
    assert!((1..=3).contains(&page), "{page}");
    key(cx, "pageup");
    assert_eq!(app.marked(cx), id(0, 1));
}

#[gpui::test]
fn a_tile_opens_the_viewer_and_leaving_that_comes_back_to_it(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, many(12, 4));
    key(cx, "home down down enter");
    focused(cx, context::PHOTO);
    assert!(place(cx, "number 5 of 48").is_some());
    // Others come, and somebody looks around.
    app.albums(vec![album(40, 1, vec![distinct(900).into()])], vec![], cx);
    assert!(place(cx, "number 5 of 49").is_some());
    key(cx, "right right left escape");
    focused(cx, context::PICTURES);
    assert_eq!(app.marked(cx), Some(STEP + 2));
    assert!(place(cx, format!("tile {} 0", STEP + 2)).is_some());
    // With the pointer, from the end that moves on meanwhile.
    key(cx, "end");
    let name = format!("tile {} 0", 11 * STEP + 3);
    let tile = place(cx, &name).unwrap();
    cx.simulate_click(tile.center(), Modifiers::none());
    focused(cx, context::PHOTO);
    let new = (41..60).map(|turn| album(turn, 1, vec![distinct(turn).into()]));
    app.albums(new.collect(), vec![], cx);
    key(cx, "escape");
    assert_eq!(app.marked(cx), Some(11 * STEP + 3));
    assert!(place(cx, &name).is_some());
}

#[gpui::test]
fn three_thousand_tiles_cost_what_is_in_sight(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, many(100, 30));
    let first = app.serve(cx);
    assert!((9..=24).contains(&first.len()), "{}", first.len());
    let mut asked: Vec<_> = first;
    for _ in 0..60 {
        key(cx, "pageup");
        asked.extend(app.serve(cx));
        let held = app
            .tiles(cx)
            .read_with(cx, |g, cx| g.previews().read(cx).len());
        assert!(held <= 48, "{held}");
    }
    let once: HashSet<_> = asked.iter().collect();
    assert_eq!(once.len(), asked.len(), "none was read twice on one way");
    let decoded = app
        .tiles(cx)
        .read_with(cx, |g, cx| g.previews().read(cx).decoded);
    assert_eq!(decoded, asked.len());
    // To the other end at once, and nothing in between is read.
    key(cx, "end");
    app.serve(cx);
    key(cx, "home");
    assert!(app.serve(cx).len() <= 24);
}

#[gpui::test]
fn whoever_rushes_through_waits_only_for_what_is_in_sight(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE, many(100, 30));
    for _ in 0..40 {
        key(cx, "pageup");
    }
    // The daemon answers late, and what was passed is not decoded any more.
    app.serve(cx);
    let decoded = app
        .tiles(cx)
        .read_with(cx, |g, cx| g.previews().read(cx).decoded);
    assert!((9..=24).contains(&decoded), "{decoded}");
}

#[gpui::test]
fn the_same_picture_fifty_times_is_read_once(cx: &mut TestAppContext) {
    let same = (0..50).map(|call| album(1, call, vec![photo(1).into()]));
    let (app, cx) = open(cx, WIDE, thread_of(same.collect()));
    assert_eq!(app.tiles(cx).read_with(cx, |g, _| g.count()), (50, 50));
    key(cx, "home end");
    assert_eq!(app.serve(cx), [photo(1).id]);
}

#[gpui::test]
fn nothing_is_drawn_while_nothing_changes_and_nothing_is_read_unseen(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Keep));
    let (app, cx) = open(cx, WIDE, many(100, 7));
    app.serve(cx);
    let grid = app.tiles(cx);
    let drawings = |cx: &VisualTestContext| grid.read_with(cx, |g, _| g.drawings);
    let before = (FRAMES.get(), drawings(cx));
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    assert_eq!((FRAMES.get(), drawings(cx)), before);
    // What happens in the conversation beside it does not touch it.
    app.say(cx);
    assert!(FRAMES.get() > before.0);
    assert_eq!(drawings(cx), before.1);
    key(cx, KEY);
    assert_eq!(app.tab(cx), None);
    let held = grid.read_with(cx, |g, cx| g.previews().read(cx).len());
    assert_eq!(held, 0);
    let before = drawings(cx);
    app.albums(vec![album(200, 1, vec![distinct(1).into()])], vec![], cx);
    assert_eq!(drawings(cx), before);
    assert_eq!(grid.read_with(cx, |g, _| g.count().1), 700);
    assert!(app.serve(cx).is_empty());
    key(cx, KEY);
    assert_eq!(grid.read_with(cx, |g, _| g.count().1), 701);
    assert_eq!(app.marked(cx), Some(200 * STEP + 2));
}

#[gpui::test]
fn a_tile_that_cannot_be_shown_says_why(cx: &mut TestAppContext) {
    let large = "The picture has more than 20 MB, which is the most that is kept.";
    let huge = Look {
        kept: Err(large.into()),
        file: Some("/tmp/huge.png".into()),
        original: None,
    };
    let t = thread_of(vec![album(
        1,
        1,
        vec![huge, photo(1).into(), photo(2).into()],
    )]);
    let (app, cx) = open(cx, WIDE, t);
    let tile = place(cx, format!("tile {} 0", STEP + 2)).unwrap();
    let words = place(cx, format!("words {large}")).unwrap();
    assert!(tile.left() < words.left() && words.right() < tile.right());
    let (id, _) = app.call();
    let error = bc_proto::CallError {
        code: bc_proto::ErrorCode::NotFound,
        message: "This picture is no longer there.".into(),
    };
    app.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
    // A file that somebody changed.
    let (id, _) = app.call();
    app.reply(id, Reply::Data(BASE64_STANDARD.encode(&png(2)[..60])), cx);
    for why in [
        "This picture is no longer there.",
        "The picture is incomplete or damaged.",
    ] {
        assert!(place(cx, format!("words {why}")).is_some(), "{why}");
    }
    key(cx, "home enter");
    assert!(place(cx, format!("words {large}")).is_some());
    assert!(app.sent.is_empty());
}

#[gpui::test]
fn the_first_look_hands_over_a_small_version(cx: &mut TestAppContext) {
    let (picture, original) = super::pictures::page(1131, 658);
    let Reply::Data(data) = &original else {
        panic!()
    };
    let bytes = BASE64_STANDARD.decode(data).unwrap().len() as u64;
    let picture = Picture { bytes, ..picture };
    let t = thread_of(vec![album(1, 1, vec![picture.into()])]);
    let (app, cx) = open(cx, WIDE, t);
    let (id, _) = app.call();
    app.reply(id, original, cx);
    let (done, call) = app.call();
    let Call::KeepSmall { id, small } = call else {
        panic!("{call:?}");
    };
    assert_eq!(id, picture.id);
    app.reply(done, Reply::Done, cx);
    // Whoever looks later gets that one, and has nothing to hand over.
    key(cx, KEY);
    key(cx, KEY);
    let (asked, _) = app.call();
    app.reply(asked, Reply::Data(small), cx);
    assert!(app.sent.is_empty());
}

#[gpui::test]
fn an_empty_thread_says_what_would_be_here(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, TILED, Transcript::default());
    focused(cx, context::PICTURES);
    let button = |cx: &mut VisualTestContext| place(cx, "show Pictures").is_some();
    key(cx, "escape");
    assert!(!button(cx));
    key(cx, KEY);
    app.albums(vec![album(1, 1, vec![photo(1).into()])], vec![], cx);
    assert!(place(cx, format!("tile {} 0", STEP + 2)).is_some());
    focused(cx, context::PICTURES);
    key(cx, "escape");
    focused(cx, context::COMPOSER);
    assert!(button(cx));
}
