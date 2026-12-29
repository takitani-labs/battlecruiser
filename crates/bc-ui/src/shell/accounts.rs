use super::*;
use crate::conflicts::{self, Conflict};
use crate::format::{count, counted, short_path};
use crate::names;
use crate::rank::{fold, has_words};
use crate::store::StoreEvent;
use crate::theme::{CONTROL, GUTTER, SMALL};
use crate::widgets::{
    Focusable as _, Move, ROW, button, field, input, keycap, keycap_on_primary, list_row,
};
use bc_proto::{Account, AccountId, Call, Reply};
use gpui::{
    DismissEvent, ElementId, EventEmitter, ScrollStrategy, Stateful, UniformListScrollHandle,
    uniform_list,
};
use gpui_component::scroll::Scrollbar;
use std::collections::HashMap;
use std::ops::Range;

#[cfg(test)]
mod tests;

pub(super) struct Accounts {
    store: Entity<Store>,
    changed: HashMap<AccountId, bool>,
    search: Option<bool>,
    /// Whether new threads start in a worktree, which only the first choice asks here.
    in_worktrees: Option<bool>,
    filter: Entity<InputState>,
    groups: Vec<Group>,
    rows: Vec<Row>,
    cursor: usize,
    scroll: UniformListScrollHandle,
    error: Option<String>,
    saving: Option<Task<()>>,
    conflicts: Vec<Conflict>,
    _checking: Option<Task<()>>,
    pub(super) first_saved: bool,
    _events: [Subscription; 2],
}

struct Group {
    agent: String,
    logo: Option<&'static str>,
    names: Vec<(AccountId, String)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Row {
    Group(usize, usize),
    Account(AccountId),
}

impl EventEmitter<DismissEvent> for Accounts {}

impl Shell {
    pub(super) fn first_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        if !self.asked
            && self.layer.is_none()
            && self.pane.read(cx).showing().is_none()
            && store.search().is_none()
            && store.accounts().any(|a| a.present)
        {
            self.choose_accounts(window, cx);
        }
    }
}

impl Accounts {
    pub(super) fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter accounts"));
        let typing = cx.subscribe(&filter, |s, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                s.refilter(cx);
                s.move_cursor(Move::First, cx);
            }
        });
        let news = cx.subscribe(&store, |s, _, event, cx| match event {
            StoreEvent::Accounts => s.refresh(cx),
            StoreEvent::Recent | StoreEvent::Link => cx.notify(),
            _ => {}
        });
        let first = store.read(cx).search().is_none();
        let checking = first.then(|| {
            let off = conflicts::off_features(store.read(cx));
            let task = conflicts::detect_for(off, cx);
            cx.spawn(async move |this, cx| {
                let found = task.await;
                let _ = this.update(cx, |s, cx| {
                    s.conflicts = found;
                    cx.notify();
                });
            })
        });
        let mut view = Self {
            store,
            changed: HashMap::new(),
            search: None,
            in_worktrees: None,
            filter,
            groups: vec![],
            rows: vec![],
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            error: None,
            saving: None,
            conflicts: vec![],
            _checking: checking,
            first_saved: false,
            _events: [typing, news],
        };
        view.refresh(cx);
        view
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.filter.focus_handle(cx), cx);
    }

    fn row_id(&self, row: &Row) -> ElementId {
        match row {
            Row::Group(i, _) => self.groups[*i].agent.clone().into(),
            Row::Account(id) => ("account", id.0 as u64).into(),
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let before = self.rows.get(self.cursor).map(|row| self.row_id(row));
        self.groups.clear();
        let store = self.store.read(cx);
        let mut agents = HashMap::new();
        for a in store.accounts().filter(|a| a.present) {
            let index = agents.entry(&a.agent).or_insert_with(|| {
                self.groups.push(Group {
                    agent: a.agent.clone(),
                    logo: names::logo(a),
                    names: vec![],
                });
                self.groups.len() - 1
            });
            let text = fold(&format!("{} {} {}", a.agent, a.name, a.home));
            self.groups[*index].names.push((a.id, text));
        }
        self.refilter(cx);
        let store = self.store.read(cx);
        let new = |row: &Row| matches!(row, Row::Account(id) if store.account(*id).is_some_and(|a| a.used.is_none()));
        let at = match &before {
            Some(id) => self
                .rows
                .iter()
                .position(|row| self.row_id(row) == *id)
                .unwrap_or_else(|| self.cursor.min(self.rows.len().saturating_sub(1))),
            None if store.search().is_some() => self.rows.iter().position(new).unwrap_or(0),
            None => 0,
        };
        if before.is_none() {
            self.scroll.scroll_to_item(at, ScrollStrategy::Center);
        } else if at != self.cursor {
            self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
        self.cursor = at;
        cx.notify();
    }

    fn refilter(&mut self, cx: &App) {
        let query = fold(&self.filter.read(cx).value());
        let words: Vec<_> = query.split_whitespace().collect();
        self.rows.clear();
        for (i, group) in self.groups.iter().enumerate() {
            let at = self.rows.len();
            self.rows.push(Row::Group(i, 0));
            for (id, text) in &group.names {
                if has_words(&words, text) {
                    self.rows.push(Row::Account(*id));
                }
            }
            let count = self.rows.len() - at - 1;
            if count == 0 {
                self.rows.pop();
            } else {
                self.rows[at] = Row::Group(i, count);
            }
        }
    }

    fn move_cursor(&mut self, by: Move, cx: &mut Context<Self>) {
        self.cursor = by.go(self.cursor, self.rows.len(), ROW, &self.scroll);
        cx.notify();
    }

    fn ticked(&self, a: &Account) -> bool {
        self.changed
            .get(&a.id)
            .copied()
            .unwrap_or(a.used == Some(true))
    }

    fn searches(&self, cx: &App) -> bool {
        self.search
            .unwrap_or(self.store.read(cx).search() == Some(true))
    }

    fn starts(&self, cx: &App) -> bool {
        self.in_worktrees
            .unwrap_or(self.store.read(cx).in_worktrees())
    }

    fn counts(&self, range: Range<usize>, cx: &App) -> (usize, usize) {
        let store = self.store.read(cx);
        let mut total = 0;
        let mut chosen = 0;
        for row in &self.rows[range] {
            if let Row::Account(id) = row
                && let Some(a) = store.account(*id)
            {
                total += 1;
                chosen += usize::from(self.ticked(a));
            }
        }
        (chosen, total)
    }

    fn toggle(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        if self.saving.is_some() {
            return;
        }
        let (chosen, total) = self.counts(range.clone(), cx);
        for row in &self.rows[range] {
            if let Row::Account(id) = row {
                self.changed.insert(*id, chosen != total);
            }
        }
        self.error = None;
        cx.notify();
    }

    fn pick(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(at) else { return };
        let end = match row {
            Row::Group(_, size) => at + size + 1,
            Row::Account(_) => at + 1,
        };
        self.cursor = at;
        self.toggle(at..end, cx);
        self.focus(window, cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        if self.saving.is_some() || store.waiting_for_watch() {
            return;
        }
        let first = store.search().is_none();
        let accounts: Vec<_> = store
            .accounts()
            .filter(|a| a.present)
            .map(|a| (a.id, self.ticked(a)))
            .collect();
        if !accounts.iter().any(|(_, used)| *used) {
            return;
        }
        let call = Call::Choose {
            accounts,
            search: self.searches(cx),
        };
        let starts = self.in_worktrees.map(|worktree| Call::StartInWorktree {
            project: None,
            worktree: Some(worktree),
        });
        let (starts, answer) = self.store.update(cx, |s, _| {
            let starts = starts.map(|starts| s.call(starts));
            (starts, s.call(call))
        });
        self.error = None;
        self.saving = Some(cx.spawn(async move |this, cx| {
            let starts = match starts {
                Some(starts) => starts.await,
                None => Ok(Reply::Done),
            };
            let result = starts.and(answer.await);
            let _ = this.update(cx, |s, cx| {
                s.saving = None;
                match result {
                    Ok(Reply::Done) => {
                        s.first_saved = first;
                        cx.emit(DismissEvent);
                    }
                    Err(error) => s.error = Some(error.to_string()),
                    _ => s.error = Some("Couldn't save the accounts. Try again.".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn row(&self, at: usize, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = cx.palette();
        let store = self.store.read(cx);
        let selected = at == self.cursor;
        let item = self.rows.get(at)?;
        let row = list_row(self.row_id(item), selected, false, cx)
            .debug_selector(move || format!("account row {at}"));
        let row = match item {
            Row::Group(i, n) => {
                let (chosen, total) = self.counts(at + 1..at + 1 + n, cx);
                let logo = self.groups[*i].logo;
                row.child(check(chosen, total, cx))
                    .children(logo.map(|path| icon(path, 16., p.agent(path).unwrap_or(p.text_2))))
                    .child(
                        div()
                            .flex_1()
                            .cut()
                            .medium()
                            .child(self.groups[*i].agent.clone()),
                    )
                    .child(
                        div()
                            .figures()
                            .t12()
                            .text_color(p.text_2)
                            .child(of(chosen, total)),
                    )
            }
            Row::Account(id) => {
                let a = store.account(*id)?;
                let name = names::label(a, false);
                row.pl(px(32.))
                    .child(check(usize::from(self.ticked(a)), 1, cx))
                    .child(
                        div()
                            .cut()
                            .max_w(px(240.))
                            .debug_selector(|| format!("account name {name}"))
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .cut()
                            .t12()
                            .text_color(p.text_2)
                            .child(short_path(&a.home)),
                    )
                    .when(a.used.is_none() && store.search().is_some(), |d| {
                        d.child(div().t12().text_color(p.focus).child("new"))
                    })
            }
        };
        Some(
            row.when(selected, |d| d.child(keycap("Enter", cx)))
                .on_click(cx.listener(move |s, _, w, cx| s.pick(at, w, cx))),
        )
    }
}

fn of(chosen: usize, total: usize) -> String {
    format!("{} of {}", count(chosen as u64), count(total as u64))
}

fn tick(
    id: &'static str,
    on: bool,
    name: &'static str,
    text: Option<&'static str>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.palette();
    let fill = p.fill;
    div()
        .id(id)
        .flex()
        .gap(px(8.))
        .rounded(px(CONTROL))
        .px(px(12.))
        .py(px(6.))
        .focus_stop(cx)
        .hover(move |d| d.bg(fill))
        .child(div().pt(px(2.)).child(check(usize::from(on), 1, cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().medium().child(name))
                .children(text.map(|text| div().t12().text_color(p.text_2).child(text))),
        )
}

pub(super) fn check(chosen: usize, total: usize, cx: &App) -> Div {
    let p = cx.palette();
    div()
        .size(px(16.))
        .flex_none()
        .rounded(px(SMALL))
        .flex()
        .items_center()
        .justify_center()
        .map(|d| {
            if chosen == 0 {
                d.border_1().border_color(p.text_3)
            } else if chosen == total {
                d.bg(p.primary)
                    .child(icon("icons/check.svg", 14., p.on_primary))
            } else {
                d.bg(p.primary)
                    .child(div().w(px(10.)).h(px(2.)).bg(p.on_primary))
            }
        })
}

impl Render for Accounts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let is_first = store.search().is_none();
        let text = if is_first {
            "Battlecruiser found these accounts on this computer, and uses only the ones that you choose. So far it has only seen that they are there, and has read nothing in them."
        } else {
            "Battlecruiser uses only the accounts that you choose. Threads of the others stay, and go on with another account."
        };
        let p = cx.palette();
        let body = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .debug_selector(|| "accounts".into())
            .key_context(context::ACCOUNTS)
            .on_action(cx.listener(|s, _: &keys::UseAccounts, _, cx| {
                if !keys::held(cx) {
                    s.save(cx)
                }
            }));
        let filter = field(self.filter.focus_handle(cx).is_focused(window), cx)
            .bg(p.display)
            .px(px(10.))
            .h(px(36.))
            .gap(px(8.))
            .flex()
            .items_center()
            .child(icon("icons/search.svg", 16., p.text_3))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(input(&self.filter, false, cx).t14()),
            );
        if self.groups.is_empty() {
            return body.child(filter).child("No account found. Sign in to your agent in a terminal, for example with claude or codex. Then open this again.");
        }
        let total = store.accounts().filter(|a| a.present).count();
        let chosen = store
            .accounts()
            .filter(|a| a.present && self.ticked(a))
            .count();
        let (on, shown) = self.counts(0..self.rows.len(), cx);
        let select = if on == shown && shown > 0 {
            "Select none"
        } else {
            "Select all"
        };
        // The first choice asks one thing more, and the settings have a row of sections. A low window goes without
        // explanations, so that the list has room.
        let explains = window.viewport_size().height >= px(600.);
        let more = match (is_first, explains) {
            (true, true) => 72.,
            (true, false) => 0.,
            (false, true) => 40.,
            (false, false) => 8.,
        };
        let height = window.viewport_size().height - px(400. + more);
        let page = ((height / px(ROW)) as usize).clamp(1, 12);
        let rows = uniform_list(
            "accounts",
            self.rows.len(),
            cx.processor(|s, range: Range<usize>, _, cx| {
                range.filter_map(|at| s.row(at, cx)).collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        let search = tick(
            "search",
            self.searches(cx),
            "Look for projects in the sessions of these accounts",
            explains.then_some("Takes the folder and the time of each session, and nothing of what was said. Without it you add every folder by hand."),
            cx,
        )
        .debug_selector(|| "search sessions".into())
        .on_click(cx.listener(|s, _, _, cx| {
            if s.saving.is_none() {
                s.search = Some(!s.searches(cx));
                s.error = None;
                cx.notify();
            }
        }));
        let starts = (is_first && store.has(Feature::Worktree)).then(|| {
            tick(
                "worktrees",
                self.starts(cx),
                "Start new threads in a git worktree",
                explains.then_some("Each gets a folder and a branch of its own, so agents that work at once do not mix their changes. You can change it in Settings."),
                cx,
            )
            .debug_selector(|| "start in worktrees".into())
            .on_click(cx.listener(|s, _, _, cx| {
                if s.saving.is_none() {
                    s.in_worktrees = Some(!s.starts(cx));
                    s.error = None;
                    cx.notify();
                }
            }))
        });
        let enabled = chosen > 0 && self.saving.is_none();
        let label = if chosen == 0 {
            "Use accounts".into()
        } else {
            format!("Use {}", counted(chosen as u64, "account"))
        };
        let look = if enabled { Look::Primary } else { Look::Off };
        let hint = self.error.as_deref().unwrap_or(if chosen == 0 {
            "Choose at least one account."
        } else {
            ""
        });
        let save = div()
            .flex()
            .gap(px(8.))
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(if self.error.is_some() {
                        p.fault
                    } else {
                        p.text_2
                    })
                    .child(hint.to_owned()),
            )
            .child(
                button("use", label, look, cx)
                    .debug_selector(|| "use accounts".into())
                    .child(if enabled {
                        keycap_on_primary("Ctrl+Enter", true, cx)
                    } else {
                        keycap("Ctrl+Enter", cx)
                    })
                    .on_click(cx.listener(|s, _, _, cx| s.save(cx))),
            );
        body.on_action(cx.listener(|s, _: &keys::Up, _, cx| s.move_cursor(Move::Up, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, _, cx| s.move_cursor(Move::Down, cx)))
            .on_action(cx.listener(|s, _: &keys::PageUp, _, cx| s.move_cursor(Move::PageUp, cx)))
            .on_action(
                cx.listener(|s, _: &keys::PageDown, _, cx| s.move_cursor(Move::PageDown, cx)),
            )
            .on_action(cx.listener(|s, _: &keys::Pick, w, cx| {
                if !keys::held(cx) {
                    s.pick(s.cursor, w, cx)
                }
            }))
            .child(div().text_color(p.text_2).child(text))
            .child(filter)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .t12()
                            .figures()
                            .text_color(p.text_2)
                            .child(format!("{} chosen", of(chosen, total))),
                    )
                    .child(
                        button("select", select, Look::Ghost, cx)
                            .debug_selector(|| "select".into())
                            .on_click(cx.listener(|s, _, _, cx| s.toggle(0..s.rows.len(), cx))),
                    ),
            )
            .map(|d| {
                if self.rows.is_empty() {
                    let text = format!("No account matches \"{}\".", self.filter.read(cx).value());
                    d.child(
                        div()
                            .h(px(ROW))
                            .text_color(p.text_2)
                            .debug_selector(|| text.clone())
                            .child(text),
                    )
                } else {
                    d.child(
                        div()
                            .relative()
                            .pr(px(GUTTER))
                            .h(px(ROW * self.rows.len().min(page) as f32))
                            .child(rows)
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .child(Scrollbar::vertical(&self.scroll)),
                            ),
                    )
                }
            })
            .child(search)
            .children(starts)
            .children({
                let off = conflicts::off_features(self.store.read(cx));
                let active = conflicts::filter_active(&self.conflicts, &off);
                conflicts::banner(&active, Some(4), cx)
            })
            .child(save)
    }
}
