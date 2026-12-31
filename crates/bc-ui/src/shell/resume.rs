//! Agents whose turn was cut because the computer or the daemon went down. The window asks once which of them go on, and
//! a row below the threads stays until the person has answered.

use super::accounts::check;
use super::dialog::Dialog;
use super::*;
use crate::features;
use crate::format::{count, counted};
use crate::names;
use crate::theme::GUTTER;
use crate::widgets::{Move, ROW, avatar, button, keycap, keycap_on_primary, list_row};
use bc_proto::Call;
use gpui::{UniformListScrollHandle, uniform_list};
use gpui_component::scroll::Scrollbar;
use std::ops::Range;

const ICON: &str = features::about(Feature::Resume).icon;

pub(super) struct Stopped {
    /// In the order of the sidebar.
    rows: Vec<ThreadId>,
    unticked: BTreeSet<ThreadId>,
    cursor: usize,
    scroll: UniformListScrollHandle,
    error: Option<String>,
    asking: Option<Task<()>>,
}

impl Stopped {
    fn ticked(&self) -> usize {
        let ticked = |id: &&ThreadId| !self.unticked.contains(id);
        self.rows.iter().filter(ticked).count()
    }
}

fn rows(store: &Store) -> Vec<ThreadId> {
    let mut threads: Vec<_> = store.interrupted().collect();
    threads.sort_by_cached_key(|t| t.order());
    threads.into_iter().map(|t| t.id).collect()
}

impl Shell {
    fn stopped(&mut self) -> Option<&mut Stopped> {
        match self.layer.as_mut().map(|l| &mut l.content) {
            Some(Dialog::Resume(stopped)) => Some(stopped),
            _ => None,
        }
    }

    /// Asks once about each time that an agent was cut, and keeps the list up to date while it is open.
    pub(super) fn offer_to_resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = rows(self.store.read(cx));
        self.offered.retain(|id| rows.contains(id));
        if let Some(stopped) = self.stopped() {
            if rows.is_empty() {
                return self.dismiss(window, cx);
            }
            stopped.cursor = stopped.cursor.min(rows.len() - 1);
            stopped.rows = rows;
        } else if self.layer.is_none() && self.offered.len() < rows.len() {
            self.ask_to_resume(window, cx);
        }
    }

    fn ask_to_resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = rows(self.store.read(cx));
        self.offered = rows.iter().copied().collect();
        let stopped = Stopped {
            rows,
            unticked: BTreeSet::new(),
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            error: None,
            asking: None,
        };
        self.present(Dialog::Resume(stopped), window, cx);
    }

    fn move_in_stopped(&mut self, by: Move, cx: &mut Context<Self>) {
        if let Some(stopped) = self.stopped() {
            stopped.cursor = by.go(stopped.cursor, stopped.rows.len(), ROW, &stopped.scroll);
            cx.notify();
        }
    }

    fn tick_stopped(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(stopped) = self.stopped()
            && stopped.asking.is_none()
            && let Some(&id) = stopped.rows.get(at)
        {
            stopped.cursor = at;
            if !stopped.unticked.remove(&id) {
                stopped.unticked.insert(id);
            }
            cx.notify();
        }
    }

    fn tick_all_stopped(&mut self, cx: &mut Context<Self>) {
        if let Some(stopped) = self.stopped()
            && stopped.asking.is_none()
        {
            stopped.unticked = match stopped.ticked() == stopped.rows.len() {
                true => stopped.rows.iter().copied().collect(),
                false => BTreeSet::new(),
            };
            cx.notify();
        }
    }

    /// The ticked ones go on, or none. The others stay as they are. A thread leaves the list when the daemon has done it,
    /// and the dialog goes with the last one.
    fn answer_stopped(&mut self, resume: bool, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let Some(stopped) = self.stopped() else {
            return;
        };
        if stopped.asking.is_some() || (resume && stopped.ticked() == 0) {
            return;
        }
        let answers: Vec<_> = store.update(cx, |store, _| {
            let calls = stopped.rows.iter().map(|&thread| Call::Resume {
                thread,
                go_on: resume && !stopped.unticked.contains(&thread),
            });
            calls.map(|call| store.call(call)).collect()
        });
        stopped.error = None;
        stopped.asking = Some(cx.spawn_in(window, async move |this, cx| {
            let mut why = None;
            for answer in answers {
                if let Err(error) = answer.await {
                    why.get_or_insert(error.to_string());
                }
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(stopped) = this.stopped() {
                    stopped.asking = None;
                    stopped.error = why;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn stopped_row(&self, cx: &Context<Self>) -> Option<Div> {
        let stopped = self.store.read(cx).interrupted().count();
        if stopped == 0 {
            return None;
        }
        let control = button("resume", "Resume", Look::Secondary, cx)
            .debug_selector(|| "resume".into())
            .on_click(cx.listener(|s, _, w, cx| s.ask_to_resume(w, cx)));
        let label = counted(stopped as u64, "stopped agent");
        Some(
            super::sidebar::notice(cx)
                .debug_selector(|| label.clone())
                .child(icon(ICON, 16., cx.palette().text_2))
                .child(div().flex_1().min_w_0().cut().child(label))
                .child(features::menu(control, Feature::Resume)),
        )
    }

    fn stopped_line(
        &self,
        stopped: &Stopped,
        at: usize,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let p = cx.palette();
        let store = self.store.read(cx);
        let thread = store.thread(*stopped.rows.get(at)?)?;
        let ticked = !stopped.unticked.contains(&thread.id);
        let project = store.project(thread.project)?;
        let account = store.account(thread.config.account);
        let logo = account.and_then(names::logo);
        let title = thread.title.clone();
        let row = list_row(
            ("stopped", thread.id.0 as u64),
            at == stopped.cursor,
            stopped.asking.is_some(),
            cx,
        )
        .debug_selector(|| format!("stopped {title}"))
        .child(check(usize::from(ticked), 1, cx))
        .child(avatar(&project.name, store.tint(project.id), 20., cx))
        .child(div().flex_1().min_w_0().cut().child(title.clone()))
        .child(
            div()
                .flex_none()
                .max_w(px(200.))
                .cut()
                .t12()
                .text_color(p.text_2)
                .child(project.name.clone()),
        )
        .children(logo.map(|path| icon(path, 16., p.agent(path).unwrap_or(p.text_2))))
        .on_click(cx.listener(move |s, _, _, cx| s.tick_stopped(at, cx)));
        Some(row.into_any_element())
    }

    pub(super) fn resume_form(
        &self,
        stopped: &Stopped,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = cx.palette();
        let (ticked, all) = (stopped.ticked(), stopped.rows.len());
        let height = window.viewport_size().height - px(280.);
        let page = ((height / px(ROW)) as usize).clamp(1, 12);
        let rows = uniform_list(
            "stopped agents",
            all,
            cx.processor(|s, range: Range<usize>, _, cx| {
                let Some(Dialog::Resume(stopped)) = s.layer.as_ref().map(|l| &l.content) else {
                    return vec![];
                };
                range
                    .filter_map(|at| s.stopped_line(stopped, at, cx))
                    .collect()
            }),
        )
        .track_scroll(&stopped.scroll)
        .size_full();
        let text = "The computer or the daemon went down while these agents worked. Those that you tick hear that and go on where they stopped. The others wait for your next message.";
        let select = match ticked == all {
            true => "Select none",
            false => "Select all",
        };
        let works = ticked > 0 && stopped.asking.is_none();
        let resume = format!("Resume {}", counted(ticked as u64, "agent"));
        let resume = button(
            "resume-ticked",
            resume,
            if works { Look::Primary } else { Look::Off },
            cx,
        )
        .debug_selector(|| "resume ticked".into())
        .child(match works {
            true => keycap_on_primary("Ctrl+Enter", true, cx),
            false => keycap("Ctrl+Enter", cx),
        })
        .on_click(cx.listener(|s, _, w, cx| s.answer_stopped(true, w, cx)));
        let leave = match stopped.asking.is_some() {
            true => Look::Off,
            false => Look::Ghost,
        };
        let leave = button("leave-stopped", "Leave all stopped", leave, cx)
            .debug_selector(|| "leave all stopped".into())
            .on_click(cx.listener(|s, _, w, cx| s.answer_stopped(false, w, cx)));
        div()
            .key_context(context::RESUME)
            .on_action(cx.listener(|s, _: &keys::Up, _, cx| s.move_in_stopped(Move::Up, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, _, cx| s.move_in_stopped(Move::Down, cx)))
            .on_action(
                cx.listener(|s, _: &keys::PageUp, _, cx| s.move_in_stopped(Move::PageUp, cx)),
            )
            .on_action(
                cx.listener(|s, _: &keys::PageDown, _, cx| s.move_in_stopped(Move::PageDown, cx)),
            )
            .on_action(cx.listener(|s, _: &keys::First, _, cx| s.move_in_stopped(Move::First, cx)))
            .on_action(cx.listener(|s, _: &keys::Last, _, cx| s.move_in_stopped(Move::Last, cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, _, cx| {
                if !keys::held(cx)
                    && let Some(at) = s.stopped().map(|stopped| stopped.cursor)
                {
                    s.tick_stopped(at, cx)
                }
            }))
            .on_action(cx.listener(|s, _: &keys::ResumeAgents, w, cx| {
                if !keys::held(cx) {
                    s.answer_stopped(true, w, cx)
                }
            }))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().t16().child("Resume stopped agents?"))
            .child(div().t14().text_color(p.text_2).child(text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().t12().figures().text_color(p.text_2).child(format!(
                        "{} of {} ticked",
                        count(ticked as u64),
                        count(all as u64)
                    )))
                    .child(
                        button("select-stopped", select, Look::Ghost, cx)
                            .debug_selector(|| "select stopped".into())
                            .on_click(cx.listener(|s, _, _, cx| s.tick_all_stopped(cx))),
                    ),
            )
            .child(
                div()
                    .relative()
                    .pr(px(GUTTER))
                    .h(px(ROW * all.min(page) as f32))
                    .child(rows)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(Scrollbar::vertical(&stopped.scroll)),
                    ),
            )
            .children(stopped.error.as_ref().map(|why| {
                div()
                    .t13()
                    .text_color(p.fault)
                    .debug_selector(|| why.clone())
                    .child(why.clone())
            }))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(leave)
                    .child(resume),
            )
    }
}
