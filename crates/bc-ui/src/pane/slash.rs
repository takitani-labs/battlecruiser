//! The commands and skills of the agent, in a menu while somebody types a `/` and the start of a name.

use super::Pane;
use crate::rank::{fold, rank};
use crate::store::Answered;
use crate::theme::{AROUND, GUTTER, Themed as _};
use crate::widgets::{ROW, Type as _, list_row, popover};
use bc_proto::{AccountId, Call, Place, Reply, SlashCommand};
use gpui::{
    Anchor, App, Context, Div, EntityInputHandler as _, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px,
    uniform_list,
};
use gpui_component::input::{Rope, RopeExt as _};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

const WIDTH: f32 = 680.;
const VISIBLE: usize = 10;
const PAUSE: Duration = Duration::from_millis(300);
/// No name is longer.
const LONGEST: usize = 200;

#[derive(Default)]
pub(super) struct Slash {
    /// What was typed after the `/`, until the person leaves the menu.
    pub(super) query: Option<String>,
    /// It stays closed until another word begins.
    left: bool,
    /// The one that the menu is open for.
    of: Option<Of>,
    known: Option<Rc<Known>>,
    lists: HashMap<Of, Rc<Known>>,
    fault: Option<SharedString>,
    /// Indexes into the commands, best match first.
    pub(super) shown: Vec<usize>,
    /// Index into `shown`.
    cursor: usize,
    scroll: UniformListScrollHandle,
    asking: Option<(Of, Task<()>)>,
    soon: Option<Task<()>>,
    /// Most tests count the calls of something else.
    #[cfg(test)]
    pub(super) expects: bool,
}

type Of = (AccountId, Place);

struct Known {
    commands: Vec<SlashCommand>,
    /// To search in, each with the index of its command. The aliases come after all the names.
    names: Vec<String>,
    owners: Vec<usize>,
}

impl Known {
    fn new(commands: Vec<SlashCommand>) -> Self {
        let names = commands
            .iter()
            .map(|c| c.name.trim_start_matches(['/', '$']))
            .enumerate();
        let aliases = commands.iter().enumerate();
        let aliases =
            aliases.flat_map(|(i, c)| c.aliases.iter().map(move |alias| (i, alias.as_str())));
        let (owners, names) = names.chain(aliases).map(|(i, n)| (i, fold(n))).unzip();
        Self {
            commands,
            names,
            owners,
        }
    }

    fn find(&self, query: &str) -> Vec<usize> {
        let mut seen = vec![false; self.commands.len()];
        let typed = fold(query);
        // Loose matches would catch a path like `/tmp`.
        let found = rank(query, &self.names).into_iter();
        let found = found.filter(|&name| self.names[name].contains(&typed));
        let found = found.map(|name| self.owners[name]);
        found
            .filter(|&command| !std::mem::replace(&mut seen[command], true))
            .collect()
    }
}

impl Slash {
    pub(super) fn reset(&mut self) {
        self.left = false;
        self.soon = None;
        self.close();
    }

    /// The lists also have our skills, and the person changed them.
    pub(super) fn forget(&mut self) {
        self.lists.clear();
    }

    fn close(&mut self) {
        self.query = None;
    }

    fn selected(&self) -> Option<&SlashCommand> {
        let index = *self.shown.get(self.cursor)?;
        self.known.as_ref()?.commands.get(index)
    }

    fn move_to(&mut self, cursor: usize) {
        self.cursor = cursor;
        self.scroll.scroll_to_item(cursor, ScrollStrategy::Nearest);
    }

    /// Ours stand first, in place of what the agent has under the same name.
    fn answered(&mut self, of: Of, answer: Answered, own: Vec<SlashCommand>) {
        let commands = match answer {
            Ok(Reply::Commands(mut commands)) => {
                commands.retain(|c| !own.iter().any(|own| own.name == c.name));
                own.into_iter().chain(commands).collect()
            }
            Err(why) if self.known.is_none() && self.of == Some(of) => {
                self.fault = Some(why.to_string().into());
                return;
            }
            _ => return,
        };
        // Most worktrees have the same ones, and a list can be long.
        let same = self.lists.values().find(|known| known.commands == commands);
        let known = same
            .cloned()
            .unwrap_or_else(|| Rc::new(Known::new(commands)));
        self.lists.insert(of, known.clone());
        if self.of != Some(of) || self.query.is_none() {
            return;
        }
        let before = self.selected().map(|c| c.name.clone());
        self.known = Some(known);
        self.search();
        let cursor = (0..self.shown.len()).find(|&row| {
            self.cursor = row;
            self.selected().map(|c| &c.name) == before.as_ref()
        });
        self.move_to(cursor.unwrap_or_default());
    }

    fn search(&mut self) {
        let query = self.query.as_deref().unwrap_or_default();
        self.shown = self.known.as_ref().map_or(vec![], |k| k.find(query));
    }
}

/// What stands between a `/` that begins a word and the caret. A path is not one.
pub(super) fn query(text: &Rope, caret: usize) -> Option<String> {
    // Never complete a prefix inside an existing word or path.
    if text
        .slice(caret..)
        .chars()
        .next()
        .is_some_and(|c| !c.is_whitespace())
    {
        return None;
    }
    let start = text.floor_char_boundary(caret.saturating_sub(LONGEST));
    let before = text.slice(start..caret).to_string();
    let word = before.rsplit(char::is_whitespace).next()?;
    let name = word.strip_prefix('/')?;
    (!name.contains('/') && (word.len() < before.len() || start == 0)).then(|| name.to_owned())
}

impl Pane {
    pub(super) fn type_command(&mut self, text: &Rope, cx: &mut Context<Self>) {
        let query = query(text, self.field.read(cx).cursor());
        self.slash.left &= query.is_some() && self.slash.of == self.commands_of(cx);
        if self.slash.left || query.is_none() {
            return self.slash.close();
        }
        let of = self.commands_of(cx);
        if of.is_none() {
            return self.slash.close();
        }
        let opens = self.slash.query.is_none() || self.slash.of != of;
        self.slash.query = query;
        if opens {
            self.slash.of = of;
            self.slash.fault = None;
            // Those from before show until the answer comes.
            self.slash.known = of.and_then(|of| self.slash.lists.get(&of).cloned());
            if self.slash.known.is_none() || !self.new_acp_session(cx) {
                self.ask_for_commands(cx);
            }
        }
        self.slash.search();
        self.slash.move_to(0);
        cx.notify();
    }

    /// So that they are there when somebody types the `/`. Not for each thread that somebody only passes.
    pub(super) fn expect_commands(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        if !self.slash.expects {
            return;
        }
        self.slash.soon = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                let of = this.commands_of(cx);
                if let Some(of) = of
                    && this
                        .store
                        .read(cx)
                        .account(of.0)
                        .is_some_and(|a| a.engine == "claude")
                    && !this.slash.lists.contains_key(&of)
                    && this.slash.asking.is_none()
                {
                    this.ask_for_commands(cx);
                }
            });
        }));
    }

    // A new ACP session may create an entry in the agent's history. Ask once, on demand.
    fn new_acp_session(&self, cx: &App) -> bool {
        self.slash.of.is_some_and(|(account, place)| {
            matches!(place, Place::NewIn(_))
                && self
                    .store
                    .read(cx)
                    .account(account)
                    .is_some_and(|a| !matches!(a.engine.as_str(), "claude" | "codex"))
        })
    }

    /// Threads in the folder of their project have the same ones. A worktree that was removed is not there to look in.
    fn commands_of(&self, cx: &App) -> Option<Of> {
        let place = self.place()?;
        let account = self.config(cx)?.account;
        let engine = &self.store.read(cx).account(account)?.engine;
        if self.read_only(cx) && !(self.hybrid(cx) && engine == "codex") {
            return None;
        }
        let place = match place {
            Place::Thread(id) => match self.store.read(cx).thread(id)? {
                thread
                    if thread.worktree.as_ref().is_some_and(|w| w.removed)
                        || (thread.worktree.is_none()
                            && matches!(engine.as_str(), "claude" | "codex")) =>
                {
                    Place::NewIn(thread.project)
                }
                _ => place,
            },
            Place::NewIn(_) => place,
        };
        Some((account, place))
    }

    fn ask_for_commands(&mut self, cx: &mut Context<Self>) {
        let Some(of) = self.commands_of(cx) else {
            return;
        };
        if self
            .slash
            .asking
            .as_ref()
            .is_some_and(|(now, _)| *now == of)
        {
            return;
        }
        let (account, place) = of;
        let answer = self.call(Call::Commands { account, place }, cx);
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.slash.asking = None;
                let own = this.own_commands(cx);
                this.slash.answered(of, answer, own);
                if this.slash.query.is_some() {
                    cx.notify();
                }
            });
        });
        self.slash.asking = Some((of, task));
    }

    fn shows_commands(&self, window: &Window, cx: &App) -> bool {
        self.slash.query.is_some()
            && self.slash.of == self.commands_of(cx)
            && self.slash.query == {
                let field = self.field.read(cx);
                query(field.text(), field.cursor())
            }
            && self.menu.is_none()
            && self.field.focus_handle(cx).is_focused(window)
            && self.current().is_some_and(|s| !s.draft.locked())
    }

    /// The keys belong to the menu.
    pub(super) fn offers_commands(&self, window: &Window, cx: &App) -> bool {
        self.shows_commands(window, cx) && !self.slash.shown.is_empty()
    }

    pub(super) fn move_command(
        &mut self,
        down: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.offers_commands(window, cx) {
            return false;
        }
        let (at, count) = (self.slash.cursor, self.slash.shown.len());
        let step = if down { 1 } else { count - 1 };
        self.slash.move_to((at + step) % count);
        cx.notify();
        true
    }

    pub(super) fn leave_commands(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let open = self.offers_commands(window, cx)
            || self.slash.fault.is_some()
            || self
                .slash
                .asking
                .as_ref()
                .is_some_and(|(of, _)| Some(*of) == self.slash.of);
        if !open || !self.shows_commands(window, cx) {
            return false;
        }
        self.slash.left = true;
        self.slash.close();
        cx.notify();
        true
    }

    /// Writes the selected one into the message, for its arguments to follow. No when its whole name is there already.
    pub(super) fn pick_command(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.offers_commands(window, cx) {
            return false;
        }
        let (Some(query), Some(command)) = (&self.slash.query, self.slash.selected()) else {
            return false;
        };
        if command.name.strip_prefix('/') == Some(query.as_str()) {
            return false;
        }
        let typed = query.encode_utf16().count() + 1;
        let text = format!("{} ", command.name);
        self.slash.close();
        self.field.update(cx, |field, cx| {
            let caret = field.text().offset_to_offset_utf16(field.cursor());
            field.replace_text_in_range(Some(caret - typed..caret), &text, window, cx);
        });
        true
    }

    pub(super) fn commands(&self, fresh: bool, window: &Window, cx: &Context<Self>) -> Option<Div> {
        if !self.shows_commands(window, cx) {
            return None;
        }
        let p = cx.palette();
        let content = if let Some(why) = &self.slash.fault {
            let why = div()
                .px(px(12.))
                .py(px(8.))
                .t13()
                .text_color(p.fault)
                .child(why.clone());
            why.into_any_element()
        } else if self.slash.shown.is_empty() {
            return None;
        } else {
            self.command_rows(window, cx).into_any_element()
        };
        // On a new thread the composer sits in the middle of the window.
        let place = div().absolute().left_0();
        let (place, corner) = if fresh {
            (place.bottom(px(-8.)), Anchor::TopLeft)
        } else {
            (place.top(px(-8.)), Anchor::BottomLeft)
        };
        let content = div()
            .debug_selector(|| "commands".into())
            .w(px(WIDTH))
            .max_w(window.viewport_size().width - px(32.))
            .child(content);
        Some(place.child(popover(corner, content, cx)))
    }

    fn command_rows(&self, window: &Window, cx: &Context<Self>) -> Div {
        let slash = &self.slash;
        let count = slash.shown.len();
        let fits = ((window.viewport_size().height - px(AROUND)) / px(ROW)) as usize;
        let page = fits.clamp(1, VISIBLE);
        let rows = uniform_list(
            "commands",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|row| this.command_row(row, cx)).collect()
            }),
        )
        .track_scroll(&slash.scroll)
        .h(px(ROW * count.min(page) as f32));
        let bar = gpui_component::scroll::Scrollbar::vertical(&slash.scroll);
        div()
            .relative()
            .when(count > page, |d| d.pr(px(GUTTER)))
            .child(rows)
            .child(div().absolute().inset_0().child(bar))
    }

    fn command_row(&self, row: usize, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = cx.palette();
        let slash = &self.slash;
        let command = slash.known.as_ref()?.commands.get(*slash.shown.get(row)?)?;
        let name = div()
            .flex_none()
            .min_w(px(200.))
            .medium()
            .text_color(p.text)
            .child(command.name.clone());
        let description = div()
            .flex_1()
            .cut()
            .t12()
            .text_color(p.text_2)
            .child(command.description.clone());
        Some(
            list_row(row, row == slash.cursor, false, cx)
                .debug_selector(move || format!("command {row}"))
                .child(name)
                .child(description)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.slash.cursor = row;
                    this.pick_command(window, cx);
                    this.focus_composer(window, cx);
                })),
        )
    }
}
