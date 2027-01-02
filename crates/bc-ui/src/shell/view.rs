//! Where the window was left, for the next one: after a reload, and after the computer was off.

use super::*;
use crate::panel::TABS;
use crate::system;
use crate::theme::{self, Fonts, Messages, Scheme, Width};
use gpui::{Bounds, WindowBounds, point, size};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What Ctrl+Tab and Ctrl+Shift+Tab move to.
#[derive(Serialize, Deserialize, Clone, Copy, Default, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum TabSwitch {
    Attention,
    Ready,
    #[default]
    #[serde(other)]
    Next,
}

impl TabSwitch {
    pub const ALL: [Self; 3] = [Self::Next, Self::Attention, Self::Ready];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Next => "Next",
            Self::Attention => "Needs attention",
            Self::Ready => "Ready for action",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Next => "Move to the next or previous tab or visible thread.",
            Self::Attention => {
                "Cycle across all projects through approvals, questions, failures and unread turns. Falls back to the next thread."
            }
            Self::Ready => {
                "Cycle across all projects through every open thread not currently working, urgent ones first. Falls back to the next thread."
            }
        }
    }

    pub const fn key_label(self, forward: bool) -> &'static str {
        match (self, forward) {
            (Self::Next, true) => "Next tab or visible thread",
            (Self::Next, false) => "Previous tab or visible thread",
            (Self::Attention, true) => "Next thread needing attention",
            (Self::Attention, false) => "Previous thread needing attention",
            (Self::Ready, true) => "Next thread ready for action",
            (Self::Ready, false) => "Previous thread ready for action",
        }
    }
}

/// Where a thread stands that the agent of another one opened.
#[derive(Serialize, Deserialize, Clone, Copy, Default, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Opened {
    Hidden,
    #[default]
    #[serde(other)]
    Nested,
}

impl Opened {
    pub const ALL: [Self; 2] = [Self::Nested, Self::Hidden];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Nested => "Under their thread",
            Self::Hidden => "Only in Subagents",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Nested => "Each one is in the sidebar, below the thread whose agent opened it.",
            Self::Hidden => {
                "They are in the Subagents of the thread that opened them. The filter finds them, and one that needs you comes back to the sidebar."
            }
        }
    }
}

#[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq, Clone)]
#[serde(default)]
pub(super) struct Layout {
    pub grouped: bool,
    pub tabs: bool,
    pub width: Width,
    pub agent_view: crate::pane::AgentView,
    pub messages: Messages,
    pub fonts: Fonts,
    pub tab_switch: TabSwitch,
    pub opened: Opened,
    pub folded: BTreeSet<ProjectId>,
    /// The threads that show what their agents opened. Any other one keeps it folded.
    pub unfolded_families: BTreeSet<ThreadId>,
    pub last: BTreeMap<ProjectId, ThreadId>,
    /// In the order the person gave them. Without one they sort themselves.
    pub projects: Vec<ProjectId>,
    pub threads: BTreeMap<ProjectId, Vec<ThreadId>>,
}

/// Dragging a border changes it with every frame.
const PAUSE: Duration = Duration::from_millis(200);
/// In a smaller one nobody finds anything.
const LEAST: Pair = (640., 400.);

type Pair = (f32, f32);

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct View {
    thread: Option<ThreadId>,
    /// A new thread in it.
    project: Option<ProjectId>,
    no_sidebar: bool,
    layout: Arc<Layout>,
    theme: Scheme,
    /// The name of a tab.
    panel: Option<String>,
    panel_width: Option<f32>,
    size: Option<Pair>,
    /// Only a Mac says where a window is.
    place: Option<Pair>,
    /// `size` is for after that.
    fills: Fills,
}

#[derive(Serialize, Deserialize, Clone, Copy, Default, Debug, PartialEq)]
enum Fills {
    #[default]
    Nothing,
    Desktop,
    Screen,
}

impl View {
    /// Whatever cannot be read is as if it was the first time.
    pub fn read(path: &Path) -> Self {
        let text = fs::read(path).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            system::own_folder(parent)?;
        }
        // Another window can read it at any moment.
        let next = path.with_extension(std::process::id().to_string());
        fs::write(&next, serde_json::to_vec(self)?)?;
        fs::rename(next, path)
    }

    /// `None` for whatever the desktop chooses.
    pub fn bounds(&self, cx: &App) -> Option<WindowBounds> {
        let Some((width, height)) = self.size else {
            return system::first_bounds(cx);
        };
        if !(width >= LEAST.0 && height >= LEAST.1) {
            return None;
        }
        let size = size(px(width), px(height));
        let screen = cx.primary_display().map(|screen| screen.bounds());
        let place = self.place.map(|(x, y)| point(px(x), px(y)));
        let place = place.filter(|place| screen.is_some_and(|screen| screen.contains(place)));
        let bounds = match place {
            Some(place) => Bounds::new(place, size),
            None => Bounds::centered(None, size, cx),
        };
        Some(match self.fills {
            Fills::Nothing => WindowBounds::Windowed(bounds),
            Fills::Desktop => WindowBounds::Maximized(bounds),
            Fills::Screen => WindowBounds::Fullscreen(bounds),
        })
    }
}

/// What it was when it was last written, and where.
pub(super) struct Saved {
    path: PathBuf,
    view: View,
    writing: Option<Task<()>>,
}

impl Shell {
    #[cfg(unix)]
    pub(super) fn restore_layout(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(theme) = self.paused.take() {
            theme.select(window, cx);
        }
        let layout = self.threads.read(cx).layout.clone();
        cx.set_global(layout.width);
        cx.set_global(layout.messages);
        theme::set_fonts(&mut layout.fonts.clone(), cx);
        window.refresh();
    }

    /// Shows what the window before it did, as soon as the daemon has said what there is, and keeps that up to date.
    pub fn go_on(
        &mut self,
        mut view: View,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        view.theme.select(window, cx);
        self.hidden = view.no_sidebar;
        self.pane
            .update(cx, |pane, _| pane.default_view = view.layout.agent_view);
        cx.set_global(view.layout.width);
        cx.set_global(view.layout.messages);
        theme::set_fonts(&mut Arc::make_mut(&mut view.layout).fonts, cx);
        self.threads
            .update(cx, |list, _| list.layout = view.layout.clone());
        if let Some(width) = view.panel_width.filter(|width| width.is_finite()) {
            self.panel.width = px(width);
        }
        let about = |name: &String| TABS.iter().find(|about| about.name == name);
        let tab = view.panel.as_ref().and_then(about).map(|about| about.tab);
        self.show_tab(tab, window, cx);
        self.first = view.thread.map(Showing::Thread);
        self.first = self.first.or(view.project.map(Showing::New));
        self.saved = Some(Saved {
            path,
            view,
            writing: None,
        });
        self.sync(window, cx);
    }

    /// The size and the place with which another window lies where this one does.
    #[cfg(target_os = "linux")]
    fn lies(&self, window: &Window) -> (Option<Pair>, Option<Pair>) {
        let size = window.window_bounds().get_bounds().size;
        (Some((size.width.into(), size.height.into())), None)
    }

    #[cfg(windows)]
    fn lies(&self, window: &Window) -> (Option<Pair>, Option<Pair>) {
        let gpui::Bounds { origin, size } = window.window_bounds().get_bounds();
        let size = (size.width.into(), size.height.into());
        (Some(size), Some((origin.x.into(), origin.y.into())))
    }

    /// A Mac says how large a window is with its title bar, and wants to hear it without. While the window fills the
    /// screen it has none, and what it was before that still holds.
    #[cfg(target_os = "macos")]
    fn lies(&self, window: &Window) -> (Option<Pair>, Option<Pair>) {
        let WindowBounds::Windowed(bounds) = window.window_bounds() else {
            let before = self.saved.as_ref().map(|saved| &saved.view);
            return before.map_or((None, None), |view| (view.size, view.place));
        };
        let (size, place) = (window.viewport_size(), bounds.origin);
        let size = (size.width.into(), size.height.into());
        (Some(size), Some((place.x.into(), place.y.into())))
    }

    fn view(&self, window: &Window, cx: &App) -> View {
        let showing = self.pane.read(cx).showing();
        let tab = self
            .panel
            .tab()
            .or(self.panel.back)
            .filter(|tab| Some(*tab) != self.panel.guest);
        let about = TABS.iter().find(|about| Some(about.tab) == tab);
        let bounds = window.window_bounds();
        let (size, place) = self.lies(window);
        View {
            thread: match showing {
                Some(Showing::Thread(id)) => Some(id),
                _ => None,
            },
            project: match showing {
                Some(Showing::New(id)) => Some(id),
                _ => None,
            },
            no_sidebar: self.hidden,
            layout: self.threads.read(cx).layout.clone(),
            theme: cx.palette().scheme,
            panel: about.map(|about| about.name.to_owned()),
            panel_width: Some(self.panel.width.into()),
            size,
            place,
            fills: match bounds {
                WindowBounds::Windowed(_) => Fills::Nothing,
                WindowBounds::Maximized(_) => Fills::Desktop,
                WindowBounds::Fullscreen(_) => Fills::Screen,
            },
        }
    }

    /// With every frame: it costs nothing while nothing changes, and no way to change something is forgotten.
    pub(super) fn save_view(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.begun || self.saved.as_ref().is_none_or(|s| s.writing.is_some()) {
            return;
        }
        let view = self.view(window, cx);
        let Some(saved) = self.saved.as_mut().filter(|saved| saved.view != view) else {
            return;
        };
        saved.view = view.clone();
        let path = saved.path.clone();
        saved.writing = Some(cx.spawn(async move |this, cx| {
            let write = cx.background_spawn(async move { view.write(&path) });
            if let Err(error) = write.await {
                eprintln!("battlecruiser: cannot save what the window shows: {error}");
            }
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(saved) = &mut this.saved {
                    saved.writing = None;
                }
                // For what changed since then.
                cx.notify();
            });
        }));
    }

    /// Before another window reads it.
    pub(super) fn save_view_now(&mut self, window: &Window, cx: &App) {
        let view = self.view(window, cx);
        if self.begun
            && let Some(saved) = &mut self.saved
        {
            saved.writing = None;
            if let Err(error) = view.write(&saved.path) {
                eprintln!("battlecruiser: cannot save what the window shows: {error}");
            }
            saved.view = view;
        }
    }
}

#[cfg(test)]
#[test]
fn writing_a_remote_view_creates_its_directory() -> io::Result<()> {
    let home = tempfile::tempdir()?;
    let path = home.path().join("remotes/desk.view");
    let view = View {
        no_sidebar: true,
        ..View::default()
    };
    view.write(&path)?;
    assert_eq!(View::read(&path), view);
    assert!(!home.path().join("view").exists());
    Ok(())
}
