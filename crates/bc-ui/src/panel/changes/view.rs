use super::{Changes, Found, Open};
use crate::format::{self, bytes, count, counted};
use crate::keys::{self, context};
use crate::theme::{CONTROL, GUTTER, HEIGHT, Palette, Themed as _};
use crate::widgets::{Look, Move, Type as _, action, button, icon, ring, waiting};
use bc_proto::{ChangeKind, Changed, ChangedFile, FilePath, Worktree};
use gpui::{
    AnyView, Context, Div, HighlightStyle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Stateful, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::scroll::Scrollbar;
use gpui_component::tooltip::Tooltip;
use std::ops::Range;

pub const ROW: f32 = HEIGHT;
/// The column that says what happened to a file.
const KIND: f32 = 72.;

/// A name can have any character. One that would break the line shows as it is written in code.
fn shown(path: &FilePath) -> String {
    let mut text = String::new();
    for c in path.to_string().chars() {
        match c.is_control() {
            true => text.extend(c.escape_default()),
            false => text.push(c),
        }
    }
    text
}

/// The name of a file, and the folder that it is in. A repository inside this one ends with a slash.
fn split(path: &FilePath) -> (String, String) {
    let path = shown(path);
    let end = path.trim_end_matches('/').len();
    match path.get(..end).and_then(|path| path.rfind('/')) {
        Some(at) => (path[at + 1..].into(), path[..at].into()),
        None => (path, String::new()),
    }
}

fn kind(file: &ChangedFile, p: &Palette) -> (&'static str, Hsla) {
    match file.kind {
        ChangeKind::Added => ("Added", p.add),
        ChangeKind::Changed => ("Changed", p.text_2),
        ChangeKind::Deleted => ("Deleted", p.del),
        ChangeKind::Moved => ("Moved", p.text_2),
        ChangeKind::Mode => ("Mode", p.text_2),
        ChangeKind::Submodule => ("Submodule", p.text_2),
        ChangeKind::Conflict => ("Conflict", p.ask),
    }
}

/// "+12  -3", as one text: a list has many of them in sight.
fn lines(lines: Changed, p: &Palette) -> Div {
    let number = |sign: &str, n: u32| match n {
        0 => String::new(),
        n => format!("{sign}{}", count(n.into())),
    };
    let mut text = number("+", lines.added);
    let removed = number("-", lines.removed);
    if !text.is_empty() && !removed.is_empty() {
        text.push_str("  ");
    }
    let from = text.len();
    text.push_str(&removed);
    let red = (lines.removed > 0).then(|| (from..text.len(), HighlightStyle::color(p.del)));
    let text = StyledText::new(text).with_highlights(red);
    div()
        .flex_none()
        .t12()
        .figures()
        .text_color(p.add)
        .child(text)
}

fn since(worktree: Option<&Worktree>) -> String {
    match worktree {
        None => "not committed".into(),
        Some(Worktree { base: None, .. }) => "since the thread began".into(),
        Some(Worktree {
            base: Some(base), ..
        }) => format!("since {base}"),
    }
}

/// What the lines of a diff can't say.
pub(super) fn notes(open: &Open) -> String {
    let file = &open.file;
    let mut notes = vec![];
    if open.gone {
        return "This file has no changes any more.".into();
    }
    if let Some(from) = &file.from {
        notes.push(format!("It was {}.", shown(from)));
    }
    notes.extend(open.failed.clone());
    let part = open.lines.as_ref().map(|(part, _)| part);
    let none = part.is_some_and(|part| part.total == 0);
    notes.push(match file.kind {
        _ if file.binary => "It is binary or very large, so there are no lines to show.".into(),
        ChangeKind::Mode => "Only whether it can be executed has changed.".into(),
        ChangeKind::Conflict => "Two sides changed it, and nobody has decided yet.".into(),
        ChangeKind::Submodule => {
            "It is a repository of its own. Only its commit counts here.".into()
        }
        _ if open.ends => "Only the ends of its lines have changed.".into(),
        ChangeKind::Moved if none => "Nothing in it has changed.".into(),
        _ if none => "There are no lines in it.".into(),
        _ => String::new(),
    });
    if let Some(part) = part.filter(|part| part.bytes < part.total) {
        let (here, all) = (bytes(part.bytes), bytes(part.total));
        notes.push(format!("Cut: the first {here} of {all} are here."));
    }
    notes.retain(|note| !note.is_empty());
    notes.join(" ")
}

fn removed(worktree: &Worktree) -> String {
    match &worktree.branch {
        Some(branch) => format!(
            "The worktree is removed. Its branch {branch} is still there, and the next message brings the folder back."
        ),
        None => "The worktree is removed. The next message brings the folder back.".into(),
    }
}

impl Changes {
    /// Why there is nothing.
    pub(super) fn sentence(&self) -> String {
        if let Some(why) = &self.failed {
            return why.clone();
        }
        match &self.found {
            None if self.list.slow => "Reading the changes".into(),
            None => String::new(),
            Some(Found::NoRepository) => {
                "The folder of this thread is in no git repository.".into()
            }
            Some(Found::Some(_)) => match &self.worktree {
                None => "Everything is committed.".into(),
                worktree => format!("Nothing has changed {}.", since(worktree.as_ref())),
            },
        }
    }

    fn summary(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let text = div().flex_1().min_w_0();
        let text = match &self.found {
            Some(Found::Some(all)) if !all.files.is_empty() => {
                let files = counted(all.files.len() as u64, "file");
                text.flex()
                    .items_center()
                    .gap(px(4.))
                    .child(div().flex_none().medium().text_color(p.text).child(files))
                    .child(div().cut().child(since(self.worktree.as_ref())))
                    .child(lines(all.lines, p).pl(px(8.)))
                    .when(all.committed, |d| {
                        let word = div().cut().pl(px(8.)).child("Everything is committed");
                        d.child(word.debug_selector(|| "committed".into()))
                    })
            }
            _ if self.failed.is_some() => text.text_color(p.fault).child(self.sentence()),
            None if self.list.slow => text.child(waiting(self.sentence())),
            _ => text.child(self.sentence()),
        };
        let reload = action("read-again", Look::Ghost, cx)
            .debug_selector(|| "read again".into())
            .px(px(8.))
            .tooltip(|window, cx| {
                Tooltip::new(keys::called("Read again (Ctrl+R)")).build(window, cx)
            })
            .child(icon("bc/reload.svg", 16., p.text_2))
            .on_click(cx.listener(|this, _, _, cx| this.read_again(cx)));
        div()
            .min_h(px(HEIGHT))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(text)
            .when(self.list.slow && self.found.is_some(), |d| {
                let word = waiting("Reading").flex_none().text_color(p.text_3);
                d.child(word.debug_selector(|| "reading".into()))
            })
            .child(reload)
    }

    fn branch(&self, worktree: &Worktree, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let line = div().min_h(px(HEIGHT)).flex().items_center().gap(px(8.));
        if worktree.removed {
            let text = div().flex_1().min_w_0().py(px(4.)).child(removed(worktree));
            return line.child(text.debug_selector(|| "removed".into()));
        }
        let known = worktree.branch.is_some();
        let name = format::branch(worktree).to_owned();
        let name = div().cut().medium().text_color(p.text).child(name);
        let from = worktree.base.as_ref().filter(|_| known);
        let from = from.map(|base| format!("from {base}"));
        let (label, look) = match self.store.read(cx).removing(self.id) {
            true => ("Removing the worktree", Look::Off),
            false => ("Remove worktree", Look::Ghost),
        };
        line.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .gap(px(4.))
                .when(known, |d| d.child(div().flex_none().child("Branch")))
                .child(name)
                .children(from.map(|from| div().flex_none().max_w_full().cut().child(from))),
        )
        .child(
            button("remove-worktree", label, look, cx)
                .debug_selector(|| "remove worktree".into())
                .px(px(8.))
                .on_click(cx.listener(|this, _, window, cx| this.remove(window, cx))),
        )
    }

    fn head(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        // Why it failed says what became of a folder that is gone.
        let worktree = self.worktree.as_ref();
        let worktree = worktree.filter(|w| !w.removed || self.failed.is_none());
        // Without files it stands in the place of their number.
        let failed = self.failed.clone().filter(|_| !self.files().is_empty());
        let fault = |name: &'static str, why: String| {
            div()
                .debug_selector(move || name.into())
                .py(px(4.))
                .text_color(p.fault)
                .child(why)
        };
        div()
            .flex_none()
            .pl(px(16.))
            .pr(px(8.))
            .py(px(4.))
            .border_b_1()
            .border_color(p.line)
            .t13()
            .text_color(p.text_2)
            .child(self.summary(cx))
            .children(failed.map(|why| fault("failed", why)))
            .children(worktree.map(|w| self.branch(w, cx)))
            .children(self.refused.clone().map(|why| fault("refused", why)))
    }

    fn row(&self, row: usize, focused: bool, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let p = cx.palette();
        let file = self.files().get(row)?;
        let (name, folder) = split(&file.path);
        let from = file
            .from
            .as_ref()
            .map(|from| format!("was {}", shown(from)));
        let more = [Some(folder).filter(|folder| !folder.is_empty()), from];
        let more = more.into_iter().flatten().collect::<Vec<_>>().join(", ");
        let path = format!("{name}  {more}");
        let quiet = HighlightStyle::color(p.text_3);
        let path = StyledText::new(path)
            .with_highlights([(name.len()..name.len() + 2 + more.len(), quiet)]);
        let (word, ink) = kind(file, p);
        let card = div()
            .id(row)
            .debug_selector(|| format!("file {row}"))
            .w_full()
            .h(px(ROW))
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(px(CONTROL))
            .hover(|s| s.bg(p.panel))
            .when(focused && self.cursor == row, |d| {
                d.shadow(vec![ring(p.focus, 2., true)])
            })
            .child(
                div()
                    .w(px(KIND))
                    .flex_none()
                    .t12()
                    .text_color(ink)
                    .child(word),
            )
            .child(div().flex_1().cut().t13().text_color(p.text).child(path))
            .child(self.amount(file, cx).pl(px(8.)))
            .on_click(cx.listener(move |this, _, window, cx| this.pick(row, window, cx)));
        Some(card)
    }

    fn amount(&self, file: &ChangedFile, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let word = |text: &'static str| div().flex_none().t12().text_color(p.text_3).child(text);
        match file.lines {
            Some(some) => lines(some, p),
            None if file.binary => word("Binary"),
            None if file.kind == ChangeKind::Submodule => word(""),
            None => word("Not counted"),
        }
    }

    fn list(&self, window: &Window, cx: &Context<Self>) -> Div {
        let focused = self.focus.is_focused(window);
        let files = uniform_list(
            "changes",
            self.files().len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range.filter_map(|row| this.row(row, focused, cx)).collect()
            }),
        )
        .size_full()
        // With the edge of the list its text begins where that of the head does.
        .pl(px(6.))
        .pr(px(GUTTER))
        .track_scroll(&self.scroll);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .m(px(2.))
            .child(files)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::vertical(&self.scroll)),
            )
    }

    /// The way back, the file and where it is in the list.
    fn way(&self, open: &Open, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let (name, folder) = split(&open.file.path);
        let whole = shown(&open.file.path);
        let all = self.files().len();
        // Another file has the place of one that is gone.
        let next = self.cursor + usize::from(!open.gone);
        let turn = |id: &'static str, path, forward: bool, there: bool| {
            let ink = if there { p.text } else { p.text_3 };
            action(id, Look::Ghost, cx)
                .debug_selector(move || id.into())
                .px(px(8.))
                .child(icon(path, 16., ink))
                .on_click(cx.listener(move |this, _, window, cx| this.step(forward, window, cx)))
        };
        let back = action("all-files", Look::Ghost, cx)
            .debug_selector(|| "all files".into())
            .px(px(8.))
            .child(icon("icons/arrow-left.svg", 16., p.text_2))
            .child("All")
            .tooltip(|window, cx| Tooltip::new("All files (Esc)").build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let (word, ink) = kind(&open.file, p);
        let notes = notes(open);
        div()
            .flex_none()
            .px(px(8.))
            .py(px(4.))
            .border_b_1()
            .border_color(p.line)
            .t13()
            .child(
                div()
                    .h(px(HEIGHT))
                    .flex()
                    .items_center()
                    .child(back)
                    .child(icon("icons/chevron-right.svg", 14., p.text_3).mx(px(4.)))
                    .child(
                        div()
                            .id("path")
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .tooltip(move |window, cx| {
                                Tooltip::new(whole.clone()).build(window, cx)
                            })
                            .child(div().cut().bold().child(name))
                            .child(
                                div()
                                    .flex_grow_1()
                                    .flex_basis(px(0.))
                                    .cut()
                                    .t12()
                                    .text_color(p.text_3)
                                    .child(folder),
                            ),
                    )
                    .child(turn(
                        "previous-file",
                        "icons/chevron-left.svg",
                        false,
                        self.cursor > 0,
                    ))
                    .child(turn(
                        "next-file",
                        "icons/chevron-right.svg",
                        true,
                        next < all,
                    )),
            )
            .child(
                div()
                    .min_h(px(24.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .t12()
                    .text_color(p.text_2)
                    .when(!open.gone, |d| {
                        d.child(div().text_color(ink).child(word))
                            .child(self.amount(&open.file, cx))
                            .child(div().flex_1())
                            .child(format!(
                                "{} of {}",
                                count(self.cursor as u64 + 1),
                                count(all as u64)
                            ))
                    }),
            )
            .when(!notes.is_empty(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "notes".into())
                        .px(px(8.))
                        .py(px(4.))
                        .text_color(p.text_2)
                        .child(notes),
                )
            })
    }

    fn file(&self, open: &Open, cx: &Context<Self>) -> Div {
        let page = div().flex_1().min_h_0().flex().flex_col();
        let page = page.child(self.way(open, cx));
        let slow = self.diff.slow && open.lines.is_none();
        page.when(slow, |d| {
            let p = cx.palette();
            let text = div().px(px(16.)).pt(px(12.)).t13().text_color(p.text_2);
            d.child(text.child(waiting("Reading the diff")))
        })
        .when_some(self.lines(), |d, diff| {
            let diff = AnyView::from(diff.clone());
            let diff = diff.cached(StyleRefinement::default().size_full());
            d.child(div().flex_1().min_h_0().m(px(2.)).child(diff))
        })
    }
}

impl Render for Changes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = match &self.open {
            Some(open) => self.file(open, cx),
            None => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.head(cx))
                .child(self.list(window, cx)),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context(context::CHANGES)
            .on_action(cx.listener(|s, _: &keys::Up, window, cx| s.go(Move::Up, window, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, window, cx| s.go(Move::Down, window, cx)))
            .on_action(
                cx.listener(|s, _: &keys::PageUp, window, cx| s.go(Move::PageUp, window, cx)),
            )
            .on_action(
                cx.listener(|s, _: &keys::PageDown, window, cx| s.go(Move::PageDown, window, cx)),
            )
            .on_action(cx.listener(|s, _: &keys::First, window, cx| s.go(Move::First, window, cx)))
            .on_action(cx.listener(|s, _: &keys::Last, window, cx| s.go(Move::Last, window, cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, window, cx| {
                if s.open.is_none() {
                    s.pick(s.cursor, window, cx);
                }
            }))
            .on_action(cx.listener(|s, _: &keys::Left, window, cx| s.step(false, window, cx)))
            .on_action(cx.listener(|s, _: &keys::Right, window, cx| s.step(true, window, cx)))
            .on_action(cx.listener(|s, aside: &keys::Aside, _, cx| s.aside(aside.0, cx)))
            .on_action(cx.listener(|s, _: &keys::ReadAgain, _, cx| s.read_again(cx)))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::back))
            .child(page)
    }
}

#[cfg(test)]
mod tests;
