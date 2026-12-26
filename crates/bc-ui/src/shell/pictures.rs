//! One picture as large as the window allows. It goes through those of the thread, or through those that lie in the
//! composer.

mod view;

use super::dialog::Dialog;
use super::*;
use crate::clipboard;
use crate::picture::{self, Large, Zoom, zooms};
use crate::previews::{self, Photo, View, refused};
use crate::shots::{Shot, of_thread};
use crate::store::{CallFailed, Conversation, ConversationEvent};
use bc_proto::{ItemId, PictureId};
use gpui::{Pixels, Point, ScrollHandle, Size, point};
use std::sync::Arc;

/// Around the picture, in the pixels of the screen.
const MARGIN: f32 = 24.;
/// Below it, for what there is to say and to do.
const CAPTION: f32 = 64.;
/// How far a key moves it.
const STEP: Pixels = px(64.);
/// Of all that is held decoded, so that going back and forth between two screenshots shows no other thing in between.
const HELD: u64 = 24_000_000;

pub(super) struct Viewer {
    pub shots: Vec<Shot>,
    pub at: usize,
    /// Of the thread that they are from.
    _news: Option<Subscription>,
    /// What somebody chose. Without that, or where it makes no difference, it is the first of `zooms`.
    pub zoom: Option<Zoom>,
    pub scroll: ScrollHandle,
    /// What it showed last, the newest first.
    made: Vec<Made>,
    loading: Option<Task<()>>,
    /// Whoever goes through many of them quickly waits for one, and does not have all of them in memory.
    pub decoding: Arc<smol::lock::Mutex<()>>,
    trouble: Option<CallFailed>,
    drag: Option<Drag>,
    /// What became of the last copy.
    pub copied: Option<&'static str>,
}

struct Made {
    id: PictureId,
    file: Arc<Vec<u8>>,
    size: (u32, u32),
    /// One of each at the most.
    larges: Vec<(Zoom, Large)>,
}

struct Drag {
    from: Point<Pixels>,
    offset: Point<Pixels>,
    /// Or it is a click.
    moved: bool,
}

impl Made {
    fn pixels(&self) -> u64 {
        let all = self.larges.iter();
        all.map(|(_, l)| u64::from(l.width) * u64::from(l.height))
            .sum()
    }

    fn large(&self, zoom: Zoom) -> Option<&Large> {
        let large = self.larges.iter().find(|(of, _)| *of == zoom);
        large.map(|(_, large)| large)
    }
}

impl Viewer {
    pub fn shot(&self) -> &Shot {
        &self.shots[self.at]
    }

    fn id(&self) -> Option<PictureId> {
        self.shot().look.kept.as_ref().ok().map(|p| p.id)
    }

    fn made(&self) -> Option<&Made> {
        let id = self.id()?;
        self.made.iter().find(|made| made.id == id)
    }

    /// As the decoder found it, or before that as the start of the file says it.
    fn size(&self) -> Option<(u32, u32)> {
        let said = self.shot().look.kept.as_ref().ok();
        let said = said.map(|p| (p.width, p.height));
        let size = self.made().map(|made| made.size).or(said);
        size.filter(|(width, height)| *width > 0 && *height > 0)
    }

    /// Also while it is on its way.
    fn has_picture(&self) -> bool {
        self.shot().look.kept.is_ok() && self.trouble.is_none()
    }

    fn zooms(&self, space: (u32, u32)) -> Vec<Zoom> {
        self.size().map_or(vec![], |size| zooms(size, space))
    }

    fn zoom(&self, space: (u32, u32)) -> Zoom {
        let zooms = self.zooms(space);
        let chosen = self.zoom.filter(|zoom| zooms.contains(zoom));
        chosen.or(zooms.first().copied()).unwrap_or(Zoom::Whole)
    }

    /// What a key and a click change to.
    fn next_zoom(&self, space: (u32, u32)) -> Option<Zoom> {
        let (now, zooms) = (self.zoom(space), self.zooms(space));
        let at = zooms.iter().position(|zoom| *zoom == now)?;
        let next = zooms.get(at + 1).or(zooms.first()).copied();
        next.filter(|next| *next != now && self.has_picture())
    }

    /// The size on the screen, in its pixels.
    fn shown(&self, space: (u32, u32)) -> Option<(u32, u32)> {
        Some(self.zoom(space).size(self.size()?, space))
    }

    /// What there is to draw. While the window changes its size, that is the last one, stretched.
    pub fn sharp(&self, space: (u32, u32)) -> Option<&Large> {
        self.made()?.large(self.zoom(space))
    }

    fn is_ready(&self, space: (u32, u32)) -> bool {
        let sharp = self.sharp(space).map(|large| (large.width, large.height));
        sharp.is_some() && sharp == self.shown(space)
    }

    /// At another picture than the one that was `before`. Between two of the same size the eye stays where it is.
    fn arrive(&mut self, before: Option<(u32, u32)>) {
        self.loading = None;
        self.trouble = None;
        self.drag = None;
        self.copied = None;
        if before.is_none() || self.size() != before {
            self.zoom = None;
            self.scroll.set_offset(Point::default());
        }
        let id = self.id();
        if let Some(at) = self.made.iter().position(|made| Some(made.id) == id) {
            self.made[..=at].rotate_right(1);
        }
    }

    fn keep(
        &mut self,
        id: PictureId,
        file: Arc<Vec<u8>>,
        zoom: Zoom,
        large: Large,
        window: &mut Window,
        cx: &mut App,
    ) {
        let at = self.made.iter().position(|made| made.id == id);
        let mut made = at.map(|at| self.made.remove(at)).unwrap_or(Made {
            id,
            file,
            size: large.real,
            larges: vec![],
        });
        let same = made.larges.iter().position(|(of, _)| *of == zoom);
        forget(same.map(|at| made.larges.swap_remove(at)), window, cx);
        made.larges.push((zoom, large));
        self.made.insert(0, made);
        let mut held = 0;
        let few = self.made.iter().take_while(|made| {
            held += made.pixels();
            held <= HELD
        });
        let few = few.count().max(1);
        for made in self.made.split_off(few) {
            forget(made.larges, window, cx);
        }
    }

    fn clear(&mut self, window: &mut Window, cx: &mut App) {
        self.loading = None;
        for made in self.made.drain(..) {
            forget(made.larges, window, cx);
        }
    }

    fn scroll(&self, by: Point<Pixels>, cx: &mut Context<Shell>) {
        self.scroll_to(self.scroll.offset() - by, cx);
    }

    fn scroll_to(&self, offset: Point<Pixels>, cx: &mut Context<Shell>) {
        let max = self.scroll.max_offset();
        self.scroll.set_offset(point(
            offset.x.clamp(-max.x, px(0.)),
            offset.y.clamp(-max.y, px(0.)),
        ));
        cx.notify();
    }

    fn photo(&self) -> Option<Photo> {
        let picture = *self.shot().look.kept.as_ref().ok()?;
        let file = self.made().map(|made| made.file.clone());
        let file = file.or_else(|| self.shot().file.clone());
        Some(Photo { picture, file })
    }
}

#[cfg(test)]
impl Viewer {
    /// What it keeps decoded, the last one first.
    pub fn held(&self) -> Vec<PictureId> {
        self.made.iter().map(|made| made.id).collect()
    }
}

fn forget(larges: impl IntoIterator<Item = (Zoom, Large)>, window: &mut Window, cx: &mut App) {
    for slice in larges.into_iter().flat_map(|(_, large)| large.slices) {
        cx.drop_image(slice.image, Some(window));
    }
}

pub(super) fn space(window: &Window) -> (u32, u32) {
    let scale = window.scale_factor();
    let Size { width, height } = window.viewport_size();
    let room = |side: Pixels| (f32::from(side) * scale - 2. * MARGIN).max(1.) as u32;
    (room(width), room(height - px(CAPTION)))
}

impl Shell {
    /// One of the thread that is open.
    pub(super) fn show_picture(
        &mut self,
        item: ItemId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.pane.read(cx).thread() else {
            return;
        };
        let shots = thread.read(cx).transcript().map(of_thread);
        let shots = shots.unwrap_or_default();
        let Some(at) = shots.iter().position(|shot| shot.is(item, index)) else {
            return;
        };
        let news = cx.subscribe_in(&thread, window, |s, thread, event, window, cx| {
            if matches!(event, ConversationEvent::Albums | ConversationEvent::Reset) {
                s.more_pictures(thread.clone(), window, cx);
            }
        });
        self.pictures(shots, at, Some(news), window, cx);
    }

    pub(super) fn pictures(
        &mut self,
        shots: Vec<Shot>,
        at: usize,
        news: Option<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if at >= shots.len() {
            return;
        }
        let viewer = Viewer {
            shots,
            at,
            _news: news,
            zoom: None,
            scroll: ScrollHandle::new(),
            made: vec![],
            loading: None,
            decoding: Default::default(),
            trouble: None,
            drag: None,
            copied: None,
        };
        self.present(Dialog::Pictures(Box::new(viewer)), window, cx);
    }

    fn viewer(&mut self) -> Option<&mut Viewer> {
        match &mut self.layer.as_mut()?.content {
            Dialog::Pictures(viewer) => Some(viewer),
            _ => None,
        }
    }

    /// The thread has others now. The one that shows stays.
    fn more_pictures(
        &mut self,
        thread: Entity<Conversation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shots) = thread.read(cx).transcript().map(of_thread) else {
            return;
        };
        let Some(viewer) = self.viewer() else {
            return;
        };
        if viewer.shots == shots {
            return;
        }
        let Some(last) = shots.len().checked_sub(1) else {
            return self.dismiss(window, cx);
        };
        let was = viewer.shot().clone();
        let place = was.place.as_ref().map(|place| (place.item, place.index));
        let now = place.and_then(|(item, index)| shots.iter().position(|s| s.is(item, index)));
        let before = viewer.size();
        viewer.shots = shots;
        viewer.at = now.unwrap_or(viewer.at.min(last));
        if viewer.shot().look != was.look {
            viewer.arrive(before);
        }
        cx.notify();
    }

    pub(super) fn clear_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(viewer) = self.viewer() {
            viewer.clear(window, cx);
            self.pane
                .read(cx)
                .previews
                .clone()
                .update(cx, |cache, cx| cache.begin(View::Dialog, window, cx));
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(viewer) = self.viewer() else {
            return;
        };
        let next = viewer.at.saturating_add_signed(by);
        if next < viewer.shots.len() && next != viewer.at {
            let before = viewer.size();
            viewer.at = next;
            viewer.arrive(before);
            cx.notify();
        }
    }

    /// To the next way of showing it. What is at this place stays there.
    fn zoom(&mut self, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let space = space(window);
        let scale = window.scale_factor();
        let middle = window.viewport_size() - gpui::size(px(0.), px(CAPTION));
        let middle = point(middle.width / 2., middle.height / 2.);
        let Some(viewer) = self.viewer() else {
            return;
        };
        let Some(next) = viewer.next_zoom(space) else {
            return;
        };
        let at = at.unwrap_or(middle);
        // The surface is as large as there is room for and stands in the middle.
        let place = |shown: Option<(u32, u32)>| {
            let (width, height) = shown.unwrap_or(space);
            let start =
                |all: u32, room: u32, middle| middle - px(all.min(room) as f32 / scale / 2.);
            let corner = point(
                start(width, space.0, middle.x),
                start(height, space.1, middle.y),
            );
            (corner, width as f32 / scale, height as f32 / scale)
        };
        let (corner, width, height) = place(viewer.shown(space));
        let inside = at - corner - viewer.scroll.offset();
        let part = (f32::from(inside.x) / width, f32::from(inside.y) / height);
        viewer.zoom = Some(next);
        let (corner, width, height) = place(viewer.shown(space));
        // Drawing it moves it to where it can be.
        viewer.scroll.set_offset(point(
            at.x - corner.x - px(part.0 * width),
            at.y - corner.y - px(part.1 * height),
        ));
        viewer.loading = None;
        cx.notify();
    }

    /// One at a time.
    pub(super) fn load_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Pictures(viewer)) = self.layer.as_mut().map(|layer| &mut layer.content)
        else {
            return;
        };
        self.pane
            .read(cx)
            .previews
            .clone()
            .update(cx, |cache, cx| cache.begin(View::Dialog, window, cx));
        let space = space(window);
        if viewer.is_ready(space) || viewer.loading.is_some() || viewer.trouble.is_some() {
            return;
        }
        let Some(photo) = viewer.photo() else {
            return;
        };
        let id = photo.picture.id;
        let zoom = viewer.zoom(space);
        let file = previews::file(&self.store, photo, false, cx);
        let decoding = viewer.decoding.clone();
        let task = cx.background_spawn(async move {
            let file = file.await?;
            let _turn = decoding.lock().await;
            let large = picture::large(&file, zoom, space);
            Ok((large.map_err(|fault| refused(fault.says()))?, file))
        });
        viewer.loading = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(viewer) = this.viewer() {
                    viewer.loading = None;
                    match result {
                        Ok((large, file)) => viewer.keep(id, file, zoom, large, window, cx),
                        Err(error) => viewer.trouble = Some(error),
                    }
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn reconnect_picture(&mut self, cx: &mut Context<Self>) {
        if let Some(viewer) = self.viewer() {
            // What was asked before gets no answer any more.
            viewer.loading = None;
            viewer.trouble = viewer.trouble.take().filter(|e| !previews::retry(e));
            cx.notify();
        }
    }

    fn copy_picture(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Pictures(viewer)) = self.layer.as_mut().map(|layer| &mut layer.content)
        else {
            return;
        };
        let Some(photo) = viewer.photo().filter(|_| viewer.has_picture()) else {
            return;
        };
        let id = photo.picture.id;
        let path = viewer.shot().look.file.clone();
        let file = previews::file(&self.store, photo, false, cx);
        let file = cx.background_spawn(async move {
            let file = Arc::unwrap_or_clone(file.await.ok()?);
            picture::for_others(file).ok()
        });
        // Whoever asked for it can go on and leave.
        self.copying = Some(cx.spawn(async move |this, cx| {
            let file = file.await;
            let _ = this.update(cx, |this, cx| {
                let copied = file.is_some_and(|file| clipboard::copy_picture(file, cx));
                let copied = match path {
                    _ if copied => "Copied",
                    // A compositor can keep the clipboard to itself.
                    Some(path) => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(path));
                        "Path copied"
                    }
                    None => "Not copied",
                };
                if let Some(viewer) = this.viewer()
                    && viewer.id() == Some(id)
                {
                    viewer.copied = Some(copied);
                    cx.notify();
                }
            });
        }));
    }

    /// The row that it belongs to, in the conversation or in the one of the subagent.
    fn show_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.viewer().and_then(|viewer| viewer.shot().place.clone());
        let Some(place) = place else {
            return;
        };
        self.dismiss(window, cx);
        if let Some((subagent, _)) = place.subagent {
            return self.reveal_inside(subagent, place.item, window, cx);
        }
        self.uncover(window, cx);
        self.pane.update(cx, |pane, cx| {
            pane.focus_transcript(window, cx);
            pane.reveal(place.item, cx);
        });
    }
}
