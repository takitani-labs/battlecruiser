use super::dialog::Dialog;
use super::*;
use crate::picture::{self, Large};
use crate::previews::{self, Photo, View};
use crate::store::CallFailed;
use crate::theme::CARD;
use bc_proto::Picture;
use gpui::{
    AnyElement, MouseDownEvent, ObjectFit, Pixels, ScrollHandle, deferred, img, point, relative,
};
use gpui_component::FocusTrapElement as _;
use std::sync::Arc;

/// Around the picture, in the pixels of the screen.
const MARGIN: f32 = 24.;

pub(super) struct Viewer {
    pub photos: Vec<Photo>,
    pub index: usize,
    pub scroll: ScrollHandle,
    pub sharp: Option<Large>,
    /// The space that it was made for.
    space: (u32, u32),
    loading: Option<Task<()>>,
    /// Whoever goes through many of them quickly waits for one, and does not have all of them in memory.
    pub decoding: Arc<smol::lock::Mutex<()>>,
    trouble: Option<CallFailed>,
}

impl Viewer {
    fn picture(&self) -> Picture {
        self.photos[self.index].picture
    }

    fn clear(&mut self, window: &mut Window, cx: &mut App) {
        self.loading = None;
        self.trouble = None;
        self.replace(None, window, cx);
    }

    fn replace(&mut self, sharp: Option<Large>, window: &mut Window, cx: &mut App) {
        for slice in std::mem::replace(&mut self.sharp, sharp)
            .into_iter()
            .flat_map(|large| large.slices)
        {
            cx.drop_image(slice, Some(window));
        }
    }

    fn scroll(&self, by: Pixels, cx: &mut Context<Shell>) {
        let y = (self.scroll.offset().y - by).clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(point(px(0.), y));
        cx.notify();
    }
}

fn space(window: &Window) -> (u32, u32) {
    let scale = window.scale_factor();
    let space = window
        .viewport_size()
        .map(|side| (f32::from(side) * scale - 2. * MARGIN).max(1.) as u32);
    (space.width, space.height)
}

impl Shell {
    pub(super) fn pictures(
        &mut self,
        photos: Vec<Photo>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= photos.len() {
            return;
        }
        let viewer = Viewer {
            photos,
            index,
            scroll: ScrollHandle::new(),
            sharp: None,
            space: (0, 0),
            loading: None,
            decoding: Default::default(),
            trouble: None,
        };
        self.present(Dialog::Pictures(Box::new(viewer)), window, cx);
    }

    fn viewer(&mut self) -> Option<&mut Viewer> {
        match &mut self.layer.as_mut()?.content {
            Dialog::Pictures(viewer) => Some(viewer),
            _ => None,
        }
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

    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Pictures(viewer)) = self.layer.as_mut().map(|layer| &mut layer.content)
        else {
            return;
        };
        let next = viewer.index.saturating_add_signed(by);
        if next < viewer.photos.len() && next != viewer.index {
            viewer.clear(window, cx);
            viewer.scroll = ScrollHandle::new();
            viewer.index = next;
            cx.notify();
        }
    }

    /// One at a time. While the window changes its size, the last one is stretched.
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
        let ready = viewer.sharp.is_some() && viewer.space == space;
        if ready || viewer.loading.is_some() || viewer.trouble.is_some() {
            return;
        }
        let photo = viewer.photos[viewer.index].clone();
        let file = previews::file(&self.store, photo, false, cx);
        let decoding = viewer.decoding.clone();
        let task = cx.background_spawn(async move {
            let file = file.await?;
            let _turn = decoding.lock().await;
            let large = picture::large(&file, space.0, space.1);
            Ok((large.ok_or_else(previews::unreadable)?, file))
        });
        viewer.loading = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(viewer) = this.viewer() {
                    viewer.loading = None;
                    match result {
                        Ok((large, file)) => {
                            viewer.space = space;
                            viewer.replace(Some(large), window, cx);
                            viewer.photos[viewer.index].file = Some(file);
                        }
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

    pub(super) fn picture_dialog(
        &self,
        viewer: &Viewer,
        focus: &FocusHandle,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let scale = window.scale_factor();
        let space = space(window);
        let picture = viewer.picture();
        let (width, height) = match &viewer.sharp {
            Some(large) if viewer.space == space => (large.width, large.height),
            _ => picture::large_size(picture.width, picture.height, space.0, space.1),
        };
        let (width, height) = (px(width as f32 / scale), px(height as f32 / scale));
        let page = height.min(px(space.1 as f32 / scale));
        let content = div().w(width).h(height).flex_none().overflow_hidden();
        let content = if let Some(large) = &viewer.sharp {
            let top = (-viewer.scroll.offset().y).clamp(px(0.), height - page);
            let mut y = px(0.);
            content.children(large.slices.iter().enumerate().map(|(i, slice)| {
                let part = height * (i32::from(slice.size(0).height) as f32 / large.height as f32);
                let start = y;
                y += part;
                // The others would go to the graphics card too.
                let seen = start < top + page && y > top;
                let area = div().w(width).h(part);
                area.when(seen, |d| {
                    d.debug_selector(move || format!("slice-{i}"))
                        .child(img(slice.clone()).size_full())
                })
            }))
        } else {
            let part = picture::small_part(picture.width, picture.height);
            let photo = viewer.photos[viewer.index].clone();
            let previews = self.pane.read(cx).previews.read(cx);
            let small = previews.show(View::Dialog, photo, ObjectFit::Fill, cx);
            let area = div().w(relative(part.0)).h(relative(part.1));
            content.bg(cx.palette().well).child(area.child(small))
        };
        let missing = viewer.trouble.as_ref().is_some_and(|e| !previews::retry(e));
        let surface = div()
            .id("photo")
            .debug_selector(|| "photo".into())
            .w(width)
            .h(page)
            .overflow_y_scroll()
            .track_scroll(&viewer.scroll)
            .child(content)
            .when(missing, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .bg(cx.palette().raised)
                        .px(px(8.))
                        .child("The original picture is unavailable."),
                )
            });
        let area = div()
            .p(px(8.))
            .rounded(px(CARD))
            .border_1()
            .border_color(cx.palette().line)
            .bg(cx.palette().raised)
            .key_context(context::PHOTO)
            .on_action(cx.listener(|s, _: &keys::Left, w, cx| s.step(-1, w, cx)))
            .on_action(cx.listener(|s, _: &keys::Right, w, cx| s.step(1, w, cx)))
            .on_action(cx.listener(|s, _: &keys::Up, _, cx| {
                if let Some(v) = s.viewer() {
                    v.scroll(px(-64.), cx);
                }
            }))
            .on_action(cx.listener(|s, _: &keys::Down, _, cx| {
                if let Some(v) = s.viewer() {
                    v.scroll(px(64.), cx);
                }
            }))
            .on_action(cx.listener(move |s, _: &keys::PageUp, _, cx| {
                if let Some(v) = s.viewer() {
                    v.scroll(-page, cx);
                }
            }))
            .on_action(cx.listener(move |s, _: &keys::PageDown, _, cx| {
                if let Some(v) = s.viewer() {
                    v.scroll(page, cx);
                }
            }))
            .focus_trap("gallery", focus)
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .on_mouse_down_out(cx.listener(|s, event: &MouseDownEvent, w, cx| {
                // The first click of two has just opened it.
                if event.click_count == 1 {
                    s.dismiss(w, cx)
                }
            }))
            .child(surface);
        deferred(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(cx.palette().scrim)
                .flex()
                .items_center()
                .justify_center()
                .child(area),
        )
        .with_priority(2)
        .into_any_element()
    }
}
