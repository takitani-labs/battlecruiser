use super::{Close, Pane, PaneEvent, message::ANSWER};
use crate::clipboard::Source;
use crate::keys::{self, context};
use crate::picture;
use crate::previews::{self, Photo, View};
use crate::shots::loose;
use crate::store::Link;
use crate::theme::{CONTROL, SMALL, Themed as _};
use crate::widgets::{Type as _, icon};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_proto::{Call, Picture, PictureId, Place, Reply, retag, tag};
use gpui::EntityInputHandler as _;
use gpui::{
    AppContext as _, ClickEvent, Context, Div, InteractiveElement as _, ObjectFit,
    ParentElement as _, RenderImage, StatefulInteractiveElement as _, Styled as _, Task, Window,
    div, prelude::FluentBuilder as _, px,
};
use sha2::{Digest as _, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// A picture of the draft. Others come and go while a button of it is pressed, so its place does not name it.
#[derive(Clone)]
pub(super) struct Tile {
    key: u64,
    state: Rc<RefCell<State>>,
}

enum State {
    Reading {
        _task: Task<()>,
    },
    /// The daemon has yet to say that it has the file.
    Checked {
        upload: Arc<Upload>,
        _task: Task<()>,
    },
    Kept(Picture),
    Failed,
}

struct Upload {
    picture: Picture,
    data: Arc<Vec<u8>>,
    small: Option<Vec<u8>>,
}

impl Upload {
    fn call(&self) -> Call {
        Call::KeepPicture {
            data: BASE64_STANDARD.encode(self.data.as_slice()),
            small: self.small.as_ref().map(|s| BASE64_STANDARD.encode(s)),
            width: self.picture.width,
            height: self.picture.height,
        }
    }
}

fn next_key() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Tile {
    /// Its key, and its picture as soon as that is known.
    pub fn name(&self) -> (u64, Option<PictureId>) {
        (self.key, self.picture().map(|picture| picture.id))
    }

    pub fn failed(&self) -> bool {
        matches!(*self.state.borrow(), State::Failed)
    }

    pub fn kept(&self) -> Option<Picture> {
        match &*self.state.borrow() {
            State::Kept(picture) => Some(*picture),
            _ => None,
        }
    }

    /// Known once it is checked.
    pub fn picture(&self) -> Option<Picture> {
        match &*self.state.borrow() {
            State::Reading { .. } | State::Failed => None,
            State::Checked { upload, .. } => Some(upload.picture),
            State::Kept(picture) => Some(*picture),
        }
    }

    fn photo(&self) -> Option<Photo> {
        let file = match &*self.state.borrow() {
            State::Checked { upload, .. } => Some(upload.data.clone()),
            _ => None,
        };
        let picture = self.picture()?;
        Some(Photo { picture, file })
    }
}

/// In front, each in the tile that shows it already.
pub(super) fn put_first(tiles: &mut Vec<Tile>, pictures: &[Picture]) {
    let mut first = Vec::new();
    for picture in pictures {
        let shown = |tile: &Tile| tile.picture().is_some_and(|p| p.id == picture.id);
        let key = match tiles.iter().position(shown) {
            Some(at) => tiles.remove(at).key,
            None => next_key(),
        };
        let state = State::Kept(*picture);
        first.push(Tile {
            key,
            state: Rc::new(RefCell::new(state)),
        });
    }
    tiles.splice(..0, first);
}

/// What another window made of `was`. What was added in either of the two stays, and what was removed in either stays
/// away.
pub(super) fn merge(tiles: &mut Vec<Tile>, was: &[Picture], news: &[Picture]) {
    let has = |list: &[Picture], id| list.iter().any(|picture| picture.id == id);
    let own: Vec<_> = tiles.iter().filter_map(Tile::kept).collect();
    let removed = |p: &&Picture| has(was, p.id) && !has(&own, p.id);
    let news: Vec<_> = news.iter().filter(|p| !removed(p)).copied().collect();
    tiles.retain(|t| t.kept().is_none_or(|p| !has(was, p.id) || has(&news, p.id)));
    put_first(tiles, &news);
}

type Checked = Result<(Arc<Upload>, Arc<RenderImage>), String>;

fn check(name: Option<String>, file: Result<Vec<u8>, String>) -> Checked {
    let checked = file.and_then(picture::check).map_err(|why| match name {
        Some(name) => format!("{name}: {why}"),
        None => why,
    })?;
    let picture = Picture {
        id: PictureId(Sha256::digest(&checked.data).into()),
        width: checked.width,
        height: checked.height,
        bytes: checked.data.len() as u64,
    };
    let upload = Upload {
        picture,
        data: Arc::new(checked.data),
        small: checked.small,
    };
    Ok((Arc::new(upload), checked.image))
}

impl Pane {
    pub(super) fn attach(
        &mut self,
        place: Place,
        sources: Vec<Source>,
        own: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_refusal();
        self.keep_displaced(place, cx);
        let mut tiles = Vec::new();
        for source in sources {
            let key = next_key();
            let name = source.name();
            let decoding = self.decoding.clone();
            let checked = cx.background_spawn(async move {
                // At once: a file may be something else in a minute.
                let file = source.read();
                let _turn = decoding.lock().await;
                check(name, file)
            });
            let _task = cx.spawn_in(window, async move |this, cx| {
                let checked = checked.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.tile_checked(place, key, checked, window, cx)
                });
            });
            let state = State::Reading { _task };
            tiles.push(Tile {
                key,
                state: Rc::new(RefCell::new(state)),
            });
        }
        let draft = &mut self.local.entry(place).or_default().draft;
        let first = draft.tiles.len();
        draft.tiles.extend(tiles);
        draft.revision = draft.revision.wrapping_add(1);
        draft.error = own.then(|| ANSWER.into());
        let tags: Vec<_> = (first..draft.tiles.len()).map(tag).collect();
        if !own {
            self.write_tags(&tags.join(" "), window, cx);
        }
        let draft = &mut self.local.entry(place).or_default().draft;
        let last = draft.tiles.len().saturating_sub(1);
        if !self.tile_focus.is_focused(window) {
            self.choose_tile(last);
        }
        self.tile_scroll.scroll_to_bottom();
        self.keep_config(cx);
        cx.notify();
    }

    fn tile_checked(
        &mut self,
        place: Place,
        key: u64,
        checked: Checked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tile) = self.uploading(place, key) else {
            return;
        };
        let (upload, image) = match checked {
            Ok(checked) => checked,
            Err(why) => return self.tile_failed(place, key, why, window, cx),
        };
        let id = upload.picture.id;
        self.previews
            .update(cx, |cache, cx| cache.put(id, image, cx));
        *tile.state.borrow_mut() = State::Checked {
            upload,
            _task: Task::ready(()),
        };
        let draft = &mut self.local.entry(place).or_default().draft;
        let Some(at) = draft.tiles.iter().position(|t| t.key == key) else {
            return self.keep_tile(place, key, window, cx);
        };
        let same = |tile: &Tile| tile.key != key && tile.picture().is_some_and(|p| p.id == id);
        if let Some(other) = draft.tiles.iter().position(same) {
            // The first place counts, also when what was pasted after it is ready before it.
            let places = draft.arrange(|tiles| {
                tiles.swap(at, at.max(other));
                tiles.remove(at.max(other));
            });
            if at < other {
                draft.needs_save();
            }
            if self.unsent.tiles().any(|(_, tile)| tile.key == key) {
                self.keep_tile(place, key, window, cx);
            }
            self.retag_field(place, &places, window, cx);
            self.save_tiles(place, cx);
            return self.tiles_changed(place, window, cx);
        }
        self.keep_tile(place, key, window, cx);
        if self.place() == Some(place) {
            // Now it has its width, and the row may be longer.
            self.show_chosen(cx);
        }
    }

    /// Again after each new connection. The daemon knows a picture that it has.
    pub(super) fn keep_tiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let drafts = self
            .local
            .iter()
            .flat_map(|(&place, local)| local.draft.tiles.iter().map(move |tile| (place, tile)));
        let mut checked = Vec::new();
        for (place, tile) in drafts.chain(self.unsent.tiles()) {
            if matches!(*tile.state.borrow(), State::Checked { .. })
                && !checked.contains(&(place, tile.key))
            {
                checked.push((place, tile.key));
            }
        }
        for (place, key) in checked {
            self.keep_tile(place, key, window, cx);
        }
    }

    fn uploading(&self, place: Place, key: u64) -> Option<Tile> {
        let draft = self
            .local
            .get(&place)
            .into_iter()
            .flat_map(|s| &s.draft.tiles);
        draft
            .chain(self.unsent.tiles().map(|(_, tile)| tile))
            .find(|t| t.key == key && t.kept().is_none())
            .cloned()
    }

    fn keep_tile(&mut self, place: Place, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        if *self.store.read(cx).link() != Link::Online {
            return;
        }
        let Some(tile) = self.uploading(place, key) else {
            return;
        };
        let State::Checked { upload, _task } = &mut *tile.state.borrow_mut() else {
            return;
        };
        let upload = upload.clone();
        let answer = self.store.update(cx, |store, cx| {
            store.keep_picture(move || upload.call(), cx)
        });
        *_task = cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(Reply::Picture(picture)) => this.tile_kept(place, key, picture, window, cx),
                Err(error) if previews::retry(&error) => {}
                Err(error) => this.tile_failed(place, key, error.to_string(), window, cx),
                Ok(_) => {
                    let why = "The daemon did not keep the picture.".into();
                    this.tile_failed(place, key, why, window, cx);
                }
            });
        });
    }

    fn tile_kept(
        &mut self,
        place: Place,
        key: u64,
        picture: Picture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tile) = self.uploading(place, key) {
            *tile.state.borrow_mut() = State::Kept(picture);
            self.sync_unsent(cx);
        }
        let draft = &mut self.local.entry(place).or_default().draft;
        if draft.tiles.iter().any(|t| t.key == key) {
            draft.needs_save();
            self.save_tiles(place, cx);
        }
        self.tiles_changed(place, window, cx);
    }

    fn tile_failed(
        &mut self,
        place: Place,
        key: u64,
        why: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tile) = self.uploading(place, key) {
            *tile.state.borrow_mut() = State::Failed;
            self.sync_unsent(cx);
        }
        match self.close {
            Close::Waiting { .. } => self.refuse(Close::PictureFailed(why.clone()), cx),
            // Who has read the first reason may work elsewhere by now.
            Close::Refused => {
                self.close = Close::PictureFailed(why.clone());
                cx.notify();
            }
            _ => {}
        }
        let draft = &mut self.local.entry(place).or_default().draft;
        let missing = draft.missing.get_or_insert_default();
        if !missing.is_empty() {
            missing.push('\n');
        }
        missing.push_str(&why);
        if draft.tiles.iter().any(|t| t.key == key) {
            let places = draft.arrange(|tiles| tiles.retain(|t| t.key != key));
            // Whatever was about to go out by itself was meant to have it.
            draft.hold = None;
            draft.revision = draft.revision.wrapping_add(1);
            draft.error = None;
            self.retag_field(place, &places, window, cx);
            self.save_tiles(place, cx);
        }
        self.tiles_changed(place, window, cx);
    }

    /// Behind what is selected, which a picture that can't be read must not cost anybody. The next word comes after them.
    pub(crate) fn write_tags(&mut self, tags: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.field.read(cx);
        let text = input.value();
        let (before, after) = text.split_at(input.selected_range().end);
        let space = |c: char| c.is_whitespace();
        let lead = if before.chars().last().is_none_or(space) {
            ""
        } else {
            " "
        };
        let trail = if after.starts_with(space) { "" } else { " " };
        let tags = format!("{lead}{tags}{trail}");
        let at = before.encode_utf16().count();
        self.field.update(cx, |input, cx| {
            input.replace_text_in_range(Some(at..at), &tags, window, cx)
        });
        self.reveal = Some(self.field.clone());
    }

    /// After `Draft::arrange`. The caret stays between the same words.
    fn retag_field(
        &mut self,
        place: Place,
        places: &[Option<usize>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.place() != Some(place) {
            return;
        }
        let text = self.field.read(cx).value();
        let caret = text.len().saturating_sub(self.below(&self.field, cx));
        let below = retag(text.get(caret..).unwrap_or_default(), places).len();
        self.put_text(self.field.clone(), &retag(&text, places), below, window, cx);
    }

    pub(super) fn tiles_changed(
        &mut self,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.release_hold(place, window, cx);
        if self.place() == Some(place) {
            self.check_tile_focus(window, cx);
            self.refresh(window, cx);
        }
        self.close_if_saved(window, cx);
    }

    pub(super) fn save_tiles(&mut self, place: Place, cx: &mut Context<Self>) {
        if self.place() == Some(place) {
            self.debounce = None;
        }
        self.sync_draft(place, cx);
    }

    fn remove_tile(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.place() else { return };
        let draft = &mut self.local.entry(place).or_default().draft;
        if draft.locked() || !draft.tiles.iter().any(|t| t.key == key) {
            return;
        }
        self.keep_displaced(place, cx);
        let draft = &mut self.local.entry(place).or_default().draft;
        let places = draft.arrange(|tiles| tiles.retain(|t| t.key != key));
        draft.changed();
        self.retag_field(place, &places, window, cx);
        self.forget_refusal();
        self.save_tiles(place, cx);
        self.tiles_changed(place, window, cx);
    }

    fn open_tile(&self, key: u64, cx: &mut Context<Self>) {
        let Some(local) = self.current() else { return };
        let known = local.draft.tiles.iter().filter(|t| t.picture().is_some());
        if let Some(index) = known.clone().position(|t| t.key == key) {
            let photos = known.filter_map(Tile::photo);
            let shots = photos.map(|photo| loose(photo.picture, photo.file));
            cx.emit(PaneEvent::Pictures(shots.collect(), index));
        }
    }

    fn choose_tile(&mut self, at: usize) {
        let tile = self.current().and_then(|s| s.draft.tiles.get(at));
        self.chosen = (at, tile.map_or(0, |t| t.key));
    }

    /// Where the chosen tile stands by now. When it is gone, the one that took its place.
    pub(super) fn chosen(&self) -> Option<usize> {
        let tiles = &self.current()?.draft.tiles;
        let (at, key) = self.chosen;
        let now = tiles.iter().position(|t| t.key == key);
        Some(now.unwrap_or(at.min(tiles.len().checked_sub(1)?)))
    }

    fn chosen_tile(&self) -> Option<u64> {
        Some(self.current()?.draft.tiles[self.chosen()?].key)
    }

    pub(super) fn check_tile_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.chosen();
        self.choose_tile(at.unwrap_or_default());
        if self.tile_focus.is_focused(window) {
            if at.is_none() {
                self.focus_composer(window, cx);
            } else {
                self.show_chosen(cx);
            }
        }
    }

    pub(super) fn show_chosen(&mut self, cx: &mut Context<Self>) {
        self.tile_scroll
            .scroll_to_item(self.chosen().unwrap_or_default());
        cx.notify();
    }

    pub(super) fn focus_tiles(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !up && keys::held(cx) {
            return;
        }
        let Some(last) = self
            .current()
            .and_then(|s| s.draft.tiles.len().checked_sub(1))
        else {
            return;
        };
        if super::message::composing(&self.field, window, cx) {
            return;
        }
        let field = self.field.read(cx);
        let go = if up {
            self.at_edge(true, cx)
        } else {
            field.cursor() == 0 && field.selected_range().is_empty()
        };
        if go {
            cx.stop_propagation();
            self.choose_tile(last);
            self.tile_focus.focus(window, cx);
        }
    }

    fn move_tile(&mut self, right: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.chosen() else { return };
        let to = at.saturating_add_signed(if right { 1 } else { -1 });
        if self.current().is_some_and(|s| to < s.draft.tiles.len()) {
            self.choose_tile(to);
            self.show_chosen(cx);
        } else {
            self.focus_composer(window, cx);
        }
    }

    pub(super) fn strip(&self, window: &Window, cx: &Context<Self>) -> Option<Div> {
        let draft = &self.current()?.draft;
        if draft.tiles.is_empty() {
            return None;
        }
        let p = cx.palette();
        let chosen = (self.chosen()).filter(|_| self.tile_focus.is_focused(window));
        let tiles = draft.tiles.iter().enumerate().map(|(i, tile)| {
            let key = tile.key;
            let selected = chosen == Some(i);
            let width = tile.picture().map_or(64., |p| {
                (64. * p.width as f32 / p.height.max(1) as f32).clamp(48., 200.)
            });
            div()
                .id(("tile", key))
                .debug_selector(move || format!("tile-{i}"))
                .group("tile")
                .relative()
                .w(px(width))
                .h(px(64.))
                .flex_none()
                .rounded(px(CONTROL))
                .bg(p.well)
                .overflow_hidden()
                .when_some(tile.photo(), |d, photo| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.open_tile(key, cx)))
                        .child(
                            self.previews
                                .read(cx)
                                .show(View::Composer, photo, ObjectFit::Cover, cx)
                                .when(tile.kept().is_none(), |d| d.opacity(0.5)),
                        )
                })
                .when(draft.tiles.len() > 1, |d| {
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(2.))
                            .left(px(2.))
                            .px(px(4.))
                            .t12()
                            .rounded(px(SMALL))
                            .bg(p.raised)
                            .child((i + 1).to_string()),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(CONTROL))
                        .border_1()
                        .border_color(p.line)
                        .when(selected, |d| d.border_2().border_color(p.focus)),
                )
                .when(!draft.locked(), |d| {
                    d.child(
                        div()
                            .id("remove")
                            .debug_selector(move || format!("remove-{i}"))
                            .absolute()
                            .right(px(2.))
                            .top(px(2.))
                            .size(px(20.))
                            .flex()
                            .justify_center()
                            .items_center()
                            .rounded(px(SMALL))
                            .bg(p.raised)
                            .cursor_pointer()
                            .child(icon("icons/close.svg", 14., p.text))
                            .when(!selected, |d| {
                                d.invisible().group_hover("tile", |s| s.visible())
                            })
                            .on_click(cx.listener(move |this, click: &ClickEvent, w, cx| {
                                cx.stop_propagation();
                                // After the first of two, the next picture lies there.
                                if click.click_count() == 1 {
                                    this.remove_tile(key, w, cx);
                                }
                            })),
                    )
                })
        });
        Some(
            div().pb(px(8.)).child(
                div()
                    .id("tiles")
                    .debug_selector(|| "tiles".into())
                    .key_context(context::TILES)
                    .track_focus(&self.tile_focus)
                    .on_any_mouse_down(|_, w, _| w.prevent_default())
                    .on_action(cx.listener(|s, _: &keys::Left, w, cx| s.move_tile(false, w, cx)))
                    .on_action(cx.listener(|s, _: &keys::Right, w, cx| s.move_tile(true, w, cx)))
                    .on_action(cx.listener(|s, _: &keys::Remove, w, cx| {
                        if let Some(key) = s.chosen_tile()
                            && !keys::held(cx)
                        {
                            s.remove_tile(key, w, cx);
                        }
                    }))
                    .on_action(cx.listener(|s, _: &keys::Pick, _, cx| {
                        if let Some(key) = s.chosen_tile() {
                            s.open_tile(key, cx);
                        }
                    }))
                    .on_action(cx.listener(|s, _: &keys::Up, w, cx| {
                        if !keys::held(cx) {
                            s.recall(w, cx);
                        }
                    }))
                    .on_action(cx.listener(|s, _: &keys::Back, w, cx| s.focus_composer(w, cx)))
                    .max_h(px(172.))
                    .overflow_y_scroll()
                    .track_scroll(&self.tile_scroll)
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(tiles),
            ),
        )
    }
}
