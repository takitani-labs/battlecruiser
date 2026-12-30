//! Sidebar Links Inbox view: virtualized, searchable list of saved tweets and web links.

use super::accounts::check;
use super::sessions::failure;
use super::*;
use crate::format::{age, count, counted, now};
use crate::rank::{fold, has_words};
use crate::theme::{CARD, CONTROL, GUTTER, HEIGHT, SMALL};
use crate::widgets::{Spinner, button, field, input, keycap};
use bc_proto::{Call, LinkId, LinkSource, ProjectId, Reply, SavedLink, ThreadId, host};
use gpui::{EventEmitter, ScrollStrategy, SharedString, UniformListScrollHandle, uniform_list};
use gpui_component::scroll::Scrollbar;
use std::collections::HashSet;

const LINK_ROW: f32 = 56.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Inbox,
    Archived,
    All,
}

pub(super) enum LinksEvent {
    Attach(String),
    NewThread { project: ProjectId, marks: String },
    OpenThread(ThreadId),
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
    picking_project: bool,
    scope: Scope,
    rows: Vec<Searchable>,
    lines: Vec<usize>,
    cursor: usize,
    ticked: Vec<LinkId>,
    scroll: UniformListScrollHandle,
    loading: bool,
    busy: Option<Task<()>>,
    error: Option<SharedString>,
    active_target: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Links {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter by tweet text, author, note or URL")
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
            picking_project: false,
            scope: Scope::Inbox,
            rows: vec![],
            lines: vec![],
            cursor: 0,
            ticked: vec![],
            scroll: UniformListScrollHandle::new(),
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
        let Some(list) = self.store.read(cx).links() else {
            return;
        };
        self.rows = list
            .iter()
            .map(|link| {
                let title = link.display_title();
                let mut hay = String::new();
                for part in [
                    title.as_str(),
                    link.author.as_str(),
                    link.body.as_str(),
                    link.note.as_str(),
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

    fn refilter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = fold(&self.search.read(cx).value());
        let words: Vec<_> = query.split_whitespace().collect();
        let mut titles = Vec::new();
        let mut others = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            let keep = match self.scope {
                Scope::Inbox => !row.link.archived,
                Scope::Archived => row.link.archived,
                Scope::All => true,
            };
            if !keep {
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
        self.cursor = line.min(self.lines.len().saturating_sub(1));
        if !self.lines.is_empty() {
            self.scroll
                .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        }
        self.sync_note_input(window, cx);
        cx.notify();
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

    fn submit_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.add_url.read(cx).value().trim().to_owned();
        if url.is_empty() {
            return;
        }
        let note = self.add_note.read(cx).value().trim().to_owned();
        self.error = None;
        let reply = self.store.update(cx, |s, _| {
            s.call(Call::SaveLink {
                url,
                title: None,
                note: (!note.is_empty()).then_some(note),
                source: LinkSource::Manual,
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
                        this.adding = false;
                        this.scope = Scope::Inbox;
                        this.rebuild(window, cx);
                        window.focus(&this.search.focus_handle(cx), cx);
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

    fn row(&self, line: usize, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let p = cx.palette();
        let link = self.link_at(line)?;
        let selected = line == self.cursor;
        let checked = self.ticked.contains(&link.id);
        let title = link.display_title();
        let snippet = if !link.note.is_empty() {
            format!("Note: {}", link.note.replace('\n', " "))
        } else if !link.body.is_empty() {
            link.body.replace('\n', " ")
        } else {
            site(&link.url).to_owned()
        };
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
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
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
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .cut()
                                        .medium()
                                        .text_color(if link.archived { p.text_2 } else { p.text })
                                        .child(title),
                                )
                                .when(used, |d| {
                                    d.child(
                                        div()
                                            .px(px(6.))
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
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(SMALL))
                                        .bg(p.well)
                                        .t12()
                                        .text_color(p.text_2)
                                        .child(source),
                                )
                                .child(div().t12().figures().text_color(p.text_3).child(when)),
                        )
                        .child(
                            div()
                                .t12()
                                .cut()
                                .text_color(if !link.note.is_empty() {
                                    p.link
                                } else {
                                    p.text_2
                                })
                                .child(snippet),
                        ),
                )
                .into_any_element(),
        )
    }

    fn detail(&self, cx: &Context<Self>) -> Option<Div> {
        let p = cx.palette();
        let link = self.selected()?;
        let store = self.store.read(cx);
        let projects: Vec<_> = store.projects().cloned().collect();
        let count_chosen = self.ticked.len().max(1);
        let attach_label = match (&self.active_target, self.ticked.len()) {
            (Some(target), 0 | 1) => format!("Attach to {target}"),
            (Some(target), n) => format!("Attach {n} to {target}"),
            (None, 0 | 1) => "Attach to thread".into(),
            (None, n) => format!("Attach {n} to thread"),
        };
        let new_label = if projects.len() == 1 {
            format!("New thread in {}", projects[0].name)
        } else {
            format!(
                "New thread{}",
                if count_chosen > 1 {
                    format!(" ({count_chosen})")
                } else {
                    String::new()
                }
            )
        };
        let url_open = link.url.clone();
        let archived = link.archived;

        Some(
            div()
                .flex_none()
                .border_t_1()
                .border_color(p.line)
                .bg(p.sidebar)
                .px(px(16.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .cut()
                                .medium()
                                .text_color(p.text)
                                .child(link.display_title()),
                        )
                        .when(!link.author.is_empty(), |d| {
                            d.child(div().t12().text_color(p.text_2).child(link.author.clone()))
                        }),
                )
                .when(!link.body.is_empty(), |d| {
                    d.child(
                        div()
                            .max_h(px(110.))
                            .overflow_hidden()
                            .t13()
                            .text_color(p.text)
                            .child(link.body.clone()),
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
                        .children(link.expanded_urls.iter().enumerate().map(|(i, u)| {
                            let target = u.clone();
                            let short = u
                                .strip_prefix("https://")
                                .or_else(|| u.strip_prefix("http://"))
                                .unwrap_or(u)
                                .to_owned();
                            div()
                                .id(("expanded-url", i))
                                .px(px(6.))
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
                })
                .child(
                    field(false, cx)
                        .h(px(HEIGHT))
                        .px(px(8.))
                        .bg(p.display)
                        .flex()
                        .items_center()
                        .child(input(&self.edit_note, false, cx).t12()),
                )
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
                                .items_center()
                                .gap(px(8.))
                                .when(self.active_target.is_some(), |d| {
                                    d.child(
                                        button("attach-link", attach_label, Look::Primary, cx)
                                            .debug_selector(|| "attach link".into())
                                            .on_click(
                                                cx.listener(|s, _, _, cx| s.attach(None, cx)),
                                            ),
                                    )
                                })
                                .when(!projects.is_empty(), |d| {
                                    let only = (projects.len() == 1).then(|| projects[0].id);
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
                                        .on_click(
                                            cx.listener(move |s, _, _, cx| {
                                                if let Some(pid) = only {
                                                    s.attach(Some(pid), cx);
                                                } else {
                                                    s.picking_project = !s.picking_project;
                                                    cx.notify();
                                                }
                                            }),
                                        ),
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
                ),
        )
    }
}

impl Render for Links {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let sync = self.store.read(cx).link_sync().clone();
        let inbox_n = self.rows.iter().filter(|r| !r.link.archived).count() as u64;
        let archived_n = self.rows.iter().filter(|r| r.link.archived).count() as u64;
        let all_n = self.rows.len() as u64;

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

        let rows = uniform_list(
            "links-list",
            self.lines.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|line| s.row(line, cx)).collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();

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
                            .child(icon("icons/globe.svg", 16., p.text_2))
                            .child(div().t14().bold().child("Links inbox"))
                            .children(status_note),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                button("sync-links", "Sync bookmarks", Look::Secondary, cx)
                                    .debug_selector(|| "sync bookmarks".into())
                                    .when(sync.syncing, |d| d.opacity(0.5))
                                    .on_click(cx.listener(|s, _, _, cx| s.sync_now(cx))),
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
                            .child(div().flex_1().min_w_0().child(input(&self.search, false, cx).t13())),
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
            .child(div().flex_1().min_h_0().relative().map(|d| {
                if self.loading && self.rows.is_empty() {
                    d.flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .text_color(p.text_2)
                        .child(Spinner)
                        .child("Loading links…")
                } else if self.lines.is_empty() {
                    let query = self.search.read(cx).value();
                    let msg = if !query.trim().is_empty() {
                        format!("No link matches \"{}\".", query.trim())
                    } else if self.scope == Scope::Archived {
                        "No archived links yet.".into()
                    } else {
                        "No links in the inbox yet. Share from Android, click Sync bookmarks, or paste a URL above.".into()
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
                    d.px(px(12.))
                        .py(px(8.))
                        .pr(px(12. + GUTTER))
                        .child(rows)
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .child(Scrollbar::vertical(&self.scroll)),
                        )
                }
            }))
            .children(self.detail(cx))
            .when(!self.lines.is_empty(), |d| {
                let summary = if !self.ticked.is_empty() {
                    format!(
                        "{}, {} ticked",
                        counted(self.lines.len() as u64, "link"),
                        count(self.ticked.len() as u64)
                    )
                } else {
                    counted(self.lines.len() as u64, "link")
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
