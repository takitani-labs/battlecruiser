use crate::picture;
use crate::store::{CallFailed, Link, Store, StoreEvent};
use crate::theme::{CONTROL, Themed as _};
use crate::widgets::Type as _;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_proto::{Call, ErrorCode, Picture, PictureId, Reply};
use gpui::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, ObjectFit,
    ParentElement as _, RenderImage, SharedString, Styled as _, StyledImage as _, Task, Window,
    canvas, div, img, prelude::FluentBuilder as _, px,
};
use smol::lock::Semaphore;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// How many a conversation keeps decoded. More only while more are in sight.
pub const FEW: usize = 16;
/// How many are read and decoded at the same time.
const AT_ONCE: usize = 4;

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
    limit: usize,
    turns: Arc<Semaphore>,
    entries: HashMap<PictureId, Entry>,
    drawn: [Drawn; 3],
    clock: u64,
    #[cfg(test)]
    pub decoded: usize,
}

struct Entry {
    last: u64,
    state: State,
}

enum State {
    Loading(Task<()>),
    Offline,
    /// Why, in words.
    Missing(SharedString),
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

fn unreadable() -> CallFailed {
    refused("The picture could not be read.".into())
}

/// The file is here and cannot be shown.
pub fn refused(message: String) -> CallFailed {
    CallFailed::Refused(bc_proto::CallError {
        code: ErrorCode::NotAPicture,
        message,
    })
}

/// In the place of a picture that does not show.
pub fn words(why: impl Into<SharedString>, cx: &App) -> Div {
    let p = cx.palette();
    let why = why.into();
    let name = why.clone();
    div()
        .size_full()
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .p(px(8.))
        .bg(p.well)
        .t12()
        .text_color(p.text_2)
        .child(
            div()
                .debug_selector(move || format!("words {name}"))
                .w_full()
                .text_center()
                .child(why),
        )
}

pub fn retry(error: &CallFailed) -> bool {
    !matches!(error, CallFailed::Refused(e) if e.code != ErrorCode::Stopping)
}

impl Previews {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn new(
        store: Entity<Store>,
        limit: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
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
            limit,
            turns: Arc::new(Semaphore::new(AT_ONCE)),
            entries: HashMap::new(),
            drawn: Default::default(),
            clock: 0,
            #[cfg(test)]
            decoded: 0,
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

    /// Nobody sees them any more.
    pub fn forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for frame in &self.drawn {
            frame.borrow_mut().clear();
        }
        for (_, entry) in self.entries.drain() {
            if let State::Ready(image) = entry.state {
                cx.drop_image(image, Some(window));
            }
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
        // In a box that is not flex, the height of an image follows from its width.
        let area = div()
            .relative()
            .flex()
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
                    .debug_selector(|| "image".into())
                    .size_full()
                    .object_fit(fit)
                    .when(!matches!(view, View::Dialog), |i| i.rounded(px(CONTROL))),
            ),
            Some(State::Missing(why)) => area.child(words(why.clone(), cx)),
            _ => area,
        }
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clock += 1;
        let now = self.clock;
        let drawn = |id| (self.drawn.iter()).any(|f| f.borrow().iter().any(|p| p.picture.id == id));
        let loading = |entry: &Entry| matches!(entry.state, State::Loading(_));
        // Whoever scrolls past many of them waits only for those in sight.
        if self.entries.values().filter(|entry| loading(entry)).count() > FEW {
            self.entries
                .retain(|id, entry| !loading(entry) || drawn(*id));
        }
        for frame in &self.drawn {
            for photo in frame.borrow().iter() {
                let id = photo.picture.id;
                if let Some(entry) = self.entries.get_mut(&id) {
                    entry.last = now;
                    continue;
                }
                let state = if photo.file.is_some() || *self.store.read(cx).link() == Link::Online {
                    let file = file(&self.store, photo.clone(), true, cx);
                    let turns = self.turns.clone();
                    let store = self.store.clone();
                    let original = photo.picture.bytes;
                    let sent = photo.file.is_none();
                    let result = cx.background_spawn(async move {
                        let file = file.await?;
                        let _turn = turns.acquire().await;
                        // Without a version for lists the daemon gives the picture itself.
                        let original = sent && file.len() as u64 == original;
                        let small = picture::small(&file, original);
                        let small = small.map_err(|fault| refused(fault.says()))?;
                        let call = small.file.map(|small| Call::KeepSmall {
                            id,
                            small: BASE64_STANDARD.encode(small),
                        });
                        Ok((small.image, call))
                    });
                    State::Loading(cx.spawn_in(window, async move |this, cx| {
                        let result = result.await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            #[cfg(test)]
                            {
                                this.decoded += usize::from(result.is_ok());
                            }
                            if let Some(entry) = this.entries.get_mut(&id) {
                                entry.state = match result {
                                    Ok((image, call)) => {
                                        if let Some(call) = call {
                                            // The next look has it from the daemon, in any window.
                                            store.update(cx, |store, _| drop(store.call(call)));
                                        }
                                        State::Ready(image)
                                    }
                                    Err(error) if retry(&error) => State::Offline,
                                    Err(error) => State::Missing(error.to_string().into()),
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
        while self.entries.len() > self.limit {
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
