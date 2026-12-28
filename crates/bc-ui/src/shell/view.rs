//! Where the window was left, for the next one: after a reload, and after the computer was off.

use super::*;
use crate::panel::TABS;
use gpui::{Bounds, WindowBounds, size};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Dragging a border changes it with every frame.
const PAUSE: Duration = Duration::from_millis(200);
/// In a smaller one nobody finds anything.
const LEAST: (f32, f32) = (640., 400.);

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct View {
    thread: Option<ThreadId>,
    /// A new thread in it.
    project: Option<ProjectId>,
    no_sidebar: bool,
    /// The name of a tab.
    panel: Option<String>,
    panel_width: Option<f32>,
    size: Option<(f32, f32)>,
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
        // Another window can read it at any moment.
        let next = path.with_extension(std::process::id().to_string());
        fs::write(&next, serde_json::to_vec(self)?)?;
        fs::rename(next, path)
    }

    /// `None` for whatever the desktop chooses.
    pub fn bounds(&self, cx: &App) -> Option<WindowBounds> {
        let (width, height) = self.size?;
        if !(width >= LEAST.0 && height >= LEAST.1) {
            return None;
        }
        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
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
    /// Shows what the window before it did, as soon as the daemon has said what there is, and keeps that up to date.
    pub fn go_on(
        &mut self,
        view: View,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hidden = view.no_sidebar;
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

    fn view(&self, window: &Window, cx: &App) -> View {
        let showing = self.pane.read(cx).showing();
        let tab = self
            .panel
            .tab()
            .or(self.panel.back)
            .filter(|tab| Some(*tab) != self.panel.guest);
        let about = TABS.iter().find(|about| Some(about.tab) == tab);
        let bounds = window.window_bounds();
        let size = bounds.get_bounds().size;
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
            panel: about.map(|about| about.name.to_owned()),
            panel_width: Some(self.panel.width.into()),
            size: Some((size.width.into(), size.height.into())),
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
