use super::folders::{
    Enter, Finder, Known, Listing, enter, failure, parent, resolve, start, typed, with_slash,
};
use super::*;
use crate::format::{age, count, counted, is_whole, now, short_path};
use crate::store::{CallFailed, Link, StoreEvent};
use crate::theme::{AGE, CONTROL, GUTTER, LOW};
use crate::widgets::{
    Focusable as _, Look, ROW, Spinner, avatar, button, icon, input, keycap, list_row, row_icon,
    waiting,
};
use bc_proto::{Call, Entry, Reply};
use gpui::{
    EventEmitter, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    UniformListScrollHandle, uniform_list,
};
use gpui_component::scroll::Scrollbar;
use std::collections::HashMap;
use std::rc::Rc;

enum Read {
    Pending {
        slow: bool,
        _request: Task<()>,
        _delay: Task<()>,
    },
    Ready,
    Failed(String),
}

pub(super) struct AddProject {
    store: Entity<Store>,
    field: Entity<InputState>,
    home: String,
    base: String,
    dir: String,
    filter: String,
    edited: bool,
    /// What a word in the field looks through. A path shows the folders in it.
    finder: Finder,
    searching: bool,
    read: Read,
    cache: HashMap<String, Rc<Listing>>,
    listing: Option<Rc<Listing>>,
    shown: Vec<usize>,
    showing_dots: bool,
    cursor: Option<usize>,
    scroll: UniformListScrollHandle,
    error: Option<String>,
    saving: Option<Task<()>>,
    _typing: Subscription,
    _link: Subscription,
}

impl EventEmitter<ProjectId> for AddProject {}

impl AddProject {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let home = std::env::var("HOME")
            .ok()
            .filter(|s| is_whole(s))
            .unwrap_or_else(|| "/".into());
        let base = start(store.read(cx).projects(), &home).to_owned();
        let field =
            cx.new(|cx| InputState::new(window, cx).placeholder("Name of a project, or a path"));
        let typing = cx.subscribe(&field, |this, field, event, cx| {
            if matches!(event, InputEvent::Change) {
                let text = typed(&field.read(cx).value());
                if !text.contains('/')
                    && let Some(list) = &this.listing
                {
                    this.base.clone_from(&list.path);
                }
                this.edited = true;
                this.search(&text, cx);
            }
        });
        let link = cx.subscribe_in(
            &store,
            window,
            |this, store, event, window, cx| match event {
                StoreEvent::Link
                    if *store.read(cx).link() == Link::Online
                        && matches!(this.read, Read::Failed(_)) =>
                {
                    this.request(cx);
                    cx.notify();
                }
                StoreEvent::Recent => this.suggest(window, cx),
                _ => {}
            },
        );
        store.update(cx, |store, _| store.look_for_projects());
        let mut this = Self {
            store,
            field,
            home,
            base: base.clone(),
            dir: String::new(),
            filter: String::new(),
            edited: false,
            finder: Finder::default(),
            searching: true,
            read: Read::Ready,
            cache: HashMap::new(),
            listing: None,
            shown: vec![],
            showing_dots: false,
            cursor: None,
            scroll: UniformListScrollHandle::new(),
            error: None,
            saving: None,
            _typing: typing,
            _link: link,
        };
        this.suggest(window, cx);
        this
    }

    fn suggest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.known().map(|known| known.path.clone());
        let store = self.store.read(cx);
        self.finder = Finder::new(store.recent().unwrap_or_default(), store.projects());
        if !self.searching {
            return;
        }
        let text = self.text(cx);
        if !self.searches(&text, cx) {
            if text.is_empty() {
                let base = self.base.clone();
                return self.go(&base, window, cx);
            }
            return self.search(&text, cx);
        }
        let moved = self.cursor.is_some_and(|row| row > 0);
        self.refilter();
        if moved {
            let mut rows = self.shown.iter().map(|i| self.finder.all.get(*i));
            let row = rows.position(|k| k.map(|k| &k.path) == chosen.as_ref());
            self.choose(row.unwrap_or(0), cx);
        }
        cx.notify();
    }

    /// Without anything to suggest, a word looks through the folder that was shown last.
    fn searches(&self, text: &str, cx: &App) -> bool {
        let path = text.contains('/') || text.starts_with('~');
        !path && (self.finder.new > 0 || self.store.read(cx).recent().is_none())
    }

    fn text(&self, cx: &App) -> String {
        typed(&self.field.read(cx).value())
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.field.focus_handle(cx), cx);
    }

    fn go(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.write(&with_slash(dir), window, cx);
    }

    fn write(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let value = text.to_owned();
        self.field
            .update(cx, |field, cx| field.set_value(value, window, cx));
        self.search(text, cx);
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let base = self.base.clone();
        self.go(&base, window, cx);
        self.focus(window, cx);
    }

    fn search(&mut self, text: &str, cx: &mut Context<Self>) {
        self.error = None;
        self.searching = self.searches(text, cx);
        if self.searching {
            self.filter = text.trim().into();
            self.refilter();
            return cx.notify();
        }
        let (dir, filter) = resolve(text, &self.base, &self.home);
        self.filter = filter;
        if dir == self.dir {
            if matches!(self.read, Read::Ready) {
                self.refilter();
            }
        } else {
            self.dir = dir;
            if let Some(listing) = self.cache.get(&self.dir) {
                self.loaded(listing.clone(), cx);
            } else {
                self.request(cx);
            }
        }
        cx.notify();
    }

    fn request(&mut self, cx: &mut Context<Self>) {
        let path = self.dir.clone();
        let reply = self
            .store
            .update(cx, |store, _| store.call(Call::ListFolder { path }));
        let delay = cx.spawn(async |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Read::Pending { slow, .. } = &mut this.read {
                    *slow = true;
                    cx.notify();
                }
            });
        });
        let request = cx.spawn(async move |this, cx| {
            let listing = match reply.await {
                Ok(Reply::Folder(folder)) => Ok(cx
                    .background_spawn(async move { Listing::new(folder) })
                    .await),
                Ok(_) => Err("The daemon didn't send a folder.".into()),
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        // The store can apply the disconnect and reconnect in one batch.
                        if error == CallFailed::Unanswered
                            && *this.store.read(cx).link() == Link::Online
                        {
                            this.request(cx);
                        } else {
                            this.failed(failure(&this.dir, error), cx);
                        }
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| match listing {
                Ok(listing) => {
                    let listing = Rc::new(listing);
                    this.cache.insert(this.dir.clone(), listing.clone());
                    this.loaded(listing, cx);
                    cx.notify();
                }
                Err(error) => this.failed(error, cx),
            });
        });
        // Replacing this state cancels both callbacks, even when the same path is requested again later.
        self.read = Read::Pending {
            slow: false,
            _request: request,
            _delay: delay,
        };
        self.cursor = None;
    }

    fn loaded(&mut self, list: Rc<Listing>, cx: &App) {
        // Keep the anchor of a relative path while typing more of that path.
        let text = self.text(cx);
        if is_whole(&text) || text.starts_with('~') {
            self.base.clone_from(&list.path);
        }
        self.listing = Some(list);
        self.read = Read::Ready;
        if !self.searching {
            self.refilter();
        }
    }

    fn failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.read = Read::Failed(error);
        self.listing = None;
        if !self.searching {
            self.shown.clear();
        }
        cx.notify();
    }

    fn refilter(&mut self) {
        if self.searching {
            self.shown = self.finder.matches(&self.filter);
            self.cursor = (!self.shown.is_empty()).then_some(0);
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        } else if let Some(list) = &self.listing {
            self.shown = list.matches(&self.filter);
            self.showing_dots = self.filter.starts_with('.');
            self.cursor = (!self.filter.is_empty() && !self.shown.is_empty()).then_some(0);
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    fn ready(&self) -> bool {
        self.saving.is_none() && (self.searching || matches!(self.read, Read::Ready))
    }

    fn known(&self) -> Option<&Known> {
        let row = self.cursor.filter(|_| self.searching)?;
        self.finder.all.get(*self.shown.get(row)?)
    }

    fn entry(&self, row: usize) -> Option<&Entry> {
        if self.searching {
            return None;
        }
        self.listing.as_ref()?.entry(*self.shown.get(row)?)
    }

    fn selected(&self) -> Option<&Entry> {
        self.entry(self.cursor?)
    }

    fn action(&self, cx: &App) -> Enter {
        if self.searching {
            return match self.known() {
                Some(Known {
                    project,
                    name,
                    path,
                    ..
                }) => match project {
                    Some(id) => Enter::Open(*id, name.clone()),
                    None => Enter::Add(path.clone()),
                },
                None => Enter::None,
            };
        }
        if let (Read::Ready, Some(list)) = (&self.read, &self.listing) {
            return enter(
                list,
                self.selected(),
                self.edited,
                &self.text(cx),
                self.store.read(cx).projects(),
            );
        }
        Enter::None
    }

    fn choose(&mut self, row: usize, cx: &mut Context<Self>) {
        if !self.ready() || self.shown.is_empty() {
            return;
        }
        let row = row.min(self.shown.len() - 1);
        self.cursor = Some(row);
        self.error = None;
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn move_by(&mut self, amount: isize, cx: &mut Context<Self>) {
        let row = self.cursor.map_or_else(
            || amount.saturating_sub(1).max(0) as usize,
            |at| at.saturating_add_signed(amount),
        );
        self.choose(row, cx);
    }

    fn descend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        let dir = match (self.known(), self.selected(), &self.listing) {
            (Some(known), ..) => known.path.clone(),
            (_, Some(entry), Some(list)) if !entry.garbled => list.child(entry),
            _ => return,
        };
        self.edited = true;
        self.go(&dir, window, cx);
    }

    fn ascend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving.is_some() {
            return;
        }
        let dir = match (self.known(), &self.read, &self.listing) {
            (Some(known), ..) => &known.path,
            _ if self.searching => return self.browse(window, cx),
            (_, Read::Ready, Some(list)) => &list.path,
            _ => &self.dir,
        };
        let dir = parent(dir).to_owned();
        self.edited = true;
        self.go(&dir, window, cx);
    }

    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving.is_some() {
            return;
        }
        match self.action(cx) {
            Enter::Into(_) => self.descend(window, cx),
            Enter::Add(path) => self.add(path, cx),
            Enter::Open(id, _) => cx.emit(id),
            Enter::None | Enter::Garbled => {}
        }
    }

    /// What can be added although it is no repository: the chosen folder, or else the one that is shown.
    fn target(&self) -> Option<String> {
        if self.searching {
            return self.known().map(|known| known.path.clone());
        }
        let list = self.listing.as_ref()?;
        match self.selected() {
            _ if !matches!(self.read, Read::Ready) => None,
            Some(entry) if entry.garbled => None,
            Some(entry) => Some(list.child(entry)),
            None => self.filter.is_empty().then(|| list.path.clone()),
        }
    }

    pub fn add(&mut self, path: String, cx: &mut Context<Self>) {
        if self.saving.is_some() {
            return;
        }
        let reply = self.store.update(cx, |store, _| {
            store.call(Call::AddProject { path: path.clone() })
        });
        self.saving = Some(cx.spawn(async move |this, cx| {
            let result = reply.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = None;
                this.error = Some(match result {
                    Ok(Reply::Project(id)) => return cx.emit(id),
                    Err(error) => failure(&path, error),
                    _ => "The daemon didn't send a project.".into(),
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn slow(&self, cx: &App) -> bool {
        match self.searching {
            true => self.store.read(cx).recent().is_none(),
            false => matches!(self.read, Read::Pending { slow: true, .. }),
        }
    }

    fn count(&self, cx: &App) -> String {
        if self.searching {
            return if self.store.read(cx).recent().is_none() {
                "Looking where your agents worked".into()
            } else if self.filter.is_empty() {
                "Where your agents worked lately".into()
            } else {
                let all = counted(self.finder.all.len() as u64, "project");
                format!("{} of {all}", count(self.shown.len() as u64))
            };
        }
        match &self.read {
            Read::Pending { slow: true, .. } => format!("Reading {}", short_path(&self.dir)),
            Read::Failed(_) => String::new(),
            _ => self
                .listing
                .as_ref()
                .map(|list| list.count(self.shown.len(), self.showing_dots))
                .unwrap_or_default(),
        }
    }

    fn footer(&self, cx: &App) -> Div {
        let p = cx.palette();
        let hint = div().flex_1().min_w_0();
        let failed = match &self.read {
            Read::Failed(error) if !self.searching => Some(error),
            _ => self.error.as_ref(),
        };
        if let Some(error) = failed {
            return hint.text_color(p.fault).child(error.clone());
        }
        if self.saving.is_some() {
            return hint.child(waiting("Adding project"));
        }
        if !self.ready() {
            return hint;
        }
        let empty = self.listing.as_ref().is_some_and(|list| list.empty());
        let target = match self.action(cx) {
            Enter::None if self.searching && self.filter.is_empty() => return hint,
            Enter::None if self.searching => {
                return hint.child(format!("No project matches \"{}\".", self.filter));
            }
            Enter::None if !self.filter.is_empty() => {
                return hint.child(format!("No folder here matches \"{}\".", self.filter));
            }
            Enter::None if empty => return hint.text_color(p.text_2).child("No folders inside."),
            Enter::None => return hint.text_color(p.text_2).child("Choose a folder"),
            Enter::Garbled => return hint.child("This folder's name is not UTF-8."),
            Enter::Into(path) => format!("goes into {}", short_path(&path)),
            Enter::Add(path) => format!("adds {}", short_path(&path)),
            Enter::Open(_, name) => format!("opens {name}"),
        };
        hint.cut()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(keycap("Enter", cx))
            .child(div().cut().child(target))
    }

    fn row(&self, row: usize, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = cx.palette();
        let note = |s: &'static str| div().t12().flex_none().text_color(p.text_2).child(s);
        let folder = |repo| {
            let path = if repo {
                "bc/repo.svg"
            } else {
                "icons/folder.svg"
            };
            row_icon(path, cx)
        };
        let line = div().flex().flex_1().min_w_0().items_center().gap(px(8.));
        let (id, content) = if self.searching {
            let known = self.finder.all.get(*self.shown.get(row)?)?;
            let place = short_path(parent(&known.path));
            let last = match known.last {
                0 => SharedString::default(),
                last => age(now() - last).into(),
            };
            let line = line
                .child(match known.project {
                    Some(id) => avatar(&known.name, self.store.read(cx).tint(id), 20., cx),
                    None => folder(known.repo),
                })
                .child(
                    div()
                        .flex_none()
                        .max_w(px(280.))
                        .cut()
                        .medium()
                        .child(known.name.clone()),
                )
                .child(div().flex_1().cut().t12().text_color(p.text_2).child(place))
                .when(known.project.is_some(), |d| d.child(note("added")))
                .child(
                    div()
                        .flex_none()
                        .min_w(px(AGE))
                        .text_right()
                        .t12()
                        .figures()
                        .text_color(p.text_3)
                        .child(last),
                );
            (known.path.clone(), line)
        } else {
            let entry = self.entry(row)?;
            let path = self.listing.as_ref()?.child(entry);
            let added = !entry.garbled && self.store.read(cx).projects().any(|p| p.path == path);
            let line = line
                .child(folder(entry.repo))
                .child(div().flex_1().cut().child(entry.name.clone()))
                .when(entry.garbled, |d| d.child(note("name is not UTF-8")))
                .when(added, |d| d.child(note("added")))
                .when(entry.link, |d| d.child(note("link")))
                .when(!entry.repo, |d| {
                    d.child(icon("icons/chevron-right.svg", 14., p.text_3))
                });
            (path, line)
        };
        Some(
            list_row(id, self.cursor == Some(row), false, cx)
                .child(content)
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        this.focus(window, cx);
                        // The second click of two lands on what the first one opened.
                        if event.click_count() == 1 {
                            this.choose(row, cx);
                            this.pick(window, cx);
                        }
                    }),
                ),
        )
    }
}

impl Render for AddProject {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let height = window.viewport_size().height - px(230.);
        let page = ((height / px(ROW)) as isize).clamp(1, 12);
        let rows = uniform_list(
            "folders",
            self.shown.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|row| this.row(row, cx)).collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        let hover = p.fill;
        let searching = self.searching;
        let up = div()
            .id("up")
            .debug_selector(|| "up".into())
            .ml(px(-6.))
            .mr(px(6.))
            .size(px(LOW))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(CONTROL))
            .map(|d| match searching {
                true => d.child(icon("icons/search.svg", 16., p.text_3)),
                false => d
                    .focus_stop(cx)
                    .hover(move |s| s.bg(hover))
                    .child(icon("icons/arrow-up.svg", 16., p.text_2))
                    .on_click(cx.listener(|s, _, w, cx| s.ascend(w, cx))),
            });
        let browse = button("browse", "Browse folders", Look::Secondary, cx)
            .debug_selector(|| "browse".into())
            .on_click(cx.listener(|s, _, w, cx| s.browse(w, cx)));
        let back = button("recent", "Recent projects", Look::Ghost, cx)
            .h(px(24.))
            .px(px(8.))
            .debug_selector(|| "recent".into())
            .on_click(cx.listener(|s, _, w, cx| {
                s.write("", w, cx);
                s.focus(w, cx);
            }));
        let target = self.target().filter(|_| self.saving.is_none());
        let known = target
            .as_ref()
            .is_some_and(|path| self.store.read(cx).projects().any(|p| p.path == *path));
        let label = match &target {
            Some(path) if known => format!("Open {}", short_path(path)),
            Some(path) => format!("Add {}", short_path(path)),
            None => "Add the folder".into(),
        };
        let look = if target.is_some() {
            Look::Secondary
        } else {
            Look::Off
        };
        let add = button("add", label, look, cx)
            .debug_selector(|| "add".into())
            .max_w(px(360.))
            .on_click(cx.listener(|s, _, _, cx| {
                if let Some(path) = s.target() {
                    s.add(path, cx)
                }
            }));
        div()
            .key_context(context::ADD_PROJECT)
            .on_action(cx.listener(|s, _: &keys::Up, _, cx| s.move_by(-1, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, _, cx| s.move_by(1, cx)))
            .on_action(cx.listener(move |s, _: &keys::PageUp, _, cx| s.move_by(-page, cx)))
            .on_action(cx.listener(move |s, _: &keys::PageDown, _, cx| s.move_by(page, cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, w, cx| s.pick(w, cx)))
            .on_action(cx.listener(|s, _: &keys::AddFolder, _, cx| {
                if let Some(path) = s.target() {
                    s.add(path, cx)
                }
            }))
            .on_action(cx.listener(|s, _: &keys::Descend, w, cx| s.descend(w, cx)))
            .on_action(cx.listener(|s, _: &keys::Ascend, w, cx| s.ascend(w, cx)))
            .child(
                div()
                    .h(px(44.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(p.line)
                    .child(up)
                    .child(input(&self.field, self.saving.is_some(), cx).t14()),
            )
            .child(
                div()
                    .h(px(LOW))
                    .pl(px(12.))
                    .pr(px(4.))
                    .flex()
                    .items_center()
                    .t12()
                    .text_color(p.text_2)
                    .justify_between()
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .children(self.slow(cx).then_some(Spinner))
                            .child(div().cut().child(self.count(cx))),
                    )
                    .when(!searching && self.finder.new > 0, |d| d.child(back)),
            )
            .when(!self.shown.is_empty(), |d| {
                d.child(
                    div()
                        .relative()
                        .pr(px(GUTTER))
                        .h(px(ROW * self.shown.len().min(page as usize) as f32))
                        .child(rows)
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .child(Scrollbar::vertical(&self.scroll)),
                        ),
                )
            })
            .child(
                div()
                    .mt(px(8.))
                    .pt(px(8.))
                    .pl(px(12.))
                    .min_h(px(40.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(p.line)
                    .child(self.footer(cx))
                    .map(|d| match searching {
                        true => d.child(browse),
                        false => d.child(keycap("Ctrl+Enter", cx)).child(add),
                    }),
            )
    }
}

#[cfg(test)]
mod tests;
