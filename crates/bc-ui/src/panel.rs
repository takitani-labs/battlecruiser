//! What can stand beside the conversation of the open thread. A tab has a variant of `Tab`, and a file of its own with its
//! view and its `About`, which is a line in `TABS`. Where the panel stands and what has the focus is up to the shell.

use crate::shell::Keyboard;
use crate::store::{Conversation, Store};
use bc_proto::Feature;
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, FocusHandle, Focusable, Pixels, Render,
    SharedString, StyleRefinement, Styled as _, Subscription, Window,
};

pub mod changes;
mod listed;
pub mod pictures;
pub mod prompts;
pub mod reader;
pub mod subagents;
pub mod terminal;
#[cfg(test)]
pub(crate) mod tests;
pub mod worktrees;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    Subagents,
    Background,
    Worktrees,
    Terminal,
    Changes,
    File,
    Pictures,
    Prompts,
    #[cfg(test)]
    Sample,
    #[cfg(test)]
    Console,
}

pub struct About {
    pub tab: Tab,
    pub feature: Option<Feature>,
    pub name: &'static str,
    pub icon: &'static str,
    /// Ctrl+Shift and a letter, which reach the window from a terminal too.
    pub key: &'static str,
    /// The window asks after every change of the conversation or the store.
    pub says: fn(&Conversation, &Store) -> Says,
    /// `make::<Its view>`.
    pub make: Make,
}

/// What the buttons of a tab show for the open thread.
#[derive(Clone, Default, PartialEq, Debug)]
pub enum Says {
    /// Nothing is worth a look, so the header has no button for the tab.
    #[default]
    Nothing,
    /// The icon is enough.
    Quiet,
    /// This stands beside the icon, such as a count.
    Text(SharedString),
}

impl Says {
    pub fn text(self) -> Option<SharedString> {
        match self {
            Self::Text(text) => Some(text),
            Self::Nothing | Self::Quiet => None,
        }
    }
}

pub type Make = fn(Entity<Conversation>, Entity<Store>, &mut Window, &mut App) -> Box<dyn Made>;

/// From left to right.
pub const TABS: &[About] = &[
    subagents::ABOUT,
    subagents::BACKGROUND,
    worktrees::ABOUT,
    terminal::ABOUT,
    changes::ABOUT,
    reader::ABOUT,
    pictures::ABOUT,
    prompts::ABOUT,
    #[cfg(test)]
    tests::SAMPLE,
    #[cfg(test)]
    tests::CONSOLE,
];

/// What a tab shows of one thread. It lives until another thread is opened, and is drawn only when it notifies.
/// Whatever `render` reads, such as the conversation, makes the window draw a frame each time it changes. So the view
/// keeps what it shows, and brings it up to date where it listens.
///
/// `focus_handle` is where the keyboard goes when the panel gets it. The view handles `keys::Back` while it has a step to
/// go back, and lets it propagate otherwise.
pub trait View: Render + Focusable {
    /// A text field notifies whenever it is drawn, and a cached view that is drawn draws all that is in it, cached or
    /// not. So a view with a field is not cached itself, but caches its parts.
    const CACHED: bool = true;

    /// Nothing is asked or listened to before `shown`.
    fn new(
        thread: Entity<Conversation>,
        store: Entity<Store>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self;

    /// It came into sight, or it goes out of it. Then it lets go of its subscriptions, its timers and whatever the
    /// daemon keeps open for it.
    fn shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>);

    /// Somebody went to it with its key or a button, just before it gets the focus. A tab that only comes along with
    /// another thread, or comes back with the room for it, does not hear this.
    fn opened(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    /// Whether anything is selected in it.
    fn copy_selected(&mut self, _: &mut Window, _: &mut Context<Self>) -> bool {
        false
    }

    /// Somebody who is in it wants to find something.
    fn find(&mut self, _: &mut Window, _: &mut Context<Self>) {}
}

pub fn make<V: View>(
    thread: Entity<Conversation>,
    store: Entity<Store>,
    window: &mut Window,
    cx: &mut App,
) -> Box<dyn Made> {
    Box::new(cx.new(|cx| V::new(thread, store, window, cx)))
}

/// The view of some tab.
pub trait Made {
    fn view(&self) -> AnyView;
    fn focus_handle(&self, cx: &App) -> FocusHandle;
    fn shown(&self, shown: bool, window: &mut Window, cx: &mut App);
    fn opened(&self, window: &mut Window, cx: &mut App);
    fn copy_selected(&self, window: &mut Window, cx: &mut App) -> bool;
    fn find(&self, window: &mut Window, cx: &mut App);
}

impl<V: View> Made for Entity<V> {
    fn view(&self) -> AnyView {
        let view = AnyView::from(self.clone());
        match V::CACHED {
            true => view.cached(StyleRefinement::default().size_full()),
            false => view,
        }
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.read(cx).focus_handle(cx)
    }
    fn shown(&self, shown: bool, window: &mut Window, cx: &mut App) {
        self.update(cx, |view, cx| view.shown(shown, window, cx));
    }
    fn opened(&self, window: &mut Window, cx: &mut App) {
        self.update(cx, |view, cx| view.opened(window, cx));
    }
    fn copy_selected(&self, window: &mut Window, cx: &mut App) -> bool {
        self.update(cx, |view, cx| view.copy_selected(window, cx))
    }
    fn find(&self, window: &mut Window, cx: &mut App) {
        self.update(cx, |view, cx| view.find(window, cx));
    }
}

pub struct Panel {
    store: Entity<Store>,
    thread: Option<Entity<Conversation>>,
    pub listening: Option<Subscription>,
    /// Of every tab that is not turned off.
    said: Vec<(Tab, Says)>,
    /// It stays the chosen one while no thread is open.
    tab: Option<Tab>,
    /// Those of this thread that were in sight.
    views: Vec<(Tab, Box<dyn Made>)>,
    /// As wide as the person wants it. A small window can have less room.
    pub width: Pixels,
    /// What had the focus before. `None` for the composer.
    pub from: Option<Keyboard>,
    /// Whether it had room beside the conversation when that was last looked at.
    pub room: bool,
    /// It made way for somebody who uses the conversation, and comes back with the room beside it.
    pub back: Option<Tab>,
    /// Opened from the conversation while its list is off.
    pub guest: Option<Tab>,
}

impl Panel {
    pub fn new(store: Entity<Store>, width: Pixels) -> Self {
        Self {
            store,
            thread: None,
            listening: None,
            said: Vec::new(),
            tab: None,
            views: Vec::new(),
            width,
            from: None,
            room: false,
            back: None,
            guest: None,
        }
    }

    pub fn thread(&self) -> Option<&Entity<Conversation>> {
        self.thread.as_ref()
    }

    pub fn tab(&self) -> Option<Tab> {
        self.tab
    }

    pub fn about(&self) -> Option<&'static About> {
        TABS.iter().find(|about| Some(about.tab) == self.tab)
    }

    /// What is in sight.
    pub fn made(&self) -> Option<&dyn Made> {
        self.made_for(self.tab?)
    }

    /// Also out of sight.
    pub fn made_for(&self, tab: Tab) -> Option<&dyn Made> {
        let (_, made) = self.views.iter().find(|(of, _)| *of == tab)?;
        Some(&**made)
    }

    /// Every tab that is not turned off, with what it says.
    pub fn tabs(&self) -> impl Iterator<Item = (&'static About, Says)> {
        self.row()
            .filter(|(about, _)| Some(about.tab) != self.guest)
    }

    pub fn row(&self) -> impl Iterator<Item = (&'static About, Says)> {
        TABS.iter().filter_map(|about| {
            if Some(about.tab) == self.guest {
                return Some((about, Says::Quiet));
            }
            let (_, says) = self.said.iter().find(|(tab, _)| *tab == about.tab)?;
            Some((about, says.clone()))
        })
    }

    pub fn on(&self, tab: Tab) -> bool {
        self.said.iter().any(|(on, _)| *on == tab)
    }

    pub fn has(&self, tab: Tab) -> bool {
        self.on(tab) || self.guest == Some(tab)
    }

    /// Drops what it kept of the tabs that are turned off.
    pub fn forget_off(&mut self) {
        self.back = self.back.filter(|tab| self.has(*tab));
        let mut views = std::mem::take(&mut self.views);
        views.retain(|(tab, _)| self.has(*tab));
        self.views = views;
    }

    /// Whether a tab says something else than before.
    pub fn refresh(&mut self, cx: &App) -> bool {
        let store = self.store.read(cx);
        let thread = self.thread.as_ref().map(|thread| thread.read(cx));
        let remote = thread
            .and_then(|t| store.thread(t.thread()))
            .is_some_and(|t| t.config.teleport.is_some());
        let on = TABS
            .iter()
            .filter(|tab| {
                !remote
                    || !matches!(
                        tab.tab,
                        Tab::Terminal | Tab::Changes | Tab::Worktrees | Tab::File
                    )
            })
            .filter(|tab| tab.feature.is_none_or(|f| store.has(f)));
        let says = |tab: &About| thread.map_or(Says::Nothing, |t| (tab.says)(t, store));
        let said: Vec<_> = on.map(|tab| (tab.tab, says(tab))).collect();
        let changed = self.said != said;
        self.said = said;
        self.guest = self.guest.filter(|tab| !self.on(*tab));
        changed
    }

    pub fn show(
        &mut self,
        tab: Option<Tab>,
        thread: Option<Entity<Conversation>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut tab = tab;
        if let Some(guest) = self.guest {
            if self.thread != thread {
                tab = tab.filter(|t| *t != guest);
                self.back = self.back.filter(|t| *t != guest);
            }
            if tab.or(self.back) != Some(guest) {
                self.guest = None;
            }
        }
        if self.tab == tab && self.thread == thread {
            return;
        }
        if let Some(made) = self.made() {
            made.shown(false, window, cx);
        }
        self.forget_off();
        if self.thread != thread {
            self.views.clear();
            self.thread = thread;
        }
        self.tab = tab;
        let (Some(tab), Some(thread)) = (tab, &self.thread) else {
            return;
        };
        if self.made().is_none()
            && let Some(about) = self.about()
        {
            let made = (about.make)(thread.clone(), self.store.clone(), window, cx);
            self.views.push((tab, made));
        }
        if let Some(made) = self.made() {
            made.shown(true, window, cx);
        }
    }
}
