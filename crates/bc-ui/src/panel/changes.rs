//! What has changed in the folder of the thread: every file, and the diff of one at a time.

pub(crate) mod diff;
mod view;

use super::*;
use crate::keys;
use crate::store::{CallFailed, ConversationEvent, Link, StoreEvent};
use crate::widgets::Move;
use bc_proto::{Call, ChangedFile, FilePath, Part, Reply, ThreadId, Worktree};
use diff::{Diff, Lines};
use gpui::{ClipboardItem, ScrollStrategy, Task, UniformListScrollHandle, point, px};
use std::time::Duration;
use view::ROW;

pub const ABOUT: About = About {
    feature: None,
    tab: Tab::Changes,
    name: "Changes",
    icon: "bc/changes.svg",
    key: "Ctrl+Shift+D",
    says: |_, _| Says::Quiet,
    make: make::<Changes>,
};

/// How long an answer may take before a word says so, and how long a thread has to be in sight before git is asked.
const SHORT: Duration = Duration::from_millis(150);

pub struct Changes {
    id: ThreadId,
    thread: Entity<Conversation>,
    store: Entity<Store>,
    focus: FocusHandle,
    listening: Vec<Subscription>,
    /// As the thread last had it.
    worktree: Option<Worktree>,
    found: Option<Found>,
    /// Why there is nothing newer.
    failed: Option<String>,
    /// The file that Enter opens. While one is open: its place in the list, or the one that it would have.
    cursor: usize,
    scroll: UniformListScrollHandle,
    open: Option<Open>,
    /// Until git is asked.
    wait: Option<Task<()>>,
    list: Asked,
    diff: Asked,
    removing: bool,
    /// Why the worktree is still there, or what is left of it.
    refused: Option<String>,
}

enum Found {
    NoRepository,
    Some(bc_proto::Changes),
}

/// The file whose diff shows.
struct Open {
    /// As the list last had it.
    file: ChangedFile,
    /// The list does not have it any more.
    gone: bool,
    lines: Option<(Part, Entity<Diff>)>,
    /// Nothing but the ends of lines has changed.
    ends: bool,
    /// Why there are no newer lines.
    failed: Option<String>,
}

#[derive(Clone, Copy)]
enum What {
    List,
    Diff,
}

/// One question to the daemon at a time. What is asked meanwhile is asked after the answer, once.
#[derive(Default)]
struct Asked {
    task: Option<Task<()>>,
    again: bool,
    /// It takes long enough for a word.
    slow: bool,
}

impl Found {
    fn files(&self) -> &[ChangedFile] {
        match self {
            Self::Some(changes) => &changes.files,
            Self::NoRepository => &[],
        }
    }
}

/// The files are in this order.
fn place(files: &[ChangedFile], path: &FilePath) -> usize {
    files.partition_point(|file| file.path.as_bytes() < path.as_bytes())
}

impl View for Changes {
    fn new(
        thread: Entity<Conversation>,
        store: Entity<Store>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id: thread.read(cx).thread(),
            thread,
            store,
            focus: cx.focus_handle(),
            listening: vec![],
            worktree: None,
            found: None,
            failed: None,
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            open: None,
            wait: None,
            list: Asked::default(),
            diff: Asked::default(),
            removing: false,
            refused: None,
        }
    }

    fn shown(&mut self, shown: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.listening.clear();
        self.wait = None;
        self.list = Asked::default();
        self.diff = Asked::default();
        if !shown {
            // It was read, and what was in the way can be gone when the tab comes back.
            self.refused = None;
            if let Some(diff) = self.lines() {
                diff.update(cx, |diff, _| diff.let_go());
            }
            return;
        }
        let ended = cx.subscribe(&self.thread, |this, _, event, cx| {
            if let ConversationEvent::Changed(change) = event
                && change.turns.iter().any(|turn| turn.end.is_some())
            {
                this.read_again(cx);
            }
        });
        let changed = cx.subscribe(&self.store, |this, store, event, cx| match event {
            StoreEvent::Link if *store.read(cx).link() == Link::Online => this.read(cx),
            StoreEvent::Threads => this.look_at_worktree(cx),
            _ => {}
        });
        self.listening = vec![ended, changed];
        self.wait = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SHORT).await;
            let _ = this.update(cx, |this, cx| this.read(cx));
        }));
        self.look_at_worktree(cx);
    }

    fn opened(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.read(cx);
    }

    fn copy_selected(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let text = self.lines().and_then(|diff| diff.read(cx).selection());
        let there = text.is_some();
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        there
    }
}

impl Focusable for Changes {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Changes {
    fn look_at_worktree(&mut self, cx: &mut Context<Self>) {
        let thread = self.store.read(cx).thread(self.id);
        let worktree = thread.and_then(|thread| thread.worktree.clone());
        if self.worktree == worktree {
            return;
        }
        let removed = |worktree: &Option<Worktree>| worktree.as_ref().map(|w| w.removed);
        let other = removed(&self.worktree) != removed(&worktree);
        self.worktree = worktree;
        if other && self.wait.is_none() {
            self.ask(What::List, cx);
        }
        cx.notify();
    }

    /// All of it again. What is in sight stays until the answer is there.
    fn read(&mut self, cx: &mut Context<Self>) {
        self.wait = None;
        self.ask(What::List, cx);
    }

    /// Something may have changed, so why the worktree had to stay is old.
    fn read_again(&mut self, cx: &mut Context<Self>) {
        if self.refused.take().is_some() {
            cx.notify();
        }
        self.read(cx);
    }

    fn asked(&mut self, what: What) -> &mut Asked {
        match what {
            What::List => &mut self.list,
            What::Diff => &mut self.diff,
        }
    }

    fn ask(&mut self, what: What, cx: &mut Context<Self>) {
        if self.asked(what).task.is_some() {
            self.asked(what).again = true;
            return;
        }
        let thread = self.id;
        let of = self.open.as_ref().map(|open| open.file.path.clone());
        let call = match (what, &self.open) {
            (What::List, _) => Call::Changes { thread },
            (What::Diff, None) => return,
            (What::Diff, Some(Open { file, .. })) => {
                let (path, from) = (file.path.clone(), file.from.clone());
                Call::Diff { thread, path, from }
            }
        };
        let answer = self.store.update(cx, |store, _| store.call(call));
        let slow = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SHORT).await;
            let _ = this.update(cx, |this, cx| {
                this.asked(what).slow = true;
                cx.notify();
            });
        });
        self.asked(what).task = Some(cx.spawn(async move |this, cx| {
            let mut answer = answer.await;
            let mut lines = None;
            if let Ok(Reply::Diff { text, .. }) = &mut answer {
                let text = std::mem::take(text);
                let language = of
                    .as_ref()
                    .map(|path| crate::code::Language::file(&path.to_string()))
                    .unwrap_or_default();
                let read = async move { Lines::read(text, language) };
                lines = Some(cx.background_spawn(read).await);
            }
            drop(slow);
            let _ = this.update(cx, |this, cx| {
                let before = std::mem::take(this.asked(what));
                if before.slow {
                    cx.notify();
                }
                let open = this.open.as_ref().map(|open| &open.file.path);
                match (answer, lines) {
                    // Somebody has gone on to another file.
                    _ if matches!(what, What::Diff) && of.as_ref() != open => {}
                    (Ok(Reply::Changes(changes)), _) => {
                        this.found(changes.map_or(Found::NoRepository, Found::Some), cx)
                    }
                    (Ok(Reply::Diff { part, .. }), Some(lines)) => this.has(part, lines, cx),
                    (Ok(_), _) => {}
                    (Err(error), _) => this.failed(what, &error, cx),
                }
                if before.again {
                    this.ask(what, cx);
                }
            });
        }));
    }

    fn failed(&mut self, what: What, error: &CallFailed, cx: &mut Context<Self>) {
        // Without a connection the window says so, and with the next one all is read again.
        let refused = matches!(error, CallFailed::Refused(_));
        match (what, &mut self.open) {
            (What::List, _) if refused || self.found.is_none() => {
                self.failed = Some(error.to_string());
                self.ask(What::Diff, cx);
                cx.notify();
            }
            (What::Diff, Some(open)) if refused || open.lines.is_none() => {
                open.failed = Some(error.to_string());
                cx.notify();
            }
            _ => {}
        }
    }

    fn found(&mut self, found: Found, cx: &mut Context<Self>) {
        let files = found.files();
        // Where a file of the old list is in the new one, or would be.
        let now = |row: usize| Some(place(files, &self.files().get(row)?.path));
        let cursor = now(self.cursor).unwrap_or(self.cursor);
        let handle = self.scroll.0.borrow().base_handle.clone();
        let offset = handle.offset();
        let height = handle.bounds().size.height;
        let top = (-offset.y / px(ROW)).max(0.) as usize;
        let seen = (top..=top + (height / px(ROW)) as usize).contains(&self.cursor);
        if top > 0
            && let Some(now) = now(top)
        {
            let by = px((top as f32 - now as f32) * ROW);
            handle.set_offset(point(offset.x, (offset.y + by).min(px(0.))));
        }
        if let Some(open) = &mut self.open {
            self.cursor = place(files, &open.file.path);
            let file = files.get(self.cursor);
            let file = file.filter(|file| file.path == open.file.path);
            open.gone = file.is_none();
            open.file = file.unwrap_or(&open.file).clone();
        } else {
            self.cursor = cursor.min(files.len().saturating_sub(1));
            if seen {
                self.reveal();
            }
        }
        self.found = Some(found);
        self.failed = None;
        if self.open.as_ref().is_some_and(|open| !open.gone) {
            self.ask(What::Diff, cx);
        }
        cx.notify();
    }

    fn has(&mut self, part: Part, lines: Lines, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else {
            return;
        };
        if open.failed.take().is_some() {
            cx.notify();
        }
        open.ends = part.bytes == part.total && lines.only_ends;
        match &mut open.lines {
            Some((known, diff)) => {
                // Of a diff that is cut there can be more, and here the same.
                if *known != part {
                    *known = part;
                    cx.notify();
                }
                if diff.read(cx).source() == lines.source() {
                    return;
                }
                diff.update(cx, |diff, cx| diff.replace(lines, cx));
            }
            none => *none = Some((part, cx.new(|_| Diff::new(lines)))),
        }
        cx.notify();
    }

    fn files(&self) -> &[ChangedFile] {
        self.found.as_ref().map_or(&[], Found::files)
    }

    /// What there is to see of the open file.
    fn lines(&self) -> Option<&Entity<Diff>> {
        let open = self.open.as_ref().filter(|open| !open.gone)?;
        let (part, diff) = open.lines.as_ref()?;
        (part.total > 0).then_some(diff)
    }

    fn aside(&self, right: bool, cx: &mut Context<Self>) {
        if let Some(diff) = self.lines() {
            diff.update(cx, |diff, cx| diff.aside(right, cx));
        }
    }

    fn go(&mut self, to: Move, window: &mut Window, cx: &mut Context<Self>) {
        // A button can have it, and then nothing shows where the cursor is.
        self.focus.focus(window, cx);
        if self.open.is_some() {
            if let Some(diff) = self.lines() {
                diff.update(cx, |diff, cx| diff.go(to, cx));
            }
            return;
        }
        self.cursor = to.go(self.cursor, self.files().len(), ROW, &self.scroll);
        cx.notify();
    }

    fn reveal(&self) {
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
    }

    /// Shows the diff of the file in this row.
    fn pick(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.files().get(row).cloned() else {
            return;
        };
        self.cursor = row;
        self.open = Some(Open {
            file,
            gone: false,
            lines: None,
            ends: false,
            failed: None,
        });
        self.ask(What::Diff, cx);
        self.keep_focus(window, cx);
        cx.notify();
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        let row = match forward {
            // Another file has the place of one that is gone.
            true => self.cursor.checked_add(usize::from(!open.gone)),
            false => self.cursor.checked_sub(1),
        };
        if let Some(row) = row {
            self.pick(row, window, cx);
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        self.cursor = self.cursor.min(self.files().len().saturating_sub(1));
        self.reveal();
        self.keep_focus(window, cx);
        cx.notify();
    }

    /// The button that has it can be gone with the next frame.
    fn keep_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    fn back(&mut self, _: &keys::Back, window: &mut Window, cx: &mut Context<Self>) {
        let selected = |diff: &mut Diff, cx: &mut Context<Diff>| diff.deselect(cx);
        if let Some(diff) = self.lines().cloned()
            && diff.update(cx, selected)
        {
            return;
        }
        match self.open {
            Some(_) => self.close(window, cx),
            None => cx.propagate(),
        }
    }

    /// What is selected, or else the whole diff. In the list the path of the file.
    fn copy(&mut self, _: &keys::CopyRow, _: &mut Window, cx: &mut Context<Self>) {
        let text = match &self.open {
            None => (self.files().get(self.cursor)).map(|file| file.path.to_string()),
            Some(_) => self.lines().map(|diff| {
                let diff = diff.read(cx);
                diff.selection().unwrap_or_else(|| diff.source().into())
            }),
        };
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.removing, true) {
            return;
        }
        self.refused = None;
        self.keep_focus(window, cx);
        cx.notify();
        let call = Call::RemoveWorktree { thread: self.id };
        let answer = self.store.update(cx, |store, _| store.call(call));
        let (thread, store) = (self.id, self.store.clone());
        cx.spawn(async move |this, cx| {
            let why = answer.await.err().map(|error| error.to_string());
            cx.update(|cx| {
                let seen = this.update(cx, |this, cx| {
                    this.removing = false;
                    this.refused.clone_from(&why);
                    cx.notify();
                    !this.listening.is_empty()
                });
                // The person can be in another thread by now.
                let why = why.filter(|_| !seen.unwrap_or_default());
                let why = why.map(|why| format!("Remove worktree: {why}"));
                store.update(cx, |_, cx| cx.emit(StoreEvent::Removal(thread, why)));
            });
        })
        .detach();
    }
}

#[cfg(test)]
impl Changes {
    pub(crate) fn says(&self) -> String {
        self.sentence()
    }

    pub(crate) fn worktree(&self) -> Option<&Worktree> {
        self.worktree.as_ref()
    }

    pub(crate) fn refused(&self) -> Option<&str> {
        self.refused.as_deref()
    }

    /// The file that Enter opens.
    pub(crate) fn chosen(&self) -> Option<String> {
        Some(self.files().get(self.cursor)?.path.to_string())
    }

    /// The first row in sight, and how much of it is above.
    pub(crate) fn top(&self) -> (Option<String>, gpui::Pixels) {
        let y = -self.scroll.0.borrow().base_handle.offset().y;
        let row = (y / px(ROW)) as usize;
        let file = self.files().get(row).map(|file| file.path.to_string());
        (file, y - px(row as f32 * ROW))
    }

    /// The path of the file whose diff shows, and what stands above that.
    pub(crate) fn open(&self) -> Option<(String, String)> {
        let open = self.open.as_ref()?;
        Some((open.file.path.to_string(), view::notes(open)))
    }

    pub(crate) fn diff(&self) -> Option<Entity<Diff>> {
        self.lines().cloned()
    }
}
