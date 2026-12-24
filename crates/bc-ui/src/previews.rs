use crate::picture;
use crate::store::{CallFailed, Link, Store, StoreEvent};
use crate::theme::Themed as _;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_proto::{Call, ErrorCode, Picture, PictureId, Reply};
use gpui::{
    App, AppContext as _, Context, Div, Entity, ObjectFit, ParentElement as _, RenderImage,
    Styled as _, StyledImage as _, Task, Window, canvas, div, img, prelude::FluentBuilder as _, px,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

const LIMIT: usize = 16;

#[derive(Clone)]
pub struct Photo {
    pub picture: Picture,
    pub file: Option<Arc<Vec<u8>>>,
}

impl From<Picture> for Photo {
    fn from(picture: Picture) -> Self {
        Self {
            picture,
            file: None,
        }
    }
}

#[derive(Clone, Copy)]
pub enum View {
    Composer,
    Transcript,
    Dialog,
}

type Drawn = Rc<RefCell<Vec<Photo>>>;

pub struct Previews {
    store: Entity<Store>,
    entries: HashMap<PictureId, Entry>,
    drawn: [Drawn; 3],
    clock: u64,
}

struct Entry {
    last: u64,
    state: State,
}

enum State {
    Loading(Task<()>),
    Offline,
    Missing,
    Ready(Arc<RenderImage>),
}

pub fn file(
    store: &Entity<Store>,
    photo: Photo,
    small: bool,
    cx: &mut App,
) -> Task<Result<Arc<Vec<u8>>, CallFailed>> {
    let reply = photo.file.is_none().then(|| {
        store.update(cx, |store, _| {
            store.call(Call::Picture {
                id: photo.picture.id,
                small,
            })
        })
    });
    cx.background_spawn(async move {
        let file = match reply {
            Some(reply) => match reply.await? {
                Reply::Data(data) => BASE64_STANDARD.decode(data).ok().map(Arc::new),
                _ => None,
            },
            None => photo.file,
        };
        file.ok_or_else(unreadable)
    })
}

pub fn unreadable() -> CallFailed {
    CallFailed::Refused(bc_proto::CallError {
        code: ErrorCode::NotAPicture,
        message: "The picture could not be read.".into(),
    })
}

pub fn retry(error: &CallFailed) -> bool {
    !matches!(error, CallFailed::Refused(e) if e.code != ErrorCode::Stopping)
}

impl Previews {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.subscribe_in(&store, window, |this, store, event, window, cx| {
            if *event == StoreEvent::Link && *store.read(cx).link() == Link::Online {
                this.entries
                    .retain(|_, e| !matches!(e.state, State::Offline | State::Loading(_)));
                this.finish(window, cx);
            }
        })
        .detach();
        Self {
            store,
            entries: HashMap::new(),
            drawn: Default::default(),
            clock: 0,
        }
    }

    pub fn put(&mut self, id: PictureId, image: Arc<RenderImage>, cx: &mut Context<Self>) {
        if !matches!(
            self.entries.get(&id).map(|e| &e.state),
            Some(State::Ready(_))
        ) {
            self.entries.insert(
                id,
                Entry {
                    last: self.clock,
                    state: State::Ready(image),
                },
            );
            cx.notify();
        }
    }

    // The transcript can replay an earlier frame while the composer and dialog draw new ones.
    pub fn begin(&self, view: View, window: &Window, cx: &mut Context<Self>) {
        self.drawn[view as usize].borrow_mut().clear();
        cx.defer_in(window, |this, window, cx| this.finish(window, cx));
    }

    pub fn show(&self, view: View, photo: Photo, fit: ObjectFit, cx: &App) -> Div {
        let id = photo.picture.id;
        let drawn = self.drawn[view as usize].clone();
        let p = cx.palette();
        let area = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(p.well)
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, _, _| drawn.borrow_mut().push(photo),
                )
                .absolute()
                .inset_0(),
            );
        match self.entries.get(&id).map(|e| &e.state) {
            Some(State::Ready(image)) => area.child(
                img(image.clone())
                    .size_full()
                    .object_fit(fit)
                    .when(!matches!(view, View::Dialog), |i| {
                        i.rounded(px(crate::theme::CONTROL))
                    }),
            ),
            Some(State::Missing) => area
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.text_3)
                .child(crate::widgets::icon("icons/circle-x.svg", 16., p.text_3)),
            _ => area,
        }
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clock += 1;
        let now = self.clock;
        for frame in &self.drawn {
            for photo in frame.borrow().iter() {
                let id = photo.picture.id;
                if let Some(entry) = self.entries.get_mut(&id) {
                    entry.last = now;
                    continue;
                }
                let state = if photo.file.is_some() || *self.store.read(cx).link() == Link::Online {
                    let file = file(&self.store, photo.clone(), true, cx);
                    let result = cx.background_spawn(async move {
                        picture::small(&file.await?).ok_or_else(unreadable)
                    });
                    State::Loading(cx.spawn_in(window, async move |this, cx| {
                        let result = result.await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            if let Some(entry) = this.entries.get_mut(&id) {
                                entry.state = match result {
                                    Ok(image) => State::Ready(image),
                                    Err(error) if retry(&error) => State::Offline,
                                    Err(_) => State::Missing,
                                };
                                if entry.last == this.clock {
                                    cx.notify();
                                }
                                this.trim(window, cx);
                            }
                        });
                    }))
                } else {
                    State::Offline
                };
                self.entries.insert(id, Entry { last: now, state });
            }
        }
        self.trim(window, cx);
    }

    fn trim(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while self.entries.len() > LIMIT {
            let Some((&id, _)) = self
                .entries
                .iter()
                .filter(|(_, e)| e.last != self.clock)
                .min_by_key(|(_, e)| e.last)
            else {
                break;
            };
            if let Some(entry) = self.entries.remove(&id) {
                match entry.state {
                    State::Ready(image) => cx.drop_image(image, Some(window)),
                    State::Loading(task) => drop(task),
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
