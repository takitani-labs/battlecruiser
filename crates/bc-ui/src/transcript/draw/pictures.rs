use super::{Draw, Key};
use crate::picture::small_size;
use crate::previews::View;
use crate::theme::CONTROL;
use bc_proto::Picture;
use gpui::{
    Div, InteractiveElement as _, MouseButton, ObjectFit, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

/// The version for lists has this many pixels for each of its own here.
const SHARP: f32 = 0.8;
/// What it says when it cannot be shown has to fit too.
const LEAST: (f32, f32) = (160., 64.);
const UNKNOWN: (f32, f32) = (320., 200.);

/// The room for a picture, which stays the same once that is here.
pub fn room(picture: &Picture) -> (f32, f32) {
    if picture.width == 0 || picture.height == 0 {
        return UNKNOWN;
    }
    let (width, height) = scaled(picture);
    (width.max(LEAST.0), height.max(LEAST.1))
}

fn scaled(picture: &Picture) -> (f32, f32) {
    let (width, height) = small_size(picture.width, picture.height);
    (width as f32 * SHARP, height as f32 * SHARP)
}

impl Draw<'_, '_> {
    /// Those of a message, which were checked before they were sent.
    pub(super) fn sent(
        &self,
        key: Key,
        pictures: &[Picture],
    ) -> impl Iterator<Item = Stateful<Div>> {
        pictures
            .iter()
            .enumerate()
            .map(move |(index, picture)| self.photo(key, index, picture, scaled(picture)))
    }

    /// Those that came with the result of a call.
    pub(super) fn seen(&self, pictures: &[Picture]) -> Div {
        let photos = pictures
            .iter()
            .enumerate()
            .map(|(index, picture)| self.photo(self.row.key, index, picture, room(picture)));
        let line = div().px(px(8.)).py(px(4.)).flex().flex_wrap().gap(px(8.));
        line.children(photos)
    }

    fn photo(
        &self,
        key: Key,
        index: usize,
        picture: &Picture,
        (width, height): (f32, f32),
    ) -> Stateful<Div> {
        let previews = self.view.previews.read(self.cx);
        let fit = ObjectFit::ScaleDown;
        div()
            .id(("picture", index))
            .debug_selector(move || format!("picture-{index}"))
            .w(px(width))
            .h(px(height))
            .max_w_full()
            .flex_none()
            .rounded(px(CONTROL))
            .overflow_hidden()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(
                self.cx
                    .listener(move |this, _, _, cx| this.open_picture(key, index, cx)),
            )
            .child(previews.show(View::Transcript, (*picture).into(), fit, self.cx))
    }
}
