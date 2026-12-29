//! The dialog to go on with a session that an agent has on disk.

use super::*;
use crate::format::{age, count, counted, now, short_path};
use crate::rank::{fold, has_words};
use crate::store::{CallFailed, Link, StoreEvent};
use crate::theme::{AGE, GUTTER};
use crate::widgets::{ROW, Spinner, button, input, keycap, list_row, waiting};
use bc_proto::{Blocked, Call, Reply, Session};
use gpui::{EventEmitter, ScrollStrategy, UniformListScrollHandle, uniform_list};
use gpui_component::scroll::Scrollbar;
use std::cmp::Reverse;

pub(super) const WIDTH: f32 = 760.;
const FOLDER: f32 = 224.;
const OTHERS: f32 = 40.;
const FAILURE_LINES: usize = 3;
/// Shorter words are not part of an id.
const ID: usize = 8;

/// All of them: those in which somebody wrote, the latest first, and then the others.
#[derive(Default)]
struct Found {
    all: Vec<Session>,
    titles: Vec<String>,
    places: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Session(usize),
    /// So many come now that ran without a person.
    Alone(usize),
}

impl Found {
    fn new(mut all: Vec<Session>) -> Self {
        all.sort_by_key(|s| (!s.person, Reverse(s.last)));
        Self {
            titles: all.iter().map(|s| fold(&s.title)).collect(),
            places: all
                .iter()
                .map(|s| {
                    let from = s.moved_from.as_deref().map(short_path).unwrap_or_default();
                    fold(&format!("{} {} {}", short_path(&s.folder), from, s.agent))
                })
                .collect(),
            all,
        }
    }

    /// Those with all the words: first where the title has them as they were typed, then where it has them somewhere.
    fn lines(&self, filter: &str) -> Vec<Line> {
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
        let words = filter.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'));
        let can = |word: &&str| word.len() >= ID && word.contains(|c: char| c.is_ascii_digit());
        let words: Vec<_> = words.filter(can).collect();
        let is_one = |session: &Session| {
            let id = session.id.as_str();
            let same = |word: &&str| id.contains(word) || (id.len() >= ID && word.contains(id));
            words.iter().any(same)
        };
        let all = self.all.iter().enumerate();
        let named = all.filter(|(_, session)| is_one(session));
        named.map(|(i, _)| Line::Session(i)).collect()
    }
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
    lines: Vec<Line>,
    /// Among the lines.
    cursor: usize,
    scroll: UniformListScrollHandle,
    error: Option<String>,
    /// The daemon reads the one that was picked.
    picked: Option<Task<()>>,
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
            lines: vec![],
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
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
                    cx.background_spawn(async move { Found::new(all.sessions) })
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

    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.lines = self.found.lines(&self.field.read(cx).value());
        self.cursor = 0;
        self.choose(0, cx);
    }

    fn session(&self, line: usize) -> Option<&Session> {
        match self.lines.get(line)? {
            Line::Session(i) => self.found.all.get(*i),
            Line::Alone(_) => None,
        }
    }

    fn choose(&mut self, line: usize, cx: &mut Context<Self>) {
        if self.picked.is_some() {
            return;
        }
        let line = line.min(self.lines.len().saturating_sub(1));
        self.cursor = match self.lines.get(line) {
            Some(Line::Alone(_)) if (1..self.cursor).contains(&line) => line - 1,
            Some(Line::Alone(_)) => line + 1,
            _ => line,
        };
        self.error = None;
        // What stands above the first one comes into sight with it.
        let shown = if line == 0 { 0 } else { self.cursor };
        self.scroll.scroll_to_item(shown, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        let ready = self.picked.is_none() && matches!(self.read, Read::Ready);
        let session = self.session(self.cursor).filter(|s| s.blocked.is_none());
        let Some((engine, session, folder)) = session.filter(|_| ready).map(|s| {
            (
                s.engine.clone(),
                s.id.clone(),
                s.moved_from.is_some().then(|| s.folder.clone()),
            )
        }) else {
            return;
        };
        let reply = (self.store).update(cx, |store, _| {
            store.call(Call::Continue {
                engine,
                session,
                folder,
            })
        });
        self.error = None;
        self.picked = Some(cx.spawn(async move |this, cx| {
            let result = reply.await;
            let _ = this.update(cx, |this, cx| {
                this.picked = None;
                this.error = Some(match result {
                    Ok(Reply::Thread(id)) => return cx.emit(Next::Thread(id)),
                    Ok(_) => "The daemon didn't send a thread.".into(),
                    Err(error) => failure(error),
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn count(&self, cx: &App) -> String {
        match &self.read {
            Read::Pending { slow: true, .. } => "Reading the sessions".into(),
            Read::Pending { .. } | Read::Failed(_) => String::new(),
            Read::Ready if self.found.all.is_empty() => String::new(),
            Read::Ready => {
                let all = counted(self.found.all.len() as u64, "session");
                match self.field.read(cx).value().trim().is_empty() {
                    true => all,
                    false => format!("{} of {all}", count(self.lines.len() as u64)),
                }
            }
        }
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
        if let Some(error) = &self.error {
            return line.text_color(p.fault).child(error.clone());
        }
        if self.picked.is_some() {
            return line.debug_selector(|| "reading".into()).child(waiting(
                "Reading the conversation. A long one takes some seconds.",
            ));
        }
        let Some(session) = self.session(self.cursor) else {
            let filter = self.field.read(cx).value();
            return match &self.read {
                Read::Ready if self.found.all.is_empty() => line.child(
                    "Nothing to continue. What you do with an agent in a terminal shows up here.",
                ),
                Read::Ready => line.child(format!("No session matches \"{}\".", filter.trim())),
                _ => line,
            };
        };
        let folder = short_path(&session.folder);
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
            None => line
                .flex()
                .items_center()
                .gap(px(8.))
                .child(keycap("Enter", cx))
                .child(div().cut().child(continuation(session, &folder))),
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

    fn row(&self, row: usize, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let p = cx.palette();
        let note = || div().flex_none().t12().text_color(p.text_2);
        if let Line::Alone(n) = self.lines.get(row)? {
            let heading = div()
                .h(px(ROW))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(note().medium().child("Ran without a person"))
                .child(note().figures().child(count(*n as u64)))
                .child(div().flex_1().h(px(1.)).bg(p.line));
            return Some(heading.into_any_element());
        }
        let session = self.session(row)?;
        let off = session.blocked.is_some();
        let state = match session.blocked {
            Some(Blocked::NoFolder) if session.folder.is_empty() => "folder unknown",
            Some(Blocked::NoFolder) => "folder is gone",
            Some(Blocked::NoAccount) => "no account can open it",
            None if session.running => "running now",
            None if session.moved_from.is_some() => "moved",
            None => "",
        };
        let title = match session.title.as_str() {
            "" => "No title",
            title => title,
        };
        let faint = off || session.title.is_empty();
        let logo = crate::names::logo_of(&session.engine);
        let line = list_row(row, row == self.cursor, off, cx)
            .child(div().flex_none().size(px(16.)).children(logo.map(|path| {
                let ink = if off {
                    p.text_3
                } else {
                    p.agent(path).unwrap_or(p.text_2)
                };
                icon(path, 16., ink).debug_selector(|| path.into())
            })))
            .child(
                div()
                    .flex_1()
                    .debug_selector(|| title.to_owned())
                    .cut()
                    .text_color(if faint { p.text_3 } else { p.text })
                    .child(title.to_owned()),
            )
            .when(!state.is_empty(), |d| {
                d.child(note().debug_selector(|| state.into()).child(state))
            })
            .child(
                div()
                    .w(px(FOLDER))
                    .flex_none()
                    .cut()
                    .text_ellipsis_start()
                    .t12()
                    .text_color(if off { p.text_3 } else { p.text_2 })
                    .child(short_path(&session.folder)),
            )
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
                this.choose(row, cx);
                this.pick(cx);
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
        let others =
            failure * self.failures.len() as f32 + if self.unused > 0 { OTHERS } else { 0. };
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
