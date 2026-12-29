//! The commands and skills of the agent, in a menu while a message is only a `/` and the start of a name.

use super::Pane;
use crate::rank::{fold, rank};
use crate::theme::{AROUND, GUTTER, Themed as _};
use crate::widgets::{ROW, Type as _, list_row, popover};
use bc_proto::{AccountId, Call, Place, Reply, SlashCommand};
use gpui::{
    Anchor, App, Context, Div, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    Task, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::input::Rope;

const WIDTH: f32 = 680.;
const VISIBLE: usize = 10;
/// No name is longer.
const LONGEST: usize = 200;

#[derive(Default)]
pub(super) struct Slash {
    /// What was typed after the `/`, until the person leaves the menu.
    pub(super) query: Option<String>,
    /// It stays closed until the message begins anew.
    left: bool,
    known: Option<Known>,
    fault: Option<SharedString>,
    /// Indexes into the commands, best match first.
    pub(super) shown: Vec<usize>,
    /// Index into `shown`.
    cursor: usize,
    scroll: UniformListScrollHandle,
    asking: Option<Task<()>>,
}

struct Known {
    of: (AccountId, Place),
    commands: Vec<SlashCommand>,
    /// To search in, each with the index of its command. The aliases come after all the names.
    names: Vec<String>,
    owners: Vec<usize>,
}

impl Known {
    fn new(of: (AccountId, Place), commands: Vec<SlashCommand>) -> Self {
        let names = commands.iter().map(|c| &c.name).enumerate();
        let aliases = commands.iter().enumerate();
        let aliases = aliases.flat_map(|(i, c)| c.aliases.iter().map(move |alias| (i, alias)));
        let (owners, names) = names.chain(aliases).map(|(i, n)| (i, fold(n))).unzip();
        Self {
            of,
            commands,
            names,
            owners,
        }
    }

    fn find(&self, query: &str) -> Vec<usize> {
        let mut seen = vec![false; self.commands.len()];
        let found = rank(query, &self.names).into_iter();
        let found = found.map(|name| self.owners[name]);
        found
            .filter(|&command| !std::mem::replace(&mut seen[command], true))
            .collect()
    }
}

impl Slash {
    pub fn close(&mut self) {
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

    fn search(&mut self) {
        let query = self.query.as_deref().unwrap_or_default();
        self.shown = self.known.as_ref().map_or(vec![], |k| k.find(query));
    }
}

/// `None` for anything but a `/` and what can be the start of a name. A path is not one.
pub(super) fn query(text: &Rope) -> Option<String> {
    if text.len() > LONGEST {
        return None;
    }
    let text = text.to_string();
    let name = text.strip_prefix('/')?;
    (!name.contains(|c: char| c == '/' || c.is_whitespace())).then(|| name.to_owned())
}

impl Pane {
    pub(super) fn type_command(&mut self, text: &Rope, cx: &mut Context<Self>) {
        let query = query(text);
        self.slash.left &= query.is_some();
        if self.slash.left || query.is_none() {
            return self.slash.close();
        }
        let opens = self.slash.query.is_none();
        self.slash.query = query;
        if opens {
            self.ask_for_commands(cx);
        }
        self.slash.search();
        self.slash.move_to(0);
        cx.notify();
    }

    /// Those from before show until the answer comes.
    fn ask_for_commands(&mut self, cx: &mut Context<Self>) {
        let (Some(place), Some(config)) = (self.place(), self.config(cx)) else {
            return;
        };
        let account = config.account;
        let of = (account, place);
        self.slash.fault = None;
        self.slash.known.take_if(|known| known.of != of);
        let answer = self.call(Call::Commands { account, place }, cx);
        self.slash.asking = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                let slash = &mut this.slash;
                match answer {
                    Ok(Reply::Commands(commands)) => {
                        let before = slash.selected().map(|c| c.name.clone());
                        slash.known = Some(Known::new(of, commands));
                        slash.search();
                        let cursor = (0..slash.shown.len()).find(|&row| {
                            slash.cursor = row;
                            slash.selected().map(|c| &c.name) == before.as_ref()
                        });
                        slash.move_to(cursor.unwrap_or_default());
                    }
                    Err(why) if slash.known.is_none() => slash.fault = Some(why.to_string().into()),
                    _ => {}
                }
                cx.notify();
            });
        }));
    }

    fn shows_commands(&self, window: &Window, cx: &App) -> bool {
        self.slash.query.is_some()
            && self.slash.query == query(self.field.read(cx).text())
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
        let open = self.offers_commands(window, cx) || self.slash.fault.is_some();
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
        let (Some(place), Some(command)) = (self.place(), self.slash.selected()) else {
            return false;
        };
        if self.slash.query.as_ref() == Some(&command.name) {
            return false;
        }
        let text = format!("/{} ", command.name);
        self.slash.close();
        self.put_text(self.field.clone(), &text, 0, window, cx);
        self.edit(place, Rope::from(text.as_str()), window, cx);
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
            .child(format!("/{}", command.name));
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
