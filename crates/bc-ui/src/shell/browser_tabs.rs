use super::accounts::check;
use super::sessions::failure;
use super::*;
use crate::format::{count, counted};
use crate::rank::{fold, has_words};
use crate::theme::GUTTER;
use crate::widgets::{ROW, Spinner, button, input, keycap, list_row};
use bc_proto::{BrowserTab, Call, Reply, host};
use gpui::{EventEmitter, ScrollStrategy, UniformListScrollHandle, uniform_list};
use gpui_component::scroll::Scrollbar;
use std::collections::{HashMap, HashSet};

struct Row {
    tab: BrowserTab,
    title: String,
    address: String,
}

fn site(address: &str) -> &str {
    let site = host(address).unwrap_or(address);
    site.strip_prefix("www.").unwrap_or(site)
}

fn rows(tabs: Vec<BrowserTab>) -> Vec<Row> {
    let mut rows: Vec<_> = tabs
        .into_iter()
        .map(|tab| Row {
            title: fold(&tab.title),
            address: fold(&tab.address),
            tab,
        })
        .collect();
    rows.sort_by(|a, b| {
        site(&a.address)
            .cmp(site(&b.address))
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.tab.address.cmp(&b.tab.address))
    });
    rows
}

fn matching(rows: &[Row], filter: &str) -> Vec<usize> {
    let filter = fold(filter);
    let words: Vec<_> = filter.split_whitespace().collect();
    let mut titles = Vec::new();
    let mut others = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if has_words(&words, &row.title) {
            titles.push(index);
        } else if words
            .iter()
            .all(|w| row.title.contains(w) || row.address.contains(w))
        {
            others.push(index);
        }
    }
    titles.extend(others);
    titles
}

enum State {
    Listing {
        slow: bool,
        _delay: Task<()>,
        _request: Task<()>,
    },
    Failed(String),
    Ready,
    Reading(Task<()>),
}

pub(super) struct BrowserTabs {
    store: Entity<Store>,
    field: Entity<InputState>,
    _typing: Subscription,
    state: State,
    rows: Vec<Row>,
    unsure: usize,
    lines: Vec<usize>,
    cursor: usize,
    scroll: UniformListScrollHandle,
    ticked: Vec<String>,
    errors: HashMap<String, String>,
}

pub(super) struct Added {
    pub marks: String,
    pub done: bool,
}

impl EventEmitter<Added> for BrowserTabs {}

impl BrowserTabs {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter by title or address"));
        let typing = cx.subscribe(&field, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.refilter(cx);
            }
        });
        let mut this = Self {
            store,
            field,
            _typing: typing,
            state: State::Ready,
            rows: vec![],
            unsure: 0,
            lines: vec![],
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            ticked: vec![],
            errors: HashMap::new(),
        };
        this.request(cx);
        this
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.field.focus_handle(cx), cx);
    }

    fn request(&mut self, cx: &mut Context<Self>) {
        self.rows.clear();
        self.lines.clear();
        self.errors.clear();
        let reply = self.store.update(cx, |store, _| store.call(Call::Tabs));
        let delay = cx.spawn(async |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let State::Listing { slow, .. } = &mut this.state {
                    *slow = true;
                    cx.notify();
                }
            });
        });
        let request = cx.spawn(async move |this, cx| {
            let result = match reply.await {
                Ok(Reply::Tabs { list, unsure }) => {
                    let rows = cx.background_spawn(async move { rows(list) }).await;
                    Ok((rows, unsure))
                }
                Ok(_) => Err("The daemon didn't send the tabs.".into()),
                Err(error) => Err(failure(error)),
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((rows, unsure)) => {
                        if !this.ticked.is_empty() {
                            let ids: HashSet<_> = rows.iter().map(|row| &row.tab.id).collect();
                            this.ticked.retain(|id| ids.contains(id));
                        }
                        this.rows = rows;
                        this.unsure = unsure;
                        this.state = State::Ready;
                        this.refilter(cx);
                    }
                    Err(error) => this.state = State::Failed(error),
                }
                cx.notify();
            });
        });
        self.state = State::Listing {
            slow: false,
            _request: request,
            _delay: delay,
        };
        cx.notify();
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.lines = matching(&self.rows, &self.field.read(cx).value());
        self.choose(0, cx);
    }

    fn choose(&mut self, line: usize, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Ready) {
            return;
        }
        self.cursor = line.min(self.lines.len().saturating_sub(1));
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn tab(&self, line: usize) -> Option<&BrowserTab> {
        Some(&self.rows.get(*self.lines.get(line)?)?.tab)
    }

    fn tick(&mut self, line: usize, down: bool, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Ready) {
            return;
        }
        let Some(tab) = self.tab(line) else { return };
        if let Some(i) = self.ticked.iter().position(|id| *id == tab.id) {
            self.ticked.remove(i);
        } else {
            self.ticked.push(tab.id.clone());
        }
        self.choose(line + usize::from(down), cx);
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Ready) {
            return;
        }
        if self.ticked.is_empty() {
            let Some(tab) = self.tab(self.cursor) else {
                return;
            };
            self.ticked.push(tab.id.clone());
        }
        let replies = self.store.update(cx, |store, _| {
            self.ticked
                .iter()
                .map(|id| {
                    let reply = store.call(Call::KeepTab { id: id.clone() });
                    (id.clone(), reply)
                })
                .collect::<Vec<_>>()
        });
        self.state = State::Reading(cx.spawn(async move |this, cx| {
            let mut marks = Vec::new();
            let mut errors = HashMap::new();
            for (id, reply) in replies {
                let why = match reply.await {
                    Ok(Reply::Tab(mark)) => {
                        marks.push(mark);
                        continue;
                    }
                    Ok(_) => "The daemon didn't send the mark.".into(),
                    Err(error) => failure(error),
                };
                errors.insert(id, why);
            }
            let _ = this.update(cx, |this, cx| {
                this.state = State::Ready;
                this.ticked.retain(|id| errors.contains_key(id));
                this.errors = errors;
                cx.emit(Added {
                    marks: marks.join(" "),
                    done: this.errors.is_empty(),
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn count(&self, cx: &App) -> String {
        if matches!(self.state, State::Listing { .. } | State::Failed(_)) {
            return String::new();
        }
        let mut line = counted(self.rows.len() as u64, "tab");
        if !self.field.read(cx).value().trim().is_empty() {
            line = format!("{} of {line}", count(self.lines.len() as u64));
        }
        if !self.ticked.is_empty() {
            line.push_str(&format!(", {} ticked", count(self.ticked.len() as u64)));
        }
        if self.unsure > 0 {
            let n = count(self.unsure as u64);
            line.push_str(&format!(", {n} left out that may be private"));
        }
        line
    }

    fn footer(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let line = div().flex_1().min_w_0().flex().items_center().gap(px(8.));
        let again = || {
            button("again", "Read again", Look::Secondary, cx)
                .debug_selector(|| "again".into())
                .on_click(cx.listener(|s, _, w, cx| {
                    s.focus(w, cx);
                    s.request(cx)
                }))
        };
        let n = counted(self.ticked.len().max(1) as u64, "tab");
        let note = |s: String| {
            div()
                .flex_1()
                .min_w_0()
                .debug_selector(|| s.clone())
                .child(s)
        };
        match &self.state {
            State::Listing { slow: true, .. } => return line.child(Spinner).child(note(
                "Waiting for Chrome. If it asks whether to allow remote debugging, allow it there."
                    .into(),
            )),
            State::Listing { .. } => return line,
            State::Reading(_task) => {
                return line.child(Spinner).child(note(format!(
                    "Reading {n}. One that Chrome had unloaded takes some seconds."
                )));
            }
            State::Failed(why) => {
                return line
                    .child(note(why.clone()).text_color(p.fault))
                    .child(again());
            }
            State::Ready => {}
        }
        let line = if !self.errors.is_empty() {
            let n = counted(self.errors.len() as u64, "tab");
            line.child(note(format!("{n} could not be read.")).text_color(p.fault))
                .child(again())
        } else if self.rows.is_empty() {
            let hides = self.store.read(cx).has(Feature::HidePrivateTabs);
            let but = if hides {
                " outside private windows"
            } else {
                ""
            };
            return line.child(note(format!("Chrome has no open tabs{but}.")));
        } else if self.lines.is_empty() {
            let filter = self.field.read(cx).value();
            line.child(note(format!("No tab matches \"{}\".", filter.trim())))
        } else {
            line.child(keycap("Tab", cx))
                .child(note("Tick or untick".into()))
        };
        line.when(!self.ticked.is_empty() || !self.lines.is_empty(), |line| {
            line.child(
                button("add", format!("Add {n}"), Look::Primary, cx)
                    .debug_selector(|| format!("Add {n}"))
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.focus(w, cx);
                        s.pick(cx)
                    })),
            )
        })
    }

    fn row(&self, line: usize, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let p = cx.palette();
        let tab = self.tab(line)?;
        let checked = self.ticked.contains(&tab.id);
        let title = if tab.title.is_empty() {
            "No title"
        } else {
            &tab.title
        };
        let address = tab
            .address
            .strip_prefix("https://")
            .or_else(|| tab.address.strip_prefix("http://"))
            .unwrap_or(&tab.address);
        let why = self.errors.get(&tab.id);
        let detail = why.map_or(address, String::as_str);
        let busy = matches!(self.state, State::Reading(_));
        let row = list_row(line, line == self.cursor, busy, cx)
            .child(check(usize::from(checked), 1, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .cut()
                    .text_color(if tab.title.is_empty() {
                        p.text_3
                    } else {
                        p.text
                    })
                    .debug_selector(|| title.to_owned())
                    .child(title.to_owned()),
            )
            .child(
                div()
                    .when(why.is_none(), |d| d.flex_1())
                    .cut()
                    .t12()
                    .text_color(if why.is_some() { p.fault } else { p.text_2 })
                    .debug_selector(|| detail.to_owned())
                    .child(detail.to_owned()),
            )
            .when(!busy, |row| {
                row.on_click(cx.listener(move |s, _, w, cx| {
                    s.focus(w, cx);
                    s.tick(line, false, cx);
                }))
            });
        Some(row.into_any_element())
    }
}

impl Render for BrowserTabs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let height = window.viewport_size().height - px(260.);
        let page = ((height / px(ROW)) as usize).clamp(1, 16);
        let rows = uniform_list(
            "browser-tabs",
            self.lines.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|line| s.row(line, cx)).collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        div()
            .debug_selector(|| "Chrome tabs".into())
            .key_context(context::BROWSER_TABS)
            .on_action(
                cx.listener(|s, _: &keys::Up, _, cx| s.choose(s.cursor.saturating_sub(1), cx)),
            )
            .on_action(cx.listener(|s, _: &keys::Down, _, cx| s.choose(s.cursor + 1, cx)))
            .on_action(cx.listener(move |s, _: &keys::PageUp, _, cx| {
                s.choose(s.cursor.saturating_sub(page), cx)
            }))
            .on_action(
                cx.listener(move |s, _: &keys::PageDown, _, cx| s.choose(s.cursor + page, cx)),
            )
            .on_action(cx.listener(|s, _: &keys::TickTab, _, cx| s.tick(s.cursor, true, cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, _, cx| s.pick(cx)))
            .child(
                div()
                    .h(px(44.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(p.line)
                    .child(icon("icons/search.svg", 16., p.text_3))
                    .child(input(&self.field, matches!(self.state, State::Reading(_)), cx).t14()),
            )
            .child(
                div()
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .t12()
                    .text_color(p.text_2)
                    .child(self.count(cx)),
            )
            .when(!self.lines.is_empty(), |d| {
                d.child(
                    div()
                        .relative()
                        .pr(px(GUTTER))
                        .h(px(ROW * self.lines.len().min(page) as f32))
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
                    .px(px(12.))
                    .min_h(px(40.))
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(p.line)
                    .child(self.footer(cx)),
            )
    }
}

#[cfg(test)]
mod tests;
