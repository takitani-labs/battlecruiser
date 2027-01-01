//! What is asked of the daemon, and what becomes of its answers.

use super::inks;
use super::select::{Selection, Spot, text};
use super::{State, Terminal};
use crate::store::{Answered, CallFailed};
use crate::theme::Themed as _;
use bc_proto::terminal::{Call, Colors, Input, Lines, Row, Screen, Update};
use bc_proto::{Call as Any, ErrorCode, Reply};
use gpui::{ClipboardItem, Context};
use smol::channel::{Receiver, bounded};
use std::ops::Range;

impl Terminal {
    pub(super) fn call(
        &self,
        call: Call,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Answered> + use<> {
        let call = match self.instance {
            Some(instance) => Any::AgentTerminal { instance, call },
            None => Any::Terminal {
                thread: self.id,
                call,
            },
        };
        self.store.update(cx, |store, _| store.call(call))
    }

    /// Shows the shell of the thread. Without one it starts one or says so.
    pub(super) fn attach(&mut self, start: bool, cx: &mut Context<Self>) {
        self.notice = None;
        self.wants = Some(start);
        if start {
            self.state = State::Starting;
        }
        self.connect(cx);
        cx.notify();
    }

    pub(crate) fn connect(&mut self, cx: &mut Context<Self>) {
        // Hybrid can attach before the first terminal layout.
        let size = match self.cells {
            Some(cells) => cells.size,
            None if self.instance.is_some() => bc_proto::terminal::AGENT_SIZE,
            None => return,
        };
        let Some(start) = self.wants.take() else {
            return;
        };
        let open = if start { Call::Open } else { Call::Show };
        let mut answer = Box::pin(self.call(open(size), cx));
        self.listening = Some(cx.spawn(async move |this, cx| {
            let mut first = true;
            let mut painted: Option<Receiver<()>> = None;
            loop {
                let said = answer.await;
                // A window that nobody sees paints nothing and asks for nothing more.
                if let Some(painted) = painted.take() {
                    let _ = painted.recv().await;
                }
                let heard = this.update(cx, |this, cx| {
                    let up = this.heard(said, first, cx);
                    up.then(|| (Box::pin(this.call(Call::Next, cx)), this.until_painted()))
                });
                let Ok(Some((next, until))) = heard else {
                    return;
                };
                (answer, painted) = (next, Some(until));
                first = false;
            }
        }));
        self.colors = None;
        self.tell_colors(cx);
        let active = std::mem::take(&mut self.active);
        self.tell_focus(active, cx);
    }

    fn until_painted(&mut self) -> Receiver<()> {
        let (tell, painted) = bounded(1);
        self.unpainted = Some(tell);
        painted
    }

    /// Whether there is more to come.
    fn heard(&mut self, answer: Answered, first: bool, cx: &mut Context<Self>) -> bool {
        cx.notify();
        let was_there = matches!(self.state, State::Up | State::Ended);
        let update = match answer {
            Ok(Reply::Terminal(update)) => update,
            Err(CallFailed::Refused(error)) if error.code == ErrorCode::Gone => {
                self.state = State::None;
                if was_there {
                    self.ended();
                }
                return false;
            }
            // What is there stays until there is a connection again. The window says that there is none.
            Err(CallFailed::Offline | CallFailed::Unanswered) if self.state != State::Starting => {
                return false;
            }
            Err(error) => {
                self.state = match self.is_removed(cx) {
                    true => State::None,
                    false => State::Failed(error.to_string()),
                };
                self.clear();
                return false;
            }
            Ok(_) => return false,
        };
        if first {
            self.forget();
        }
        self.state = State::Up;
        self.apply(update);
        if self.screen.frame.ended {
            self.ended();
        }
        self.state == State::Up
    }

    /// All that the daemon says again. Its lines keep their numbers, so somebody who read them is still there.
    fn forget(&mut self) {
        self.screen = Screen::default();
        self.past.clear();
        self.selection = None;
    }

    fn clear(&mut self) {
        self.forget();
        self.place.change(|place| {
            place.go_to_end();
            place.follow(&self.screen);
        });
    }

    fn ended(&mut self) {
        self.state = State::Ended;
        (self.notice, self.asked) = (None, None);
        self.marked.clear();
        self.loading = None;
        self.screen.frame.ended = true;
        self.place.change(|place| place.follow(&self.screen));
    }

    fn apply(&mut self, update: Update) {
        let new = update.frame;
        let dialog_changed = new.dialog != self.screen.frame.dialog;
        let place = self.place.get();
        let others = new.alternate != self.screen.frame.alternate || place.is_past(&new);
        if others {
            self.past.clear();
        } else if !place.is_at_end() {
            self.past.keep(&self.screen, new.top);
        }
        // A program can write into it meanwhile. It stays on its cells.
        let gone = |all: &mut Selection| others || all.range.start.line < new.oldest;
        self.selection.take_if(gone);
        self.screen.apply(update);
        if dialog_changed && new.dialog.is_some() && self.inline.is_some() {
            self.reset_dialog();
        }
        self.place.change(|place| place.follow(&self.screen));
        if self.place.get().is_at_end() {
            self.past.clear();
        } else {
            self.past.forget(new.oldest);
        }
    }

    /// Asks for the lines of the scrollback that are in sight, and for some around them.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        if self.loading.is_some() || self.state != State::Up {
            return;
        }
        let Some(Range { start, end }) = self.past.missing(&self.place.get()) else {
            return;
        };
        let answer = self.call(
            Call::Lines {
                from: start,
                to: end,
            },
            cx,
        );
        self.loading = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = None;
                // Without any, the next update says why.
                if let Ok(Reply::Lines(lines)) = answer
                    && !lines.rows.is_empty()
                {
                    this.past.fill(lines);
                    cx.notify();
                }
            });
        }));
    }

    /// The daemon hears of the newest size, and of the next one when it has dealt with that.
    pub(super) fn resize(&mut self, cx: &mut Context<Self>) {
        let Some(size) = self.cells.map(|cells| cells.size) else {
            return;
        };
        if self.resizing.is_some() || self.listening.is_none() {
            return;
        }
        let answer = self.call(Call::Resize(size), cx);
        self.resizing = Some(cx.spawn(async move |this, cx| {
            let _ = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.resizing = None;
                if this.cells.is_some_and(|cells| cells.size != size) {
                    this.resize(cx);
                }
            });
        }));
    }

    /// After a shell was opened, and with another theme.
    pub(super) fn tell_colors(&mut self, cx: &mut Context<Self>) {
        let p = cx.palette();
        let colors = Colors {
            text: inks::bytes(p.text),
            ground: inks::bytes(p.display),
        };
        if self.listening.is_some() && self.colors != Some(colors) {
            self.colors = Some(colors);
            drop(self.call(Call::Colors(colors), cx));
        }
    }

    /// Whether keys go there. Some programs want to know, as an editor that then reads its file again.
    pub(super) fn tell_focus(&mut self, active: bool, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.active, active);
        if before != active && self.listening.is_some() {
            drop(self.call(Call::Input(Input::Focus(active)), cx));
        }
    }

    pub(super) fn tell(&mut self, input: Input, cx: &mut Context<Self>) {
        self.tell_key(Call::Input(input), cx);
    }

    pub(super) fn tell_key(&mut self, call: Call, cx: &mut Context<Self>) {
        let answer = self.call(call, cx);
        cx.spawn(async move |this, cx| {
            let notice = match answer.await {
                Ok(_) => None,
                Err(CallFailed::Refused(error)) => match error.code {
                    // The last update says so.
                    ErrorCode::Gone => return,
                    ErrorCode::Busy => Some("The program does not read what you type.".into()),
                    _ => Some(error.message.into()),
                },
                Err(error) => Some(error.to_string().into()),
            };
            let _ = this.update(cx, |this, cx| this.say(notice, cx));
        })
        .detach();
    }

    /// A whole build log can be more than is here, and more than one answer holds.
    pub(super) fn copy_lines(&mut self, range: Range<Spot>, cx: &mut Context<Self>) {
        self.copying = Some(cx.spawn(async move |this, cx| {
            let (mut next, last) = (range.start.line, range.end.line);
            let mut rows: Vec<(u64, Row)> = vec![];
            while next <= last {
                let here = this.update(cx, |this, cx| {
                    let at = next.checked_sub(this.place.get().top);
                    let at = at.and_then(|at| this.screen.rows.get(at as usize..));
                    match at {
                        Some(rows) => Ok(Lines {
                            from: next,
                            rows: rows.to_vec(),
                        }),
                        None => Err(this.call(
                            Call::Lines {
                                from: next,
                                to: last + 1,
                            },
                            cx,
                        )),
                    }
                });
                let lines = match here {
                    Ok(Ok(lines)) => lines,
                    Ok(Err(answer)) => match answer.await {
                        Ok(Reply::Lines(lines)) => lines,
                        _ => break,
                    },
                    Err(_) => return,
                };
                if lines.rows.is_empty() {
                    break;
                }
                rows.extend((lines.from..=last).zip(lines.rows));
                next = rows.last().map_or(u64::MAX, |(line, _)| line + 1);
            }
            let wanted = last - range.start.line + 1;
            let gone = wanted.saturating_sub(rows.len() as u64);
            let text = text(&range, rows.iter().map(|(line, row)| (*line, row)));
            let _ = this.update(cx, |this, cx| {
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                let gone = (gone > 0).then(|| {
                    let lines = crate::format::counted(gone, "line");
                    format!("Copied without {lines} that the shell no longer has.").into()
                });
                this.say(gone, cx);
            });
        }));
    }
}
