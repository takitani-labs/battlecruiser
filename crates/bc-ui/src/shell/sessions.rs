//! The dialog to go on with a session that an agent has on disk, or pick sessions from external
//! orchestrators such as Herdr and T3 Code.

use super::accounts::check;
use super::*;
use crate::format::{age, count, counted, now, short_path};
use crate::rank::{fold, has_words};
use crate::store::{CallFailed, Link, StoreEvent};
use crate::theme::{AGE, GUTTER};
use crate::widgets::{ROW, Spinner, button, input, keycap, list_row, pill, waiting};
use bc_proto::{Blocked, Call, Reply, Session, Source, SourceSession};
use gpui::{EventEmitter, ScrollStrategy, SharedString, UniformListScrollHandle, uniform_list};
use gpui_component::scroll::Scrollbar;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

pub(super) const WIDTH: f32 = 760.;
const FOLDER: f32 = 224.;
const OTHERS: f32 = 40.;
const SOURCES_BAR: f32 = 36.;
const FAILURE_LINES: usize = 3;
/// Shorter words are not part of an id.
const ID: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ActiveSource {
    #[default]
    All,
    Orchestrator(usize),
}

struct FoundGroup {
    name: String,
    folder: String,
    search: String,
    range: Range<usize>,
}

struct FoundEntry {
    item: SourceSession,
    group: usize,
    title: String,
    detail: String,
    places: String,
}

struct FoundSource {
    id: String,
    name: String,
    imported: usize,
    groups: Vec<FoundGroup>,
    entries: Vec<FoundEntry>,
}

/// All of them: those in which somebody wrote, the latest first, and then the others, plus any
/// external orchestrators found on this machine.
#[derive(Default)]
struct Found {
    all: Vec<Session>,
    titles: Vec<String>,
    places: Vec<String>,
    sources: Vec<FoundSource>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Session(usize),
    /// So many come now that ran without a person.
    Alone(usize),
    /// Group header in an orchestrator tab: (source index, group index, matching session count).
    Group(usize, usize, usize),
    /// Session entry in an orchestrator tab: (source index, entry index).
    SourceSession(usize, usize),
}

impl Found {
    #[cfg(test)]
    fn new(all: Vec<Session>) -> Self {
        Self::with_sources(all, vec![])
    }

    fn with_sources(mut all: Vec<Session>, sources: Vec<Source>) -> Self {
        all.sort_by_key(|s| (!s.person, Reverse(s.last)));
        let titles = all.iter().map(|s| fold(&s.title)).collect();
        let places = all
            .iter()
            .map(|s| {
                let from = s.moved_from.as_deref().map(short_path).unwrap_or_default();
                fold(&format!("{} {} {}", short_path(&s.folder), from, s.agent))
            })
            .collect();
        let sources = sources.into_iter().map(FoundSource::new).collect();
        Self {
            all,
            titles,
            places,
            sources,
        }
    }

    /// Those with all the words: first where the title has them as they were typed, then where it has them somewhere.
    #[cfg(test)]
    fn lines(&self, filter: &str) -> Vec<Line> {
        self.lines_for(ActiveSource::All, filter)
    }

    fn lines_for(&self, source: ActiveSource, filter: &str) -> Vec<Line> {
        match source {
            ActiveSource::All => self.all_lines(filter),
            ActiveSource::Orchestrator(index) => self
                .sources
                .get(index)
                .map_or_else(Vec::new, |src| src.lines(index, filter)),
        }
    }

    fn all_lines(&self, filter: &str) -> Vec<Line> {
        let named = self.named(filter);
        if !named.is_empty() {
            return named;
        }
        let filter = fold(filter.trim());
        if filter.is_empty() {
            let person = self.all.iter().take_while(|s| s.person).count();
            let mut lines: Vec<_> = (0..self.all.len()).map(Line::Session).collect();
            if person < lines.len() {
                lines.insert(person, Line::Alone(self.all.len() - person));
            }
            return lines;
        }
        let words: Vec<_> = filter.split_whitespace().collect();
        let texts = self.titles.iter().zip(&self.places).enumerate();
        let mut found: Vec<_> = texts
            .filter(|(_, (title, folder))| {
                words
                    .iter()
                    .all(|w| title.contains(w) || folder.contains(w))
            })
            .map(|(i, (title, _))| {
                let close = (title.contains(&filter), has_words(&words, title));
                (Reverse(close), i)
            })
            .collect();
        found.sort_unstable();
        found.into_iter().map(|(_, i)| Line::Session(i)).collect()
    }

    /// Those whose id somebody typed or pasted, alone or in the command that goes on with it.
    fn named(&self, filter: &str) -> Vec<Line> {
        let words = id_words(filter);
        if words.is_empty() {
            return vec![];
        }
        let all = self.all.iter().enumerate();
        let named = all.filter(|(_, session)| id_matches(&session.id, &words));
        named.map(|(i, _)| Line::Session(i)).collect()
    }
}

impl FoundSource {
    fn new(source: Source) -> Self {
        let mut groups = Vec::with_capacity(source.groups.len());
        let mut entries = Vec::new();
        for (group_idx, group) in source.groups.into_iter().enumerate() {
            let start = entries.len();
            let group_search = fold(&format!("{} {}", group.name, short_path(&group.folder)));
            for item in group.sessions {
                let from = item
                    .session
                    .moved_from
                    .as_deref()
                    .map(short_path)
                    .unwrap_or_default();
                let detail = item.detail.as_deref().map(fold).unwrap_or_default();
                let places = fold(&format!(
                    "{} {} {} {} {}",
                    short_path(&item.session.folder),
                    from,
                    item.session.agent,
                    item.status.as_deref().unwrap_or_default(),
                    group_search
                ));
                let title = fold(&item.session.title);
                entries.push(FoundEntry {
                    item,
                    group: group_idx,
                    title,
                    detail,
                    places,
                });
            }
            let end = entries.len();
            groups.push(FoundGroup {
                name: group.name,
                folder: group.folder,
                search: group_search,
                range: start..end,
            });
        }
        Self {
            id: source.id,
            name: source.name,
            imported: source.imported,
            groups,
            entries,
        }
    }

    fn lines(&self, source_idx: usize, filter: &str) -> Vec<Line> {
        let id_tokens = id_words(filter);
        if !id_tokens.is_empty() {
            let matched: Vec<_> = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| id_matches(&entry.item.session.id, &id_tokens))
                .map(|(i, _)| i)
                .collect();
            if !matched.is_empty() {
                return self.grouped_lines(source_idx, &matched);
            }
        }
        let filter = fold(filter.trim());
        if filter.is_empty() {
            let mut out = Vec::with_capacity(self.entries.len() + self.groups.len());
            for (group_idx, group) in self.groups.iter().enumerate() {
                if group.range.is_empty() {
                    continue;
                }
                out.push(Line::Group(source_idx, group_idx, group.range.len()));
                for entry_idx in group.range.clone() {
                    out.push(Line::SourceSession(source_idx, entry_idx));
                }
            }
            return out;
        }
        let words: Vec<_> = filter.split_whitespace().collect();
        let matched: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                words.iter().all(|w| {
                    entry.title.contains(w)
                        || entry.detail.contains(w)
                        || entry.places.contains(w)
                        || self.groups[entry.group].search.contains(w)
                })
            })
            .map(|(i, _)| i)
            .collect();
        self.grouped_lines(source_idx, &matched)
    }

    fn grouped_lines(&self, source_idx: usize, matched: &[usize]) -> Vec<Line> {
        let mut counts = vec![0usize; self.groups.len()];
        for &entry_idx in matched {
            counts[self.entries[entry_idx].group] += 1;
        }
        let mut out = Vec::with_capacity(matched.len() + self.groups.len());
        let mut last_group = None;
        for &entry_idx in matched {
            let group_idx = self.entries[entry_idx].group;
            if last_group != Some(group_idx) {
                out.push(Line::Group(source_idx, group_idx, counts[group_idx]));
                last_group = Some(group_idx);
            }
            out.push(Line::SourceSession(source_idx, entry_idx));
        }
        out
    }
}

fn id_words(filter: &str) -> Vec<&str> {
    filter
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
        .filter(|word| word.len() >= ID && word.contains(|c: char| c.is_ascii_digit()))
        .collect()
}

fn id_matches(id: &str, words: &[&str]) -> bool {
    !id.is_empty()
        && words
            .iter()
            .any(|word| id.contains(word) || (id.len() >= ID && word.contains(id)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PickTarget {
    engine: String,
    id: String,
    folder: Option<String>,
    title: Option<String>,
    label: String,
}

impl PickTarget {
    fn key(&self) -> (String, String) {
        (self.engine.clone(), self.id.clone())
    }
}

struct Picking {
    total: usize,
    done: usize,
    current: String,
    _task: Task<()>,
}

enum Read {
    Pending {
        slow: bool,
        _request: Task<()>,
        _delay: Task<()>,
    },
    Ready,
    Failed(String),
}

pub(super) struct Sessions {
    store: Entity<Store>,
    field: Entity<InputState>,
    read: Read,
    /// The accounts whose sessions nobody read, because the person did not choose them.
    unused: usize,
    failures: Vec<String>,
    found: Found,
    source: ActiveSource,
    lines: Vec<Line>,
    /// Among the lines.
    cursor: usize,
    scroll: UniformListScrollHandle,
    ticked: Vec<PickTarget>,
    done: HashSet<(String, String)>,
    errors: HashMap<(String, String), String>,
    error: Option<String>,
    /// The daemon reads the one(s) that were picked.
    picked: Option<Picking>,
    _subscriptions: [Subscription; 2],
}

/// What the person goes on with.
pub(super) enum Next {
    Thread(ThreadId),
    Accounts,
}

impl EventEmitter<Next> for Sessions {}

impl Sessions {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filter by title, folder or agent, or paste an id")
        });
        let typing = cx.subscribe(&field, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.refilter(cx);
            }
        });
        let link = cx.subscribe(&store, |this, store, event, cx| {
            if *event == StoreEvent::Link
                && *store.read(cx).link() == Link::Online
                && matches!(this.read, Read::Failed(_))
            {
                this.request(cx);
            }
        });
        let mut this = Self {
            store,
            field,
            read: Read::Ready,
            unused: 0,
            failures: vec![],
            found: Found::default(),
            source: ActiveSource::All,
            lines: vec![],
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            ticked: vec![],
            done: HashSet::new(),
            errors: HashMap::new(),
            error: None,
            picked: None,
            _subscriptions: [typing, link],
        };
        this.request(cx);
        this
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.field.focus_handle(cx), cx);
    }

    fn request(&mut self, cx: &mut Context<Self>) {
        let reply = (self.store).update(cx, |store, _| store.call(Call::Sessions));
        let delay = cx.spawn(async |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Read::Pending { slow, .. } = &mut this.read {
                    *slow = true;
                    cx.notify();
                }
            });
        });
        let request = cx.spawn(async move |this, cx| {
            let found = match reply.await {
                Ok(Reply::Sessions(all)) => Ok((
                    cx.background_spawn(
                        async move { Found::with_sources(all.sessions, all.sources) },
                    )
                    .await,
                    all.unused,
                    all.failed,
                )),
                Ok(_) => Err("The daemon didn't send the sessions.".into()),
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        // The store can apply the disconnect and reconnect in one batch.
                        if error == CallFailed::Unanswered
                            && *this.store.read(cx).link() == Link::Online
                        {
                            this.request(cx);
                        } else {
                            this.failed(failure(error), cx);
                        }
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| match found {
                Ok((found, unused, failed)) => {
                    this.unused = unused;
                    this.failures = failed
                        .into_iter()
                        .map(|(agent, why)| {
                            format!(
                                "Sessions of {agent} could not be read: {}",
                                short_path(&why)
                            )
                        })
                        .collect();
                    this.found = found;
                    if let ActiveSource::Orchestrator(i) = this.source
                        && i >= this.found.sources.len()
                    {
                        this.source = ActiveSource::All;
                    }
                    this.read = Read::Ready;
                    this.refilter(cx);
                }
                Err(error) => this.failed(error, cx),
            });
        });
        self.read = Read::Pending {
            slow: false,
            _request: request,
            _delay: delay,
        };
        cx.notify();
    }

    fn failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.read = Read::Failed(error);
        cx.notify();
    }

    fn switch_source(&mut self, source: ActiveSource, cx: &mut Context<Self>) {
        if self.picked.is_some() || self.source == source {
            return;
        }
        self.source = source;
        self.error = None;
        self.refilter(cx);
    }

    fn step_source(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.found.sources.len() + 1;
        if count <= 1 || self.picked.is_some() {
            return;
        }
        let current = match self.source {
            ActiveSource::All => 0,
            ActiveSource::Orchestrator(i) => i + 1,
        };
        let next = if forward {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        };
        let target = if next == 0 {
            ActiveSource::All
        } else {
            ActiveSource::Orchestrator(next - 1)
        };
        self.switch_source(target, cx);
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.lines = self
            .found
            .lines_for(self.source, &self.field.read(cx).value());
        self.cursor = 0;
        self.choose(0, cx);
    }

    fn is_selectable_line(&self, line: usize) -> bool {
        matches!(
            self.lines.get(line),
            Some(Line::Session(_) | Line::SourceSession(..))
        )
    }

    fn session(&self, line: usize) -> Option<&Session> {
        match *self.lines.get(line)? {
            Line::Session(i) => self.found.all.get(i),
            Line::SourceSession(s, e) => {
                Some(&self.found.sources.get(s)?.entries.get(e)?.item.session)
            }
            Line::Alone(_) | Line::Group(..) => None,
        }
    }

    fn source_entry(&self, line: usize) -> Option<(&FoundSource, &FoundEntry)> {
        let Line::SourceSession(s, e) = *self.lines.get(line)? else {
            return None;
        };
        let src = self.found.sources.get(s)?;
        let entry = src.entries.get(e)?;
        Some((src, entry))
    }

    fn target_for(&self, line: usize) -> Option<PickTarget> {
        let session = self.session(line)?;
        if session.blocked.is_some() || session.id.is_empty() {
            return None;
        }
        if self
            .done
            .contains(&(session.engine.clone(), session.id.clone()))
        {
            return None;
        }
        let from_source = matches!(self.lines.get(line), Some(Line::SourceSession(..)));
        let title = (from_source && !session.title.trim().is_empty())
            .then(|| session.title.trim().to_owned());
        let label = if session.title.trim().is_empty() {
            session.agent.clone()
        } else {
            session.title.clone()
        };
        Some(PickTarget {
            engine: session.engine.clone(),
            id: session.id.clone(),
            folder: session.moved_from.is_some().then(|| session.folder.clone()),
            title,
            label,
        })
    }

    fn is_ticked(&self, session: &Session) -> bool {
        !session.id.is_empty()
            && self
                .ticked
                .iter()
                .any(|t| t.engine == session.engine && t.id == session.id)
    }

    fn is_done(&self, session: &Session) -> bool {
        !session.id.is_empty()
            && self
                .done
                .contains(&(session.engine.clone(), session.id.clone()))
    }

    fn choose(&mut self, line: usize, cx: &mut Context<Self>) {
        if self.picked.is_some() {
            return;
        }
        let line = line.min(self.lines.len().saturating_sub(1));
        let target = if self.is_selectable_line(line) {
            line
        } else if line < self.cursor {
            (0..line)
                .rev()
                .find(|&i| self.is_selectable_line(i))
                .or_else(|| (line + 1..self.lines.len()).find(|&i| self.is_selectable_line(i)))
                .unwrap_or(0)
        } else {
            (line + 1..self.lines.len())
                .find(|&i| self.is_selectable_line(i))
                .or_else(|| (0..line).rev().find(|&i| self.is_selectable_line(i)))
                .unwrap_or(0)
        };
        self.cursor = target;
        self.error = None;
        // What stands above the first one comes into sight with it.
        let shown = if line == 0 { 0 } else { self.cursor };
        self.scroll.scroll_to_item(shown, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn toggle_line(&mut self, line: usize, down: bool, cx: &mut Context<Self>) {
        if self.picked.is_some() || !matches!(self.read, Read::Ready) {
            return;
        }
        if let Some(target) = self.target_for(line) {
            if let Some(pos) = self
                .ticked
                .iter()
                .position(|t| t.engine == target.engine && t.id == target.id)
            {
                self.ticked.remove(pos);
            } else {
                self.errors.remove(&target.key());
                self.ticked.push(target);
            }
        }
        let next = if down {
            (line + 1..self.lines.len())
                .find(|&i| self.is_selectable_line(i))
                .unwrap_or(line)
        } else {
            line
        };
        self.choose(next, cx);
    }

    fn toggle_group(&mut self, source_idx: usize, group_idx: usize, cx: &mut Context<Self>) {
        if self.picked.is_some() || !matches!(self.read, Read::Ready) {
            return;
        }
        let targets: Vec<PickTarget> = self
            .lines
            .iter()
            .enumerate()
            .filter_map(|(line, item)| {
                let Line::SourceSession(s, e) = *item else {
                    return None;
                };
                if s != source_idx {
                    return None;
                }
                let entry = self.found.sources.get(s)?.entries.get(e)?;
                if entry.group != group_idx {
                    return None;
                }
                self.target_for(line)
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        let all_ticked = targets.iter().all(|t| {
            self.ticked
                .iter()
                .any(|x| x.engine == t.engine && x.id == t.id)
        });
        if all_ticked {
            self.ticked
                .retain(|x| !targets.iter().any(|t| t.engine == x.engine && t.id == x.id));
        } else {
            for target in targets {
                if !self
                    .ticked
                    .iter()
                    .any(|x| x.engine == target.engine && x.id == target.id)
                {
                    self.errors.remove(&target.key());
                    self.ticked.push(target);
                }
            }
        }
        self.error = None;
        cx.notify();
    }

    fn clear_ticked(&mut self, cx: &mut Context<Self>) {
        if self.picked.is_some() {
            return;
        }
        self.ticked.clear();
        self.error = None;
        cx.notify();
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        if self.picked.is_some() || !matches!(self.read, Read::Ready) {
            return;
        }
        let targets = if !self.ticked.is_empty() {
            self.ticked.clone()
        } else if let Some(target) = self.target_for(self.cursor) {
            vec![target]
        } else {
            return;
        };
        let total = targets.len();
        let first_label = targets[0].label.clone();
        self.error = None;
        self.errors.clear();

        let task = cx.spawn(async move |this, cx| {
            let mut last_thread = None;
            let mut succeeded = 0usize;
            let mut failed_errors: HashMap<(String, String), String> = HashMap::new();
            let mut single_error = None;

            for (idx, target) in targets.into_iter().enumerate() {
                let label = target.label.clone();
                let reply = match this.update(cx, |this, cx| {
                    if let Some(picking) = &mut this.picked {
                        picking.done = idx;
                        picking.current = label;
                        cx.notify();
                    }
                    this.store.update(cx, |store, _| {
                        store.call(Call::Continue {
                            engine: target.engine.clone(),
                            session: target.id.clone(),
                            folder: target.folder.clone(),
                            title: target.title.clone(),
                        })
                    })
                }) {
                    Ok(reply) => reply,
                    Err(_) => return,
                };

                match reply.await {
                    Ok(Reply::Thread(id)) => {
                        succeeded += 1;
                        last_thread = Some(id);
                        let key = target.key();
                        let _ = this.update(cx, |this, cx| {
                            this.done.insert(key.clone());
                            this.ticked.retain(|t| t.key() != key);
                            cx.notify();
                        });
                    }
                    Ok(_) => {
                        let why = "The daemon didn't send a thread.".to_owned();
                        if total == 1 {
                            single_error = Some(why);
                        } else {
                            failed_errors.insert(target.key(), why);
                        }
                    }
                    Err(error) => {
                        let why = failure(error);
                        if total == 1 {
                            single_error = Some(why);
                        } else {
                            failed_errors.insert(target.key(), why);
                        }
                    }
                }
            }

            let _ = this.update(cx, |this, cx| {
                this.picked = None;
                if let Some(err) = single_error {
                    this.error = Some(err);
                    cx.notify();
                    return;
                }
                if failed_errors.is_empty() {
                    if let Some(id) = last_thread {
                        cx.emit(Next::Thread(id));
                    }
                    return;
                }
                let failed = failed_errors.len();
                this.errors = failed_errors;
                this.ticked.retain(|t| this.errors.contains_key(&t.key()));
                this.error = Some(if succeeded > 0 {
                    format!(
                        "Continued {} of {}. {} could not be read.",
                        count(succeeded as u64),
                        count(total as u64),
                        counted(failed as u64, "session"),
                    )
                } else {
                    format!("{} could not be read.", counted(failed as u64, "session"))
                });
                cx.notify();
            });
        });

        self.picked = Some(Picking {
            total,
            done: 0,
            current: first_label,
            _task: task,
        });
        cx.notify();
    }

    fn count(&self, cx: &App) -> String {
        match &self.read {
            Read::Pending { slow: true, .. } => "Reading the sessions".into(),
            Read::Pending { .. } | Read::Failed(_) => String::new(),
            Read::Ready => {
                let filtered = !self.field.read(cx).value().trim().is_empty();
                let mut text = match self.source {
                    ActiveSource::All => {
                        if self.found.all.is_empty() {
                            return String::new();
                        }
                        let all = counted(self.found.all.len() as u64, "session");
                        if filtered {
                            format!("{} of {all}", count(self.lines.len() as u64))
                        } else {
                            all
                        }
                    }
                    ActiveSource::Orchestrator(index) => {
                        let Some(src) = self.found.sources.get(index) else {
                            return String::new();
                        };
                        let total = src.entries.len();
                        let shown = self
                            .lines
                            .iter()
                            .filter(|l| matches!(l, Line::SourceSession(..)))
                            .count();
                        let mut line = if total == 0 && src.imported > 0 {
                            format!(
                                "All {} already in Battlecruiser",
                                counted(src.imported as u64, "session")
                            )
                        } else if total == 0 {
                            return String::new();
                        } else {
                            let all = counted(total as u64, "session");
                            if filtered {
                                format!("{} of {all}", count(shown as u64))
                            } else {
                                all
                            }
                        };
                        if total > 0 && src.imported > 0 {
                            line.push_str(&format!(
                                ", {} already in Battlecruiser",
                                count(src.imported as u64)
                            ));
                        }
                        line
                    }
                };
                if !self.ticked.is_empty() {
                    text.push_str(&format!(", {} ticked", count(self.ticked.len() as u64)));
                }
                text
            }
        }
    }

    fn sources_bar(&self, cx: &Context<Self>) -> Option<Div> {
        if self.found.sources.is_empty() {
            return None;
        }
        let p = cx.palette();
        let disabled = self.picked.is_some();
        let tab = |id: String, label: String, total: usize, active: bool, target: ActiveSource| {
            let debug = format!("source {id}");
            pill(SharedString::from(format!("source-{id}")), active, cx)
                .debug_selector(move || debug.clone())
                .when(active, |d| d.bg(p.fill_hover))
                .child(label)
                .when(total > 0, |d| {
                    d.child(
                        div()
                            .t12()
                            .figures()
                            .text_color(if active { p.text_2 } else { p.text_3 })
                            .child(count(total as u64)),
                    )
                })
                .when(!disabled, |d| {
                    d.on_click(cx.listener(move |this, _, window, cx| {
                        this.focus(window, cx);
                        this.switch_source(target, cx);
                    }))
                })
        };
        let mut bar = div()
            .h(px(SOURCES_BAR))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(6.))
            .border_b_1()
            .border_color(p.line)
            .child(tab(
                "all".into(),
                "All".into(),
                self.found.all.len(),
                self.source == ActiveSource::All,
                ActiveSource::All,
            ));
        for (i, src) in self.found.sources.iter().enumerate() {
            bar = bar.child(tab(
                src.id.clone(),
                src.name.clone(),
                src.entries.len(),
                self.source == ActiveSource::Orchestrator(i),
                ActiveSource::Orchestrator(i),
            ));
        }
        Some(bar)
    }

    fn footer(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let line = div().flex_1().min_w_0();
        if let Read::Failed(error) = &self.read {
            let again = button("again", "Read again", Look::Secondary, cx)
                .debug_selector(|| "again".into())
                .on_click(cx.listener(|s, _, _, cx| s.request(cx)));
            let why = div().flex_1().min_w_0().child(error.clone());
            return line
                .flex()
                .items_center()
                .gap(px(8.))
                .child(why.text_color(p.fault))
                .child(again);
        }
        if let Some(picking) = &self.picked {
            let text = if picking.total <= 1 {
                "Reading the conversation. A long one takes some seconds.".into()
            } else {
                format!(
                    "Continuing {} of {}: {}",
                    picking.done + 1,
                    picking.total,
                    picking.current
                )
            };
            return line
                .debug_selector(|| "reading".into())
                .child(waiting(text));
        }
        if !self.ticked.is_empty() {
            let n = counted(self.ticked.len() as u64, "session");
            let label = format!("Continue {n}");
            let label_for_debug = label.clone();
            let mut row = line.flex().items_center().gap(px(8.));
            if let Some(error) = &self.error {
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .cut()
                        .text_color(p.fault)
                        .child(error.clone()),
                );
            } else {
                row = row
                    .child(keycap("Tab", cx))
                    .child(div().flex_1().min_w_0().cut().child("Tick or untick"));
            }
            if self.ticked.len() > 1 {
                row = row.child(
                    button("clear-ticked", "Clear", Look::Ghost, cx)
                        .debug_selector(|| "clear ticked".into())
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.focus(w, cx);
                            s.clear_ticked(cx);
                        })),
                );
            }
            return row.child(
                button("continue-picked", label, Look::Primary, cx)
                    .debug_selector(move || label_for_debug.clone())
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.focus(w, cx);
                        s.pick(cx);
                    })),
            );
        }
        if let Some(error) = &self.error {
            return line.text_color(p.fault).child(error.clone());
        }
        let Some(session) = self.session(self.cursor) else {
            let filter = self.field.read(cx).value();
            return match &self.read {
                Read::Ready => match self.source {
                    ActiveSource::All if self.found.all.is_empty() => line.child(
                        "Nothing to continue. What you do with an agent in a terminal shows up here.",
                    ),
                    ActiveSource::Orchestrator(i)
                        if self
                            .found
                            .sources
                            .get(i)
                            .is_some_and(|s| s.entries.is_empty()) =>
                    {
                        let src = &self.found.sources[i];
                        if src.imported > 0 {
                            line.child(format!(
                                "Every session from {} is already in Battlecruiser.",
                                src.name
                            ))
                        } else {
                            line.child(format!("Nothing to continue from {}.", src.name))
                        }
                    }
                    _ => line.child(format!("No session matches \"{}\".", filter.trim())),
                },
                _ => line,
            };
        };
        if self.is_done(session) {
            return line.child("Already continued in this batch.");
        }
        let folder = short_path(&session.folder);
        let source_entry = self.source_entry(self.cursor);
        match session.blocked {
            Some(Blocked::NoFolder) if folder.is_empty() => {
                line.child("The session doesn't say where it ran, so it can't go on.")
            }
            Some(Blocked::NoFolder) => line.child(format!(
                "The folder {folder} is gone. Put it back to continue this session."
            )),
            Some(Blocked::NoAccount) => line.child(
                "None of your accounts can open this session. Sign in to the one that it ran with.",
            ),
            Some(Blocked::NoSession) if session.id.is_empty() => {
                let source_name = source_entry.map_or("The orchestrator", |(s, _)| s.name.as_str());
                line.child(format!(
                    "{source_name} did not record a session id for this tab, and no session on disk matched its title."
                ))
            }
            Some(Blocked::NoSession) => {
                line.child("This session was not found on disk for your chosen accounts.")
            }
            None => {
                let suggested = source_entry.is_some_and(|(_, e)| e.item.suggested);
                let desc = if suggested {
                    format!("matched by title; {}", continuation(session, &folder))
                } else {
                    continuation(session, &folder)
                };
                line.flex()
                    .items_center()
                    .gap(px(8.))
                    .child(keycap("Enter", cx))
                    .child(div().flex_1().min_w_0().cut().child(desc))
            }
        }
    }

    fn others(&self, cx: &Context<Self>) -> Option<Div> {
        let p = cx.palette();
        let text = match self.unused {
            0 => return None,
            1 => "1 account is not in use. Sessions that only it has are not here.".into(),
            n => format!(
                "{} are not in use. Sessions that only they have are not here.",
                counted(n as u64, "account")
            ),
        };
        let choose = button("choose-accounts", "Choose accounts", Look::Ghost, cx)
            .debug_selector(|| "choose accounts".into())
            .child(keycap("Ctrl+,", cx))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Next::Accounts)));
        let line = div()
            .h(px(OTHERS))
            .pl(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().cut().t12().text_color(p.text_2).child(text))
            .child(choose);
        Some(line)
    }

    fn group_counts(&self, source_idx: usize, group_idx: usize) -> (usize, usize) {
        let mut chosen = 0usize;
        let mut selectable = 0usize;
        for (line, item) in self.lines.iter().enumerate() {
            let Line::SourceSession(s, e) = *item else {
                continue;
            };
            if s != source_idx {
                continue;
            }
            let Some(entry) = self.found.sources.get(s).and_then(|src| src.entries.get(e)) else {
                continue;
            };
            if entry.group != group_idx {
                continue;
            }
            if self.target_for(line).is_some() {
                selectable += 1;
                if self.is_ticked(&entry.item.session) {
                    chosen += 1;
                }
            }
        }
        (chosen, selectable)
    }

    fn row(&self, row: usize, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let p = cx.palette();
        let note = || div().flex_none().t12().text_color(p.text_2);
        match *self.lines.get(row)? {
            Line::Alone(n) => {
                let heading = div()
                    .h(px(ROW))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(note().medium().child("Ran without a person"))
                    .child(note().figures().child(count(n as u64)))
                    .child(div().flex_1().h(px(1.)).bg(p.line));
                return Some(heading.into_any_element());
            }
            Line::Group(source_idx, group_idx, shown) => {
                let group = self.found.sources.get(source_idx)?.groups.get(group_idx)?;
                let (chosen, selectable) = self.group_counts(source_idx, group_idx);
                let busy = self.picked.is_some();
                let folder = short_path(&group.folder);
                let show_folder = !folder.is_empty() && folder != group.name;
                let debug = format!("group {}", group.name);
                let hover = p.fill_hover;
                let heading = div()
                    .id(("group", row))
                    .debug_selector(move || debug.clone())
                    .h(px(ROW))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(selectable > 0 && !busy, |d| {
                        d.hover(move |d| d.bg(hover)).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.focus(window, cx);
                                this.toggle_group(source_idx, group_idx, cx);
                            },
                        ))
                    })
                    .child(if selectable > 0 {
                        check(chosen, selectable, cx)
                    } else {
                        div().size(px(16.)).flex_none()
                    })
                    .child(
                        div()
                            .flex_none()
                            .t12()
                            .medium()
                            .text_color(p.text)
                            .child(group.name.clone()),
                    )
                    .when(show_folder, |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .max_w(px(260.))
                                .cut()
                                .text_ellipsis_start()
                                .t12()
                                .text_color(p.text_3)
                                .child(folder),
                        )
                    })
                    .child(note().figures().child(count(shown as u64)))
                    .child(div().flex_1().h(px(1.)).bg(p.line));
                return Some(heading.into_any_element());
            }
            Line::Session(_) | Line::SourceSession(..) => {}
        }

        let session = self.session(row)?;
        let source_entry = self.source_entry(row);
        let done = self.is_done(session);
        let off = session.blocked.is_some() || done;
        let checked = self.is_ticked(session);
        let row_error = (!session.id.is_empty())
            .then(|| {
                self.errors
                    .get(&(session.engine.clone(), session.id.clone()))
            })
            .flatten();
        let state = if done {
            "imported"
        } else if row_error.is_some() {
            "failed"
        } else {
            match session.blocked {
                Some(Blocked::NoFolder) if session.folder.is_empty() => "folder unknown",
                Some(Blocked::NoFolder) => "folder is gone",
                Some(Blocked::NoAccount) => "no account can open it",
                Some(Blocked::NoSession) if session.id.is_empty() => "no session id",
                Some(Blocked::NoSession) => "not on disk",
                None => {
                    if let Some((_, entry)) = source_entry {
                        if entry.item.suggested {
                            "matched"
                        } else if let Some(status) = entry.item.status.as_deref() {
                            status
                        } else if session.running {
                            "running now"
                        } else if session.moved_from.is_some() {
                            "moved"
                        } else {
                            ""
                        }
                    } else if session.running {
                        "running now"
                    } else if session.moved_from.is_some() {
                        "moved"
                    } else {
                        ""
                    }
                }
            }
        };
        let title = match session.title.as_str() {
            "" => "No title",
            title => title,
        };
        let faint = off || session.title.is_empty();
        let logo = crate::names::logo_of(&session.engine);
        let show_checkbox = !self.found.sources.is_empty()
            || !self.ticked.is_empty()
            || matches!(self.source, ActiveSource::Orchestrator(_));
        let busy = self.picked.is_some();

        let checkbox = if show_checkbox {
            if off {
                Some(div().size(px(16.)).flex_none().into_any_element())
            } else {
                let tick_debug = format!("tick {}", session.id);
                Some(
                    div()
                        .id(("tick", row))
                        .debug_selector(move || tick_debug.clone())
                        .flex_none()
                        .child(check(usize::from(checked), 1, cx))
                        .when(!busy, |d| {
                            d.on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.focus(window, cx);
                                this.toggle_line(row, false, cx);
                            }))
                        })
                        .into_any_element(),
                )
            }
        } else {
            None
        };

        let mut line = list_row(row, row == self.cursor, off, cx)
            .children(checkbox)
            .child(div().flex_none().size(px(16.)).children(logo.map(|path| {
                let ink = if off {
                    p.text_3
                } else {
                    p.agent(path).unwrap_or(p.text_2)
                };
                icon(path, 16., ink).debug_selector(|| path.into())
            })));

        if let Some((src, entry)) = source_entry {
            let group_folder = src
                .groups
                .get(entry.group)
                .map_or("", |g| g.folder.as_str());
            let detail = entry.item.detail.as_deref().filter(|d| !d.is_empty());
            let extra_folder = (session.folder != group_folder && !session.folder.is_empty())
                .then(|| short_path(&session.folder));
            let secondary = row_error
                .map(String::as_str)
                .or(detail)
                .or(extra_folder.as_deref());
            line = line.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .when(secondary.is_none(), |d| d.flex_1())
                            .when(secondary.is_some(), |d| d.max_w(px(340.)))
                            .min_w_0()
                            .debug_selector(|| title.to_owned())
                            .cut()
                            .text_color(if faint { p.text_3 } else { p.text })
                            .child(title.to_owned()),
                    )
                    .children(secondary.map(|text| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .cut()
                            .t12()
                            .text_color(if row_error.is_some() {
                                p.fault
                            } else if off {
                                p.text_3
                            } else {
                                p.text_2
                            })
                            .child(text.to_owned())
                    })),
            );
        } else {
            line = line.child(
                div()
                    .flex_1()
                    .debug_selector(|| title.to_owned())
                    .cut()
                    .text_color(if faint { p.text_3 } else { p.text })
                    .child(title.to_owned()),
            );
        }

        if !state.is_empty() {
            let state_owned = state.to_owned();
            let state_debug = state_owned.clone();
            line = line.child(
                note()
                    .when(row_error.is_some(), |d| d.text_color(p.fault))
                    .debug_selector(move || state_debug.clone())
                    .child(state_owned),
            );
        }

        if source_entry.is_none() {
            line = line.child(
                div()
                    .w(px(FOLDER))
                    .flex_none()
                    .cut()
                    .text_ellipsis_start()
                    .t12()
                    .text_color(if off { p.text_3 } else { p.text_2 })
                    .child(short_path(&session.folder)),
            );
        }

        line = line
            .child(
                note()
                    .min_w(px(AGE))
                    .text_right()
                    .figures()
                    .text_color(p.text_3)
                    .when(session.last != 0, |d| {
                        d.child(age(now().saturating_sub(session.last)))
                    }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus(window, cx);
                if off {
                    this.choose(row, cx);
                } else if matches!(this.source, ActiveSource::Orchestrator(_))
                    || !this.ticked.is_empty()
                {
                    this.toggle_line(row, false, cx);
                } else {
                    this.choose(row, cx);
                    this.pick(cx);
                }
            }));
        Some(line.into_any_element())
    }
}

fn continuation(session: &Session, folder: &str) -> String {
    let what = if session.copies {
        "a copy"
    } else {
        "the session itself"
    };
    match session.moved_from.as_deref() {
        Some(old) => {
            let was = match (session.folder.rsplit_once('/'), old.rsplit_once('/')) {
                (Some((a, _)), Some((b, name))) if a == b && !name.is_empty() => name.into(),
                _ => short_path(old),
            };
            format!(
                "continues {what} with {} in {folder} (was {was})",
                session.agent
            )
        }
        None => format!("continues {what} with {} in {folder}", session.agent),
    }
}

pub(super) fn failure(error: CallFailed) -> String {
    match error {
        CallFailed::Refused(error) => error.message,
        CallFailed::Offline | CallFailed::Unanswered => "Can't reach the daemon. Try again.".into(),
    }
}

impl Render for Sessions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let failure = 16. * FAILURE_LINES as f32 + 2. * 8.;
        let sources_height = if self.found.sources.is_empty() {
            0.
        } else {
            SOURCES_BAR
        };
        let others = failure * self.failures.len() as f32
            + if self.unused > 0 { OTHERS } else { 0. }
            + sources_height;
        let height = window.viewport_size().height - px(260. + others);
        let page = ((height / px(ROW)) as usize).clamp(1, 16);
        let slow = matches!(self.read, Read::Pending { slow: true, .. });
        let rows = uniform_list(
            "sessions",
            self.lines.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|row| this.row(row, cx)).collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        div()
            .debug_selector(|| "sessions dialog".into())
            .key_context(context::SESSIONS)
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
            .on_action(cx.listener(|s, _: &keys::TickTab, _, cx| s.toggle_line(s.cursor, true, cx)))
            .on_action(cx.listener(|s, _: &keys::NextThread, _, cx| s.step_source(true, cx)))
            .on_action(cx.listener(|s, _: &keys::PreviousThread, _, cx| s.step_source(false, cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, _, cx| s.pick(cx)))
            .on_action(cx.listener(|_, _: &keys::ShowSettings, _, cx| cx.emit(Next::Accounts)))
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
                    .child(input(&self.field, self.picked.is_some(), cx).t14()),
            )
            .children(self.sources_bar(cx))
            .child(
                div()
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .t12()
                    .text_color(p.text_2)
                    .children(slow.then_some(Spinner))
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
            .children(self.failures.iter().map(|text| {
                div().py(px(8.)).px(px(12.)).child(
                    div()
                        .t12()
                        .line_clamp(FAILURE_LINES)
                        .text_ellipsis()
                        .text_color(p.text_2)
                        .debug_selector(|| text.clone())
                        .child(text.clone()),
                )
            }))
            .children(self.others(cx))
    }
}

#[cfg(test)]
mod tests;
