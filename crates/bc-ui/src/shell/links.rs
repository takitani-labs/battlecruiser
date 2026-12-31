//! Sidebar Inbox view: virtualized, searchable list of saved tweets and web links
//! paired with a resizable, scrollable full-content reader, project clustering and triage.

use super::accounts::check;
use super::sessions::failure;
use super::*;
use crate::format::{age, count, counted, now};
use crate::rank::{fold, has_words};
use crate::theme::{CARD, CONTROL, GUTTER, HEIGHT, SMALL};
use crate::widgets::{Spinner, button, field, input, keycap};
use bc_proto::{Call, LinkId, LinkSource, ProjectId, Reply, SavedLink, ThreadId, home, host};
use gpui::{
    Bounds, DragMoveEvent, EmptyView, EventEmitter, Pixels, ScrollHandle, ScrollStrategy,
    SharedString, UniformListScrollHandle, canvas, uniform_list,
};
use gpui_component::scroll::Scrollbar;
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

const LINK_ROW: f32 = 62.;
const SIDE_BY_SIDE_MIN: f32 = 760.;
const DEFAULT_LIST_WIDTH: f32 = 360.;
const MIN_LIST_WIDTH: f32 = 240.;
const MIN_READER_WIDTH: f32 = 320.;
const DEFAULT_READER_HEIGHT: f32 = 420.;
const MIN_LIST_HEIGHT: f32 = 120.;
const MIN_READER_HEIGHT: f32 = 200.;
const MAX_CAPTURED_PREVIEW_CHARS: usize = 24_000;

#[derive(Clone, Copy)]
struct SplitEdge;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Inbox,
    Signal,
    Noise,
    Archived,
    All,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectFilter {
    All,
    Unassigned,
    One(ProjectId),
}

pub(super) enum LinksEvent {
    Attach(String),
    NewThread { project: ProjectId, marks: String },
    OpenThread(ThreadId),
    OpenFile(SharedString),
    OpenSettings,
    Close,
}

impl EventEmitter<LinksEvent> for Links {}

struct Searchable {
    link: SavedLink,
    haystack: String,
    title_fold: String,
}

fn site(address: &str) -> &str {
    let site = host(address).unwrap_or(address);
    site.strip_prefix("www.").unwrap_or(site)
}

fn source_label(source: LinkSource) -> &'static str {
    match source {
        LinkSource::Phone => "Phone",
        LinkSource::Bookmarks => "X",
        LinkSource::Manual => "Manual",
    }
}

pub(super) struct Links {
    store: Entity<Store>,
    search: Entity<InputState>,
    add_url: Entity<InputState>,
    add_note: Entity<InputState>,
    edit_note: Entity<InputState>,
    note_for: Option<LinkId>,
    adding: bool,
    add_project: Option<ProjectId>,
    picking_project: bool,
    assigning_project: bool,
    scope: Scope,
    project_filter: ProjectFilter,
    rows: Vec<Searchable>,
    lines: Vec<usize>,
    cursor: usize,
    ticked: Vec<LinkId>,
    scroll: UniformListScrollHandle,
    detail_scroll: ScrollHandle,
    split_bounds: Rc<Cell<Bounds<Pixels>>>,
    list_width: Pixels,
    reader_height: Pixels,
    prefer_stacked: Option<bool>,
    captured_for: Option<(LinkId, bool)>,
    captured_text: Option<SharedString>,
    capture_task: Option<Task<()>>,
    loading: bool,
    busy: Option<Task<()>>,
    error: Option<SharedString>,
    active_target: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Links {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filter by title, summary, author, project, note or URL")
        });
        let add_url = cx.new(|cx| InputState::new(window, cx).placeholder("Paste link or X URL"));
        let add_note =
            cx.new(|cx| InputState::new(window, cx).placeholder("Optional note (project or idea)"));
        let edit_note =
            cx.new(|cx| InputState::new(window, cx).placeholder("Add a note for this link..."));

        let subscriptions = vec![
            cx.subscribe_in(&store, window, |this, _, event, window, cx| {
                if matches!(event, crate::store::StoreEvent::Links) {
                    this.rebuild(window, cx);
                }
            }),
            cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
                InputEvent::Change => this.refilter(window, cx),
                InputEvent::PressEnter { .. } if this.active_target.is_some() => {
                    this.attach(None, cx);
                }
                _ => {}
            }),
            cx.subscribe_in(&add_url, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_add(window, cx);
                }
            }),
            cx.subscribe_in(&add_note, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_add(window, cx);
                }
            }),
            cx.subscribe_in(&edit_note, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.save_note(window, cx);
                }
            }),
        ];

        Self {
            store,
            search,
            add_url,
            add_note,
            edit_note,
            note_for: None,
            adding: false,
            add_project: None,
            picking_project: false,
            assigning_project: false,
            scope: Scope::Inbox,
            project_filter: ProjectFilter::All,
            rows: vec![],
            lines: vec![],
            cursor: 0,
            ticked: vec![],
            scroll: UniformListScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            split_bounds: Rc::new(Cell::new(Bounds::default())),
            list_width: px(DEFAULT_LIST_WIDTH),
            reader_height: px(DEFAULT_READER_HEIGHT),
            prefer_stacked: None,
            captured_for: None,
            captured_text: None,
            capture_task: None,
            loading: false,
            busy: None,
            error: None,
            active_target: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn set_active_target(&mut self, label: Option<String>, cx: &mut Context<Self>) {
        if self.active_target != label {
            self.active_target = label;
            cx.notify();
        }
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.picking_project = false;
        self.assigning_project = false;
        self.captured_for = None;
        self.rebuild(window, cx);
        self.refresh(window, cx);
        window.focus(&self.search.focus_handle(cx), cx);
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.loading = true;
        let reply = self.store.update(cx, |s, _| s.call(Call::Links));
        self.busy = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                this.busy = None;
                match answer {
                    Ok(Reply::Links { list, status }) => {
                        this.store
                            .update(cx, |store, cx| store.set_links(list, status, cx));
                        this.rebuild(window, cx);
                    }
                    Err(err) => this.error = Some(failure(err).into()),
                    _ => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn rebuild(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let Some(list) = store.links() else {
            return;
        };
        let project_names: BTreeMap<ProjectId, String> =
            store.projects().map(|p| (p.id, p.name.clone())).collect();
        self.rows = list
            .iter()
            .map(|link| {
                let title = link.display_title();
                let mut hay = String::new();
                let proj_name = link
                    .project
                    .and_then(|id| project_names.get(&id))
                    .map(String::as_str)
                    .unwrap_or("");
                for part in [
                    title.as_str(),
                    link.summary.as_str(),
                    link.author.as_str(),
                    link.body.as_str(),
                    link.note.as_str(),
                    link.noise_reason.as_str(),
                    proj_name,
                    link.url.as_str(),
                ] {
                    if !part.is_empty() {
                        hay.push(' ');
                        hay.push_str(part);
                    }
                }
                for u in &link.expanded_urls {
                    hay.push(' ');
                    hay.push_str(u);
                }
                Searchable {
                    title_fold: fold(&title),
                    haystack: fold(&hay),
                    link: link.clone(),
                }
            })
            .collect();
        let valid: HashSet<LinkId> = self.rows.iter().map(|r| r.link.id).collect();
        self.ticked.retain(|id| valid.contains(id));
        self.refilter(window, cx);
    }

    fn matches_scope(&self, link: &SavedLink) -> bool {
        match self.scope {
            Scope::Inbox => !link.archived,
            Scope::Signal => !link.archived && !link.noise,
            Scope::Noise => !link.archived && link.noise,
            Scope::Archived => link.archived,
            Scope::All => true,
        }
    }

    fn refilter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = fold(&self.search.read(cx).value());
        let words: Vec<_> = query.split_whitespace().collect();
        let mut titles = Vec::new();
        let mut others = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            if !self.matches_scope(&row.link) {
                continue;
            }
            let keep_project = match self.project_filter {
                ProjectFilter::All => true,
                ProjectFilter::Unassigned => row.link.project.is_none(),
                ProjectFilter::One(pid) => row.link.project == Some(pid),
            };
            if !keep_project {
                continue;
            }
            if words.is_empty() || has_words(&words, &row.title_fold) {
                titles.push(i);
            } else if words.iter().all(|w| row.haystack.contains(w)) {
                others.push(i);
            }
        }
        titles.extend(others);
        self.lines = titles;
        self.choose(self.cursor, window, cx);
    }

    fn choose(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let prev_id = self.note_for;
        self.cursor = line.min(self.lines.len().saturating_sub(1));
        self.assigning_project = false;
        if !self.lines.is_empty() {
            self.scroll
                .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        }
        let next_id = self.selected().map(|l| l.id);
        if next_id != prev_id {
            self.detail_scroll.set_offset(Default::default());
        }
        self.sync_note_input(window, cx);
        self.load_captured_preview(cx);
        cx.notify();
    }

    fn load_captured_preview(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected().map(|l| (l.id, l.content_saved));
        match selected {
            Some((id, true)) => {
                if self.captured_for == Some((id, true)) {
                    return;
                }
                self.captured_for = Some((id, true));
                self.captured_text = None;
                let Some(dir) = home::home() else {
                    return;
                };
                let num = id.0.max(0) as u64;
                let path = dir.join("links").join(format!("{num}.page.md"));
                let read = cx.background_executor().spawn(async move {
                    let raw = std::fs::read_to_string(&path).ok()?;
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        return None;
                    }
                    let mut chars = trimmed.chars();
                    let mut out: String = chars.by_ref().take(MAX_CAPTURED_PREVIEW_CHARS).collect();
                    if chars.next().is_some() {
                        out.push_str("\n\n… (click Open MD to read the full saved file)");
                    }
                    Some(out)
                });
                self.capture_task = Some(cx.spawn(async move |this, cx| {
                    let text = read.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.captured_for == Some((id, true)) {
                            this.captured_text = text.map(Into::into);
                            cx.notify();
                        }
                    });
                }));
            }
            Some((id, false)) => {
                if self.captured_for != Some((id, false)) || self.captured_text.is_some() {
                    self.captured_for = Some((id, false));
                    self.captured_text = None;
                    self.capture_task = None;
                }
            }
            None => {
                self.captured_for = None;
                self.captured_text = None;
                self.capture_task = None;
            }
        }
    }

    fn sync_note_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected().map(|l| (l.id, l.note.clone()));
        match selected {
            Some((id, note)) if self.note_for != Some(id) => {
                self.note_for = Some(id);
                self.edit_note
                    .update(cx, |input, cx| input.set_value(note, window, cx));
            }
            None if self.note_for.is_some() => {
                self.note_for = None;
                self.edit_note
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
            _ => {}
        }
    }

    fn link_at(&self, line: usize) -> Option<&SavedLink> {
        Some(&self.rows.get(*self.lines.get(line)?)?.link)
    }

    fn selected(&self) -> Option<&SavedLink> {
        self.link_at(self.cursor)
    }

    fn chosen_ids(&self) -> Vec<LinkId> {
        if !self.ticked.is_empty() {
            return self.ticked.clone();
        }
        self.selected().map(|l| vec![l.id]).unwrap_or_default()
    }

    fn tick(&mut self, line: usize, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.link_at(line).map(|l| l.id) else {
            return;
        };
        if let Some(pos) = self.ticked.iter().position(|x| *x == id) {
            self.ticked.remove(pos);
        } else {
            self.ticked.push(id);
        }
        self.choose(line + usize::from(down), window, cx);
    }

    fn is_stacked(&self, avail_width: Pixels) -> bool {
        if avail_width < px(SIDE_BY_SIDE_MIN) {
            return true;
        }
        self.prefer_stacked.unwrap_or(false)
    }

    fn drag_split(&mut self, drag: &DragMoveEvent<SplitEdge>, cx: &mut Context<Self>) {
        let bounds = self.split_bounds.get();
        if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            return;
        }
        if self.is_stacked(bounds.size.width) {
            let max_h = (bounds.size.height - px(MIN_LIST_HEIGHT)).max(px(MIN_READER_HEIGHT));
            let next =
                (bounds.bottom() - drag.event.position.y).clamp(px(MIN_READER_HEIGHT), max_h);
            if next != self.reader_height {
                self.reader_height = next;
                cx.notify();
            }
        } else {
            let max_w = (bounds.size.width - px(MIN_READER_WIDTH)).max(px(MIN_LIST_WIDTH));
            let next = (drag.event.position.x - bounds.origin.x).clamp(px(MIN_LIST_WIDTH), max_w);
            if next != self.list_width {
                self.list_width = next;
                cx.notify();
            }
        }
    }

    fn save_note(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.selected().cloned() else {
            return;
        };
        let next = self.edit_note.read(cx).value().trim().to_owned();
        if next == link.note {
            return;
        }
        let reply = self.store.update(cx, |s, _| {
            s.call(Call::UpdateLink {
                id: link.id,
                note: Some(next),
                archived: None,
                project: None,
                clear_project: false,
                noise: None,
            })
        });
        cx.spawn(async move |this, cx| {
            if let Err(err) = reply.await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(failure(err).into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn assign_project(&mut self, project: Option<ProjectId>, cx: &mut Context<Self>) {
        let ids = self.chosen_ids();
        if ids.is_empty() {
            return;
        }
        self.assigning_project = false;
        let calls: Vec<_> = self.store.update(cx, |s, _| {
            ids.iter()
                .map(|&id| {
                    s.call(Call::UpdateLink {
                        id,
                        note: None,
                        archived: None,
                        project,
                        clear_project: project.is_none(),
                        noise: None,
                    })
                })
                .collect()
        });
        cx.spawn(async move |this, cx| {
            for call in calls {
                if let Err(err) = call.await {
                    let _ = this.update(cx, |this, cx| {
                        this.error = Some(failure(err).into());
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn clear_noise(&mut self, id: LinkId, cx: &mut Context<Self>) {
        let call = self.store.update(cx, |s, _| {
            s.call(Call::UpdateLink {
                id,
                note: None,
                archived: None,
                project: None,
                clear_project: false,
                noise: Some(false),
            })
        });
        cx.spawn(async move |this, cx| {
            if let Err(err) = call.await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(failure(err).into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn cycle_add_project(&mut self, cx: &mut Context<Self>) {
        let projects: Vec<ProjectId> = self.store.read(cx).projects().map(|p| p.id).collect();
        self.add_project = match self.add_project {
            None => projects.first().copied(),
            Some(cur) => projects
                .iter()
                .position(|&p| p == cur)
                .and_then(|i| projects.get(i + 1).copied()),
        };
        cx.notify();
    }

    fn submit_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.add_url.read(cx).value().trim().to_owned();
        if url.is_empty() {
            return;
        }
        let note = self.add_note.read(cx).value().trim().to_owned();
        let project = self.add_project;
        self.error = None;
        let reply = self.store.update(cx, |s, _| {
            s.call(Call::SaveLink {
                url,
                title: None,
                note: (!note.is_empty()).then_some(note),
                source: LinkSource::Manual,
                project,
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(Reply::Link(_)) => {
                        this.add_url.update(cx, |i, cx| i.set_value("", window, cx));
                        this.add_note
                            .update(cx, |i, cx| i.set_value("", window, cx));
                        this.add_project = None;
                        this.adding = false;
                        this.scope = Scope::Inbox;
                        this.rebuild(window, cx);
                        if this.store.read(cx).foreground {
                            window.focus(&this.search.focus_handle(cx), cx);
                        }
                    }
                    Err(err) => this.error = Some(failure(err).into()),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_archive(&mut self, cx: &mut Context<Self>) {
        let ids = self.chosen_ids();
        if ids.is_empty() {
            return;
        }
        let target_archived = self.selected().is_none_or(|l| !l.archived);
        let calls: Vec<_> = self.store.update(cx, |s, _| {
            ids.iter()
                .map(|&id| {
                    s.call(Call::UpdateLink {
                        id,
                        note: None,
                        archived: Some(target_archived),
                        project: None,
                        clear_project: false,
                        noise: None,
                    })
                })
                .collect()
        });
        self.ticked.clear();
        cx.spawn(async move |this, cx| {
            for call in calls {
                if let Err(err) = call.await {
                    let _ = this.update(cx, |this, cx| {
                        this.error = Some(failure(err).into());
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let ids = self.chosen_ids();
        if ids.is_empty() {
            return;
        }
        let calls: Vec<_> = self.store.update(cx, |s, _| {
            ids.iter()
                .map(|&id| s.call(Call::DeleteLink { id }))
                .collect()
        });
        self.ticked.clear();
        cx.spawn(async move |this, cx| {
            for call in calls {
                if let Err(err) = call.await {
                    let _ = this.update(cx, |this, cx| {
                        this.error = Some(failure(err).into());
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn attach(&mut self, project: Option<ProjectId>, cx: &mut Context<Self>) {
        let ids = self.chosen_ids();
        if ids.is_empty() {
            return;
        }
        self.error = None;
        self.picking_project = false;
        let replies: Vec<_> = self.store.update(cx, |s, _| {
            ids.iter()
                .map(|&id| s.call(Call::AttachLink { id, thread: None }))
                .collect()
        });
        self.busy = Some(cx.spawn(async move |this, cx| {
            let mut marks = Vec::new();
            let mut first_error = None;
            for reply in replies {
                match reply.await {
                    Ok(Reply::LinkMark(mark)) => marks.push(mark),
                    Err(err) if first_error.is_none() => first_error = Some(failure(err)),
                    _ => {}
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.ticked.clear();
                if let Some(why) = first_error {
                    this.error = Some(why.into());
                }
                if !marks.is_empty() {
                    let joined = marks.join(" ");
                    if let Some(project) = project {
                        cx.emit(LinksEvent::NewThread {
                            project,
                            marks: joined,
                        });
                    } else {
                        cx.emit(LinksEvent::Attach(joined));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn sync_now(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        let reply = self.store.update(cx, |s, _| s.call(Call::SyncLinks));
        cx.spawn(async move |this, cx| {
            if let Err(err) = reply.await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(failure(err).into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn triage(&mut self, id: Option<LinkId>, cx: &mut Context<Self>) {
        self.error = None;
        let reply = self
            .store
            .update(cx, |s, _| s.call(Call::TriageLink { id }));
        cx.spawn(async move |this, cx| {
            if let Err(err) = reply.await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(failure(err).into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn open_saved_file(&self, id: LinkId, html: bool, cx: &mut Context<Self>) {
        let Some(dir) = home::home() else {
            return;
        };
        let num = id.0.max(0) as u64;
        let path = if html {
            home::link_html(&dir, num)
        } else {
            home::link(&dir, num)
        };
        cx.emit(LinksEvent::OpenFile(
            path.to_string_lossy().into_owned().into(),
        ));
    }

    fn row(&self, line: usize, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let p = cx.palette();
        let store = self.store.read(cx);
        let link = self.link_at(line)?;
        let selected = line == self.cursor;
        let checked = self.ticked.contains(&link.id);
        let title = link.display_title();
        let snippet = if !link.summary.is_empty() {
            link.summary.replace('\n', " ")
        } else if !link.note.is_empty() {
            format!("Note: {}", link.note.replace('\n', " "))
        } else if !link.body.is_empty() {
            link.body.replace('\n', " ")
        } else {
            site(&link.url).to_owned()
        };
        let project_name = link
            .project
            .and_then(|pid| store.projects().find(|pr| pr.id == pid))
            .map(|pr| pr.name.clone());
        let when = age(now().saturating_sub(link.updated_at));
        let used = !link.used_in.is_empty();
        let source = source_label(link.source);
        let bg = if selected { p.selected } else { p.display };
        let hover = p.fill;

        Some(
            div()
                .id(("link-row", line))
                .w_full()
                .h(px(LINK_ROW))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(CONTROL))
                .bg(bg)
                .hover(move |d| d.bg(hover))
                .cursor_pointer()
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.choose(line, w, cx);
                }))
                .child(
                    div()
                        .id(("link-check", line))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            s.tick(line, false, w, cx);
                        }))
                        .child(check(usize::from(checked), 1, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .cut()
                                        .medium()
                                        .text_color(if link.archived || link.noise {
                                            p.text_2
                                        } else {
                                            p.text
                                        })
                                        .child(title),
                                )
                                .child(div().t12().figures().text_color(p.text_3).child(when)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .t12()
                                        .cut()
                                        .text_color(if !link.summary.is_empty() {
                                            p.text_2
                                        } else if !link.note.is_empty() {
                                            p.link
                                        } else {
                                            p.text_2
                                        })
                                        .child(snippet),
                                )
                                .when_some(project_name, |d, name| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(SMALL))
                                            .bg(p.selected)
                                            .t12()
                                            .text_color(p.link)
                                            .child(name),
                                    )
                                })
                                .when(link.content_saved, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(SMALL))
                                            .bg(p.well)
                                            .t12()
                                            .text_color(p.text_2)
                                            .child("MD"),
                                    )
                                })
                                .when(link.noise, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(SMALL))
                                            .bg(p.well)
                                            .t12()
                                            .text_color(p.fault)
                                            .child("Noise"),
                                    )
                                })
                                .when(used, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(SMALL))
                                            .bg(p.well)
                                            .t12()
                                            .text_color(p.text_2)
                                            .child("Used"),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(SMALL))
                                        .bg(p.well)
                                        .t12()
                                        .text_color(p.text_2)
                                        .child(source),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn reader(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let Some(link) = self.selected() else {
            return div()
                .size_full()
                .bg(p.sidebar)
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .text_color(p.text_3)
                .child("Select an item to read its content.");
        };

        let store = self.store.read(cx);
        let projects: Vec<_> = store.projects().cloned().collect();
        let assigned_project = link
            .project
            .and_then(|pid| projects.iter().find(|pr| pr.id == pid).cloned());
        let count_chosen = self.ticked.len().max(1);
        let attach_label = match (&self.active_target, self.ticked.len()) {
            (Some(target), 0 | 1) => format!("Attach to {target}"),
            (Some(target), n) => format!("Attach {n} to {target}"),
            (None, 0 | 1) => "Attach to thread".into(),
            (None, n) => format!("Attach {n} to thread"),
        };
        let direct_project = if self.ticked.len() <= 1 {
            assigned_project
                .as_ref()
                .map(|pr| (pr.id, pr.name.clone()))
                .or_else(|| {
                    (projects.len() == 1).then(|| (projects[0].id, projects[0].name.clone()))
                })
        } else {
            (projects.len() == 1).then(|| (projects[0].id, projects[0].name.clone()))
        };
        let new_label = match &direct_project {
            Some((_, name)) if count_chosen > 1 => format!("New thread in {name} ({count_chosen})"),
            Some((_, name)) => format!("New thread in {name}"),
            None if count_chosen > 1 => format!("New thread ({count_chosen})"),
            None => "New thread".into(),
        };
        let url_open = link.url.clone();
        let archived = link.archived;
        let link_id = link.id;
        let content_saved = link.content_saved;
        let when = age(now().saturating_sub(link.updated_at));
        let source = source_label(link.source);
        let captured = self.captured_text.clone();

        let body_scroll =
            div()
                .id("inbox-reader-body")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.detail_scroll)
                .px(px(18.))
                .py(px(16.))
                .pr(px(18. + GUTTER))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .t16()
                                .bold()
                                .text_color(p.text)
                                .child(link.display_title()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.))
                                .t12()
                                .text_color(p.text_2)
                                .when(!link.author.is_empty(), |d| d.child(link.author.clone()))
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(SMALL))
                                        .bg(p.well)
                                        .child(source),
                                )
                                .when_some(assigned_project.as_ref(), |d, pr| {
                                    d.child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(px(SMALL))
                                            .bg(p.selected)
                                            .text_color(p.link)
                                            .child(pr.name.clone()),
                                    )
                                })
                                .when(content_saved, |d| {
                                    d.child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(px(SMALL))
                                            .bg(p.well)
                                            .child("HTML+MD"),
                                    )
                                })
                                .child(div().figures().text_color(p.text_3).child(when)),
                        ),
                )
                .when(!link.summary.is_empty(), |d| {
                    d.child(
                        div()
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(CONTROL))
                            .bg(p.display)
                            .border_l_2()
                            .border_color(p.focus)
                            .t13()
                            .text_color(p.text)
                            .child(link.summary.clone()),
                    )
                })
                .when(link.noise, |d| {
                    let msg = if link.noise_reason.is_empty() {
                        "Flagged as low-signal / noise by triage.".to_owned()
                    } else {
                        format!("Flagged as noise: {}", link.noise_reason)
                    };
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(CONTROL))
                            .bg(p.display)
                            .t12()
                            .text_color(p.fault)
                            .child(msg)
                            .child(button("not-noise", "Not noise", Look::Ghost, cx).on_click(
                                cx.listener(move |s, _, _, cx| s.clear_noise(link_id, cx)),
                            )),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("detail-open-url")
                                .t12()
                                .text_color(p.link)
                                .cursor_pointer()
                                .hover(|d| d.underline())
                                .on_click(move |_, _, cx| cx.open_url(&url_open))
                                .child(link.url.clone()),
                        )
                        .child(
                            div()
                                .id("detail-open-md")
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(SMALL))
                                .bg(p.well)
                                .t12()
                                .text_color(p.text_2)
                                .cursor_pointer()
                                .hover(|d| d.underline())
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.open_saved_file(link_id, false, cx);
                                }))
                                .child("Open MD"),
                        )
                        .when(content_saved, |d| {
                            d.child(
                                div()
                                    .id("detail-open-html")
                                    .px(px(7.))
                                    .py(px(2.))
                                    .rounded(px(SMALL))
                                    .bg(p.well)
                                    .t12()
                                    .text_color(p.link)
                                    .cursor_pointer()
                                    .hover(|d| d.underline())
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.open_saved_file(link_id, true, cx);
                                    }))
                                    .child("Open HTML"),
                            )
                        })
                        .children(link.expanded_urls.iter().enumerate().map(|(i, u)| {
                            let target = u.clone();
                            let short = u
                                .strip_prefix("https://")
                                .or_else(|| u.strip_prefix("http://"))
                                .unwrap_or(u)
                                .to_owned();
                            div()
                                .id(("expanded-url", i))
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(SMALL))
                                .bg(p.well)
                                .t12()
                                .text_color(p.link)
                                .cursor_pointer()
                                .hover(|d| d.underline())
                                .on_click(move |_, _, cx| cx.open_url(&target))
                                .child(short)
                        })),
                )
                .when(!link.body.is_empty(), |d| {
                    d.child(div().t14().text_color(p.text).child(link.body.clone()))
                })
                .when_some(captured, |d, md| {
                    d.child(
                        div()
                            .rounded(px(CONTROL))
                            .border_1()
                            .border_color(p.line)
                            .bg(p.display)
                            .p(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .t12()
                                    .bold()
                                    .text_color(p.text_2)
                                    .child("Saved page content"),
                            )
                            .child(div().t13().text_color(p.text_2).child(md)),
                    )
                })
                .when(!link.used_in.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(div().t12().text_color(p.text_3).child("Used in:"))
                            .children(link.used_in.iter().filter_map(|&tid| {
                                let thread = store.thread(tid)?;
                                let label = if thread.title.is_empty() {
                                    format!("Thread #{}", tid.0)
                                } else {
                                    thread.title.clone()
                                };
                                Some(
                                    div()
                                        .id(("used-thread", tid.0 as usize))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(SMALL))
                                        .bg(p.well)
                                        .t12()
                                        .text_color(p.text_2)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(LinksEvent::OpenThread(tid));
                                        }))
                                        .child(label),
                                )
                            })),
                    )
                });

        let footer = div()
            .flex_none()
            .border_t_1()
            .border_color(p.line)
            .bg(p.sidebar)
            .px(px(16.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        field(false, cx)
                            .flex_1()
                            .h(px(HEIGHT))
                            .px(px(8.))
                            .bg(p.display)
                            .flex()
                            .items_center()
                            .child(input(&self.edit_note, false, cx).t12()),
                    )
                    .when(!projects.is_empty(), |d| {
                        let label = match &assigned_project {
                            Some(pr) => format!("Project: {}", pr.name),
                            None => "Assign project".into(),
                        };
                        d.child(
                            button("assign-project-toggle", label, Look::Secondary, cx).on_click(
                                cx.listener(|s, _, _, cx| {
                                    s.assigning_project = !s.assigning_project;
                                    cx.notify();
                                }),
                            ),
                        )
                    }),
            )
            .when(self.assigning_project && !projects.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .p(px(8.))
                        .rounded(px(CONTROL))
                        .bg(p.display)
                        .border_1()
                        .border_color(p.line)
                        .child(div().t12().text_color(p.text_2).child("Assign to project:"))
                        .child(
                            button(
                                "assign-proj-none",
                                "None (inbox)",
                                if link.project.is_none() {
                                    Look::Primary
                                } else {
                                    Look::Secondary
                                },
                                cx,
                            )
                            .on_click(cx.listener(|s, _, _, cx| s.assign_project(None, cx))),
                        )
                        .children(projects.iter().map(|project| {
                            let pid = project.id;
                            let chosen = link.project == Some(pid);
                            button(
                                ("assign-proj", pid.0 as usize),
                                project.name.clone(),
                                if chosen {
                                    Look::Primary
                                } else {
                                    Look::Secondary
                                },
                                cx,
                            )
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.assign_project(Some(pid), cx)),
                            )
                        })),
                )
            })
            .when(self.picking_project && projects.len() > 1, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .p(px(8.))
                        .rounded(px(CONTROL))
                        .bg(p.display)
                        .border_1()
                        .border_color(p.line)
                        .child(div().t12().text_color(p.text_2).child("Start thread in:"))
                        .children(projects.iter().map(|project| {
                            let pid = project.id;
                            button(
                                ("pick-proj", pid.0 as usize),
                                project.name.clone(),
                                Look::Secondary,
                                cx,
                            )
                            .on_click(cx.listener(move |s, _, _, cx| s.attach(Some(pid), cx)))
                        })),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .when(self.active_target.is_some(), |d| {
                                d.child(
                                    button("attach-link", attach_label, Look::Primary, cx)
                                        .debug_selector(|| "attach link".into())
                                        .on_click(cx.listener(|s, _, _, cx| s.attach(None, cx))),
                                )
                            })
                            .when(!projects.is_empty(), |d| {
                                let target_pid = direct_project.map(|(pid, _)| pid);
                                d.child(
                                    button(
                                        "new-thread-link",
                                        new_label,
                                        if self.active_target.is_some() {
                                            Look::Secondary
                                        } else {
                                            Look::Primary
                                        },
                                        cx,
                                    )
                                    .debug_selector(|| "new thread from link".into())
                                    .on_click(cx.listener(
                                        move |s, _, _, cx| {
                                            if let Some(pid) = target_pid {
                                                s.attach(Some(pid), cx);
                                            } else {
                                                s.picking_project = !s.picking_project;
                                                cx.notify();
                                            }
                                        },
                                    )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                button(
                                    "triage-one-link",
                                    if link.triaged { "Re-triage" } else { "Triage" },
                                    Look::Ghost,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |s, _, _, cx| {
                                        s.triage(Some(link_id), cx);
                                    },
                                )),
                            )
                            .child(
                                button(
                                    "archive-link",
                                    if archived { "Move to inbox" } else { "Archive" },
                                    Look::Ghost,
                                    cx,
                                )
                                .on_click(cx.listener(|s, _, _, cx| s.toggle_archive(cx))),
                            )
                            .child(
                                button("delete-link", "Delete", Look::Ghost, cx)
                                    .on_click(cx.listener(|s, _, _, cx| s.delete_selected(cx))),
                            ),
                    ),
            );

        div()
            .size_full()
            .bg(p.sidebar)
            .flex()
            .flex_col()
            .min_h_0()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(body_scroll)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(Scrollbar::vertical(&self.detail_scroll)),
                    ),
            )
            .child(footer)
    }
}

impl Render for Links {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let store = self.store.read(cx);
        let sync = store.link_sync().clone();
        let projects: Vec<_> = store.projects().cloned().collect();
        let inbox_n = self.rows.iter().filter(|r| !r.link.archived).count() as u64;
        let signal_n = self
            .rows
            .iter()
            .filter(|r| !r.link.archived && !r.link.noise)
            .count() as u64;
        let noise_n = self
            .rows
            .iter()
            .filter(|r| !r.link.archived && r.link.noise)
            .count() as u64;
        let archived_n = self.rows.iter().filter(|r| r.link.archived).count() as u64;
        let all_n = self.rows.len() as u64;

        let mut per_project: BTreeMap<ProjectId, u64> = BTreeMap::new();
        let mut unassigned_n = 0u64;
        for row in &self.rows {
            if !self.matches_scope(&row.link) {
                continue;
            }
            match row.link.project {
                Some(pid) => *per_project.entry(pid).or_default() += 1,
                None => unassigned_n += 1,
            }
        }
        let has_project_clusters =
            !per_project.is_empty() || !matches!(self.project_filter, ProjectFilter::All);

        let add_project_label = match self
            .add_project
            .and_then(|pid| projects.iter().find(|pr| pr.id == pid))
        {
            Some(pr) => format!("Project: {}", pr.name),
            None => "Project: Inbox".into(),
        };

        let scope_tab = |id: &'static str, label: String, scope: Scope| {
            let active = self.scope == scope;
            action(id, if active { Look::Secondary } else { Look::Ghost }, cx)
                .px(px(10.))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.scope = scope;
                    s.cursor = 0;
                    s.refilter(w, cx);
                }))
        };

        let status_note = if sync.syncing {
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .t12()
                    .text_color(p.text_2)
                    .child(Spinner)
                    .child("Syncing bookmarks…"),
            )
        } else if sync.triaging > 0 {
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .t12()
                    .text_color(p.text_2)
                    .child(Spinner)
                    .child(format!("Triaging {}…", sync.triaging)),
            )
        } else if let Some(err) = self.error.as_deref().or(sync.last_error.as_deref()) {
            Some(div().t12().text_color(p.fault).cut().child(err.to_owned()))
        } else if let Some(at) = sync.last_at {
            let when = age(now().saturating_sub(at));
            let added = if sync.last_added > 0 {
                format!(", {} new", count(sync.last_added as u64))
            } else {
                String::new()
            };
            Some(
                div()
                    .t12()
                    .text_color(p.text_3)
                    .child(format!("Synced {when} ago{added}")),
            )
        } else {
            None
        };

        let measured = self.split_bounds.get();
        let avail_w = if measured.size.width > px(0.) {
            measured.size.width
        } else {
            window.viewport_size().width
        };
        let avail_h = if measured.size.height > px(0.) {
            measured.size.height
        } else {
            (window.viewport_size().height - px(160.)).max(px(400.))
        };
        let stacked = self.is_stacked(avail_w);
        let can_switch_split = avail_w >= px(SIDE_BY_SIDE_MIN);
        let list_w = self.list_width.clamp(
            px(MIN_LIST_WIDTH),
            (avail_w - px(MIN_READER_WIDTH)).max(px(MIN_LIST_WIDTH)),
        );
        let reader_h = self.reader_height.clamp(
            px(MIN_READER_HEIGHT),
            (avail_h - px(MIN_LIST_HEIGHT)).max(px(MIN_READER_HEIGHT)),
        );
        let bounds_cell = self.split_bounds.clone();
        let focus_line = p.focus;
        let idle_line = p.line;

        let rows = uniform_list(
            "links-list",
            self.lines.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|line| s.row(line, cx)).collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();

        let list_pane = div()
            .min_h_0()
            .min_w_0()
            .relative()
            .when(self.lines.is_empty(), |d| d.flex_1())
            .when(!self.lines.is_empty() && !stacked, |d| {
                d.flex_none().w(list_w).h_full()
            })
            .when(!self.lines.is_empty() && stacked, |d| {
                d.flex_1().w_full().min_h(px(MIN_LIST_HEIGHT))
            })
            .map(|d| {
                if self.loading && self.rows.is_empty() {
                    d.flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .text_color(p.text_2)
                        .child(Spinner)
                        .child("Loading inbox…")
                } else if self.lines.is_empty() {
                    let query = self.search.read(cx).value();
                    let msg = if !query.trim().is_empty() {
                        format!("No item matches \"{}\".", query.trim())
                    } else if self.scope == Scope::Archived {
                        "No archived items yet.".into()
                    } else if self.scope == Scope::Noise {
                        "No items flagged as noise.".into()
                    } else {
                        "Inbox is empty. Share from Android, click Sync bookmarks, or paste a URL above.".into()
                    };
                    d.flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .px(px(24.))
                        .child(
                            div()
                                .max_w(px(420.))
                                .rounded(px(CARD))
                                .p(px(16.))
                                .text_center()
                                .text_color(p.text_2)
                                .child(msg),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .t12()
                                .text_color(p.text_3)
                                .child(keycap("Tab", cx))
                                .child("Multi-select")
                                .child(keycap("Enter", cx))
                                .child("Attach"),
                        )
                } else {
                    d.px(px(10.))
                        .py(px(8.))
                        .pr(px(10. + GUTTER))
                        .child(rows)
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .child(Scrollbar::vertical(&self.scroll)),
                        )
                }
            });

        let split_body = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .relative()
            .flex()
            .when(stacked, |d| d.flex_col())
            .on_drag_move(cx.listener(|s, drag: &DragMoveEvent<SplitEdge>, _, cx| {
                s.drag_split(drag, cx);
            }))
            .child(
                canvas(move |bounds, _, _| bounds_cell.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(list_pane)
            .when(!self.lines.is_empty(), |d| {
                let reader_pane = if stacked {
                    let edge = div()
                        .id("inbox-split-edge")
                        .group("inbox-split-edge")
                        .debug_selector(|| "inbox split edge".into())
                        .absolute()
                        .left_0()
                        .top(px(-5.))
                        .h(px(10.))
                        .w_full()
                        .occlude()
                        .cursor_row_resize()
                        .on_drag(SplitEdge, |_, _, _, cx| cx.new(|_| EmptyView))
                        .child(
                            div()
                                .mt(px(4.))
                                .h(px(2.))
                                .w_full()
                                .bg(idle_line)
                                .group_hover("inbox-split-edge", move |s| s.bg(focus_line)),
                        );
                    div()
                        .flex_none()
                        .w_full()
                        .h(reader_h)
                        .min_h(px(MIN_READER_HEIGHT))
                        .relative()
                        .child(self.reader(cx))
                        .child(edge)
                } else {
                    let edge = div()
                        .id("inbox-split-edge")
                        .group("inbox-split-edge")
                        .debug_selector(|| "inbox split edge".into())
                        .absolute()
                        .top_0()
                        .left(px(-5.))
                        .w(px(10.))
                        .h_full()
                        .occlude()
                        .cursor_col_resize()
                        .on_drag(SplitEdge, |_, _, _, cx| cx.new(|_| EmptyView))
                        .child(
                            div()
                                .ml(px(4.))
                                .w(px(2.))
                                .h_full()
                                .bg(idle_line)
                                .group_hover("inbox-split-edge", move |s| s.bg(focus_line)),
                        );
                    div()
                        .flex_1()
                        .min_w(px(MIN_READER_WIDTH))
                        .h_full()
                        .relative()
                        .child(self.reader(cx))
                        .child(edge)
                };
                d.child(reader_pane)
            });

        div()
            .debug_selector(|| "links view".into())
            .key_context(context::LINKS)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(p.display)
            .on_action(cx.listener(|s, _: &keys::Up, w, cx| {
                s.choose(s.cursor.saturating_sub(1), w, cx);
            }))
            .on_action(cx.listener(|s, _: &keys::Down, w, cx| s.choose(s.cursor + 1, w, cx)))
            .on_action(cx.listener(|s, _: &keys::PageUp, w, cx| {
                s.choose(s.cursor.saturating_sub(8), w, cx);
            }))
            .on_action(cx.listener(|s, _: &keys::PageDown, w, cx| {
                s.choose(s.cursor + 8, w, cx);
            }))
            .on_action(cx.listener(|s, _: &keys::TickTab, w, cx| {
                s.tick(s.cursor, true, w, cx);
            }))
            .on_action(cx.listener(|s, _: &keys::Pick, w, cx| {
                if s.add_url.focus_handle(cx).is_focused(w)
                    || s.add_note.focus_handle(cx).is_focused(w)
                {
                    s.submit_add(w, cx);
                } else if s.edit_note.focus_handle(cx).is_focused(w) {
                    s.save_note(w, cx);
                    w.focus(&s.search.focus_handle(cx), cx);
                } else if s.active_target.is_some() {
                    s.attach(None, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &keys::Back, _, cx| cx.emit(LinksEvent::Close)))
            .child(
                div()
                    .h(px(BAR))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(16.))
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .min_w_0()
                            .child(icon("bc/inbox.svg", 16., p.text_2))
                            .child(div().t14().bold().child("Inbox"))
                            .children(status_note),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .when(can_switch_split, |d| {
                                d.child(
                                    button(
                                        "inbox-layout-toggle",
                                        if stacked { "Side view" } else { "Bottom view" },
                                        Look::Ghost,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |s, _, _, cx| {
                                            s.prefer_stacked = Some(!stacked);
                                            cx.notify();
                                        },
                                    )),
                                )
                            })
                            .child(
                                button("sync-links", "Sync bookmarks", Look::Secondary, cx)
                                    .debug_selector(|| "sync bookmarks".into())
                                    .when(sync.syncing, |d| d.opacity(0.5))
                                    .on_click(cx.listener(|s, _, _, cx| s.sync_now(cx))),
                            )
                            .child(
                                button("triage-all-links", "Triage", Look::Secondary, cx)
                                    .when(sync.triaging > 0, |d| d.opacity(0.5))
                                    .on_click(cx.listener(|s, _, _, cx| s.triage(None, cx))),
                            )
                            .child(
                                button("add-link-toggle", "Add link", Look::Secondary, cx)
                                    .debug_selector(|| "add link".into())
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        s.adding = !s.adding;
                                        if s.adding {
                                            w.focus(&s.add_url.focus_handle(cx), cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                action("link-settings", Look::Ghost, cx)
                                    .px(px(8.))
                                    .child(icon("icons/settings.svg", 16., p.text_2))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(LinksEvent::OpenSettings);
                                    })),
                            ),
                    ),
            )
            .when(self.adding, |d| {
                d.child(
                    div()
                        .flex_none()
                        .px(px(16.))
                        .py(px(10.))
                        .bg(p.sidebar)
                        .border_b_1()
                        .border_color(p.line)
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            field(self.add_url.focus_handle(cx).is_focused(window), cx)
                                .flex_1()
                                .h(px(HEIGHT))
                                .px(px(8.))
                                .bg(p.display)
                                .flex()
                                .items_center()
                                .child(input(&self.add_url, false, cx).t13()),
                        )
                        .child(
                            field(self.add_note.focus_handle(cx).is_focused(window), cx)
                                .flex_1()
                                .h(px(HEIGHT))
                                .px(px(8.))
                                .bg(p.display)
                                .flex()
                                .items_center()
                                .child(input(&self.add_note, false, cx).t13()),
                        )
                        .when(!projects.is_empty(), |d| {
                            d.child(
                                button("add-link-project", add_project_label, Look::Secondary, cx)
                                    .on_click(cx.listener(|s, _, _, cx| s.cycle_add_project(cx))),
                            )
                        })
                        .child(
                            button("save-link", "Save", Look::Primary, cx)
                                .on_click(cx.listener(|s, _, w, cx| s.submit_add(w, cx))),
                        ),
                )
            })
            .child(
                div()
                    .flex_none()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                field(self.search.focus_handle(cx).is_focused(window), cx)
                                    .flex_1()
                                    .h(px(HEIGHT))
                                    .px(px(8.))
                                    .bg(p.sidebar)
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(icon("icons/search.svg", 16., p.text_3))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(input(&self.search, false, cx).t13()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(scope_tab(
                                        "scope-inbox",
                                        format!("Inbox ({})", count(inbox_n)),
                                        Scope::Inbox,
                                    ))
                                    .when(
                                        noise_n > 0
                                            || matches!(self.scope, Scope::Signal | Scope::Noise),
                                        |d| {
                                            d.child(scope_tab(
                                                "scope-signal",
                                                format!("Signal ({})", count(signal_n)),
                                                Scope::Signal,
                                            ))
                                            .child(
                                                scope_tab(
                                                    "scope-noise",
                                                    format!("Noise ({})", count(noise_n)),
                                                    Scope::Noise,
                                                ),
                                            )
                                        },
                                    )
                                    .child(scope_tab(
                                        "scope-archived",
                                        format!("Archived ({})", count(archived_n)),
                                        Scope::Archived,
                                    ))
                                    .child(scope_tab(
                                        "scope-all",
                                        format!("All ({})", count(all_n)),
                                        Scope::All,
                                    )),
                            ),
                    )
                    .when(has_project_clusters, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    action(
                                        "proj-filter-all",
                                        if self.project_filter == ProjectFilter::All {
                                            Look::Secondary
                                        } else {
                                            Look::Ghost
                                        },
                                        cx,
                                    )
                                    .px(px(8.))
                                    .child("All projects")
                                    .on_click(cx.listener(
                                        |s, _, w, cx| {
                                            s.project_filter = ProjectFilter::All;
                                            s.cursor = 0;
                                            s.refilter(w, cx);
                                        },
                                    )),
                                )
                                .when(
                                    unassigned_n > 0
                                        || self.project_filter == ProjectFilter::Unassigned,
                                    |d| {
                                        d.child(
                                            action(
                                                "proj-filter-none",
                                                if self.project_filter == ProjectFilter::Unassigned
                                                {
                                                    Look::Secondary
                                                } else {
                                                    Look::Ghost
                                                },
                                                cx,
                                            )
                                            .px(px(8.))
                                            .child(format!("Unassigned ({})", count(unassigned_n)))
                                            .on_click(
                                                cx.listener(|s, _, w, cx| {
                                                    s.project_filter = ProjectFilter::Unassigned;
                                                    s.cursor = 0;
                                                    s.refilter(w, cx);
                                                }),
                                            ),
                                        )
                                    },
                                )
                                .children(projects.iter().filter_map(|pr| {
                                    let n = per_project.get(&pr.id).copied().unwrap_or(0);
                                    let active = self.project_filter == ProjectFilter::One(pr.id);
                                    if n == 0 && !active {
                                        return None;
                                    }
                                    let pid = pr.id;
                                    Some(
                                        action(
                                            ("proj-filter", pid.0 as usize),
                                            if active { Look::Secondary } else { Look::Ghost },
                                            cx,
                                        )
                                        .px(px(8.))
                                        .child(format!("{} ({})", pr.name, count(n)))
                                        .on_click(
                                            cx.listener(move |s, _, w, cx| {
                                                s.project_filter = ProjectFilter::One(pid);
                                                s.cursor = 0;
                                                s.refilter(w, cx);
                                            }),
                                        ),
                                    )
                                })),
                        )
                    }),
            )
            .child(split_body)
            .when(!self.lines.is_empty(), |d| {
                let summary = if !self.ticked.is_empty() {
                    format!(
                        "{}, {} ticked",
                        counted(self.lines.len() as u64, "item"),
                        count(self.ticked.len() as u64)
                    )
                } else {
                    counted(self.lines.len() as u64, "item")
                };
                d.child(
                    div()
                        .h(px(28.))
                        .flex_none()
                        .px(px(16.))
                        .border_t_1()
                        .border_color(p.line)
                        .flex()
                        .items_center()
                        .justify_between()
                        .t12()
                        .text_color(p.text_3)
                        .child(summary)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(keycap("Tab", cx))
                                .child("Tick")
                                .child(keycap("Enter", cx))
                                .child("Attach")
                                .child(keycap("Esc", cx))
                                .child("Back"),
                        ),
                )
            })
    }
}
