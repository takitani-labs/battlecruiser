use super::*;
use crate::format::{count, now};
use crate::picture::small_part;
use crate::previews::words;
use crate::theme::{CARD, GUTTER};
use crate::widgets::keycap;
use gpui::{
    AnyElement, CursorStyle, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, SharedString,
    Stateful, deferred, img, relative,
};
use gpui_component::FocusTrapElement as _;
use gpui_component::tooltip::Tooltip;

/// The least room for the words in the place of a picture.
const WORDS: (f32, f32) = (320., 200.);

impl Shell {
    pub(in crate::shell) fn picture_dialog(
        &self,
        viewer: &Viewer,
        focus: &FocusHandle,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = cx.palette();
        let card = div()
            .p(px(8.))
            .rounded(px(CARD))
            .border_1()
            .border_color(p.line)
            .bg(p.raised)
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(self.surface(viewer, window, cx));
        let area = div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .on_any_mouse_down(cx.listener(|s, event: &MouseDownEvent, w, cx| {
                // The first click of two has just opened it.
                if event.click_count == 1 {
                    s.dismiss(w, cx)
                }
            }))
            .child(card);
        let page = viewer.scroll.bounds().size.height;
        let up = |by: Pixels| {
            move |s: &mut Self, cx: &mut Context<Self>| {
                if let Some(viewer) = s.viewer() {
                    viewer.scroll(point(px(0.), by), cx);
                }
            }
        };
        let (line_up, line_down) = (up(-STEP), up(STEP));
        let (page_up, page_down) = (up(-page), up(page));
        let content = div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(p.scrim)
            .flex()
            .flex_col()
            .key_context(context::PHOTO)
            .on_action(cx.listener(|s, _: &keys::Left, _, cx| s.step(-1, cx)))
            .on_action(cx.listener(|s, _: &keys::Right, _, cx| s.step(1, cx)))
            .on_action(cx.listener(move |s, _: &keys::Up, _, cx| line_up(s, cx)))
            .on_action(cx.listener(move |s, _: &keys::Down, _, cx| line_down(s, cx)))
            .on_action(cx.listener(move |s, _: &keys::PageUp, _, cx| page_up(s, cx)))
            .on_action(cx.listener(move |s, _: &keys::PageDown, _, cx| page_down(s, cx)))
            .on_action(cx.listener(|s, aside: &keys::Aside, _, cx| {
                if let Some(viewer) = s.viewer() {
                    let by = if aside.0 { STEP } else { -STEP };
                    viewer.scroll(point(by, px(0.)), cx);
                }
            }))
            .on_action(cx.listener(|s, _: &keys::Toggle, window, cx| s.zoom(None, window, cx)))
            .on_action(cx.listener(|s, _: &keys::CopyRow, _, cx| s.copy_picture(cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, window, cx| s.show_row(window, cx)))
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .on_mouse_move(cx.listener(Self::drag_picture))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::drop_picture))
            .child(area)
            .child(self.caption(viewer, window, cx))
            .focus_trap("gallery", focus);
        deferred(content).with_priority(2).into_any_element()
    }

    fn drag_picture(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(viewer) = self.viewer() else {
            return;
        };
        // It was let go outside of the window.
        if event.pressed_button != Some(MouseButton::Left) {
            viewer.drag = None;
            return;
        }
        let Some(drag) = &mut viewer.drag else {
            return;
        };
        let by = event.position - drag.from;
        drag.moved |= by.x.abs().max(by.y.abs()) > px(3.);
        if drag.moved {
            let to = drag.offset + by;
            viewer.scroll_to(to, cx);
        }
    }

    fn drop_picture(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let drag = self.viewer().and_then(|viewer| viewer.drag.take());
        if let Some(drag) = drag {
            cx.notify();
            if !drag.moved && event.click_count == 1 {
                self.zoom(Some(event.position), window, cx);
            }
        }
    }

    fn surface(&self, viewer: &Viewer, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let scale = window.scale_factor();
        let space = space(window);
        let room =
            |(width, height): (u32, u32)| (px(width as f32 / scale), px(height as f32 / scale));
        let surface = div().id("photo").debug_selector(|| "photo".into());
        let why = match &viewer.shot().look.kept {
            Err(why) => Some(why.clone()),
            Ok(_) => viewer.trouble.as_ref().map(ToString::to_string),
        };
        let shown = viewer.shown(space);
        let (width, height) = room(shown.unwrap_or((WORDS.0 as u32, WORDS.1 as u32)));
        let (most_wide, most_high) = room(space);
        let (wide, high) = (width.min(most_wide), height.min(most_high));
        if let Some(why) = why {
            let (wide, high) = (wide.max(px(WORDS.0)), high.max(px(WORDS.1)));
            return surface.w(wide).h(high).child(words(why, cx));
        }
        let content = div().relative().w(width).h(height).flex_none();
        let content = match viewer.sharp(space) {
            Some(large) => content.children(slices(viewer, large, width, height, wide, high)),
            None => content.children(self.preview(viewer, cx)),
        };
        let cursor = match &viewer.drag {
            Some(drag) if drag.moved => CursorStyle::ClosedHand,
            _ if width > wide || height > high => CursorStyle::OpenHand,
            _ if viewer.next_zoom(space).is_some() => CursorStyle::PointingHand,
            _ => CursorStyle::Arrow,
        };
        surface
            .w(wide)
            .h(high)
            .overflow_scroll()
            .track_scroll(&viewer.scroll)
            .cursor(cursor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, event: &MouseDownEvent, _, _| {
                    if let Some(viewer) = s.viewer() {
                        viewer.drag = Some(Drag {
                            from: event.position,
                            offset: viewer.scroll.offset(),
                            moved: false,
                        });
                    }
                }),
            )
            .child(content)
    }

    /// The version for lists, until the picture is here.
    fn preview(&self, viewer: &Viewer, cx: &Context<Self>) -> Option<Div> {
        let picture = *viewer.shot().look.kept.as_ref().ok()?;
        let photo = Photo {
            picture,
            file: viewer.shot().file.clone(),
        };
        let part = small_part(picture.width, picture.height);
        let previews = self.pane.read(cx).previews.read(cx);
        let small = previews.show(View::Dialog, photo, ObjectFit::Fill, cx);
        let area = div().w(relative(part.0)).h(relative(part.1)).child(small);
        Some(div().size_full().bg(cx.palette().well).child(area))
    }

    /// What it is, and what can be done.
    fn caption(&self, viewer: &Viewer, window: &Window, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let shot = viewer.shot();
        let place = shot.place.as_ref();
        let space = space(window);
        let caps = !narrow(window);
        let button = |id: &'static str, label: SharedString, cap: &'static str| {
            action(id, Look::Ghost, cx)
                .debug_selector(move || id.into())
                .px(px(8.))
                .child(label)
                .when(caps, |d| d.child(keycap(cap, cx)))
        };
        let small = |id: &'static str, path, says: &'static str| {
            action(id, Look::Ghost, cx)
                .debug_selector(move || id.into())
                .px(px(8.))
                .child(icon(path, 16., p.text_2))
                .tooltip(move |window, cx| Tooltip::new(says).build(window, cx))
        };
        let number = format!(
            "{} of {}",
            count(viewer.at as u64 + 1),
            count(viewer.shots.len() as u64)
        );
        let number = div()
            .debug_selector(|| format!("number {number}"))
            .flex_none()
            .figures()
            .text_color(p.text_2)
            .child(number.clone());
        let zoom = viewer.next_zoom(space).map(|next| {
            let real = viewer.size().map(|size| next.size(size, space)) == viewer.size();
            let label = match next {
                _ if real => "Real pixels",
                Zoom::Width => "Whole width",
                _ => "Whole picture",
            };
            button("zoom", label.into(), "Space")
                .on_click(cx.listener(|s, _, window, cx| s.zoom(None, window, cx)))
        });
        let row = place.is_some().then(|| {
            button("show row", "Show row".into(), "Enter")
                .on_click(cx.listener(|s, _, window, cx| s.show_row(window, cx)))
        });
        let copy = viewer.has_picture().then(|| {
            let label = viewer.copied.unwrap_or("Copy");
            button("copy picture", label.into(), "Ctrl+C")
                .on_click(cx.listener(|s, _, _, cx| s.copy_picture(cx)))
        });
        let first = div()
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap(px(8.))
                    .items_center()
                    .child(div().cut().t14().medium().child(shot.name()))
                    .children(shot.folder().map(|folder| {
                        let folder = folder.to_owned();
                        div()
                            .flex_1()
                            .cut()
                            .mono()
                            .text_color(p.text_3)
                            .child(folder)
                    })),
            )
            .child(
                small("previous", "icons/chevron-left.svg", "Previous (Left)")
                    .on_click(cx.listener(|s, _, _, cx| s.step(-1, cx))),
            )
            .child(number)
            .child(
                small("next", "icons/chevron-right.svg", "Next (Right)")
                    .on_click(cx.listener(|s, _, _, cx| s.step(1, cx))),
            )
            .children(zoom)
            .children(row)
            .children(copy)
            .child(
                small("close picture", "icons/close.svg", "Close (Esc)")
                    .on_click(cx.listener(|s, _, window, cx| s.dismiss(window, cx))),
            );
        let real = viewer.made().map(|made| made.size);
        let facts = shot.facts(real, now()).into_iter().map(|fact| {
            let name = format!("fact {fact}");
            div().debug_selector(|| name).flex_none().child(fact)
        });
        let whose = place
            .and_then(|place| place.subagent.as_ref())
            .map(|(_, title)| {
                let title = div().cut().max_w(px(240.)).child(title.clone());
                div()
                    .flex()
                    .gap(px(4.))
                    .items_center()
                    .child(icon("bc/branches.svg", 14., p.text_2))
                    .child(title)
            });
        div()
            .h(px(CAPTION))
            .flex_none()
            .px(px(GUTTER))
            .pt(px(4.))
            .bg(p.raised)
            .border_t_1()
            .border_color(p.line)
            .child(first)
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .overflow_hidden()
                    .t12()
                    .text_color(p.text_2)
                    .children(whose)
                    .children(shot.came_from())
                    .children(facts),
            )
    }
}

/// Only those in sight: the others would go to the graphics card too.
fn slices(
    viewer: &Viewer,
    large: &Large,
    width: Pixels,
    height: Pixels,
    wide: Pixels,
    high: Pixels,
) -> Vec<AnyElement> {
    let offset = viewer.scroll.offset();
    let left = (-offset.x).clamp(px(0.), width - wide);
    let top = (-offset.y).clamp(px(0.), height - high);
    let (across, down) = (width / large.width as f32, height / large.height as f32);
    let slices = large.slices.iter().enumerate();
    let slices = slices.filter_map(|(i, slice)| {
        let size = slice.image.size(0);
        let (x, y) = (across * slice.x as f32, down * slice.y as f32);
        let (w, h) = (
            across * i32::from(size.width) as f32,
            down * i32::from(size.height) as f32,
        );
        let seen = x < left + wide && x + w > left && y < top + high && y + h > top;
        seen.then(|| {
            div()
                .debug_selector(|| format!("slice-{i}"))
                .absolute()
                .left(x)
                .top(y)
                .w(w)
                .h(h)
                .child(img(slice.image.clone()).size_full())
                .into_any_element()
        })
    });
    slices.collect()
}
