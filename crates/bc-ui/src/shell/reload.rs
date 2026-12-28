//! Another window takes the place of this one, from the build that lies there now. Its daemon takes over from the one that
//! runs, with all agents and shells. This window stays until the other one shows the same, so a build that does not work
//! costs nobody theirs.

use super::*;
use crate::builds::Builds;
use crate::store::{Link, StoreEvent};
use crate::widgets::button;
use gpui::StatefulInteractiveElement as _;
use gpui_component::tooltip::Tooltip;
use smol::future;
use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

/// A few of them.
const FRAME: Duration = Duration::from_millis(50);

/// Tells a window that another one waits for it.
pub const ARGUMENT: &str = "--after-reload";
/// A build puts several files there.
const PAUSE: Duration = Duration::from_secs(1);
/// A build that does not know what to say is there by then.
const PATIENCE: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Reload {
    builds: Option<Arc<Builds>>,
    /// Another build lies there.
    pub newer: bool,
    watching: Option<Task<()>>,
    pub at: Step,
}

#[derive(Default)]
pub(super) enum Step {
    #[default]
    Rest,
    /// Until all drafts are saved.
    Saving,
    Opening(#[expect(dead_code, reason = "it ends when this drops")] Task<()>),
    Failed(String),
}

impl Shell {
    /// From here on it tells when another build lies there.
    pub fn watch_builds(&mut self, builds: Builds, window: &mut Window, cx: &mut Context<Self>) {
        let builds = Arc::new(builds);
        self.reload.builds = Some(builds.clone());
        let (tell, told) = smol::channel::bounded::<()>(1);
        let look = tell.clone();
        let link = cx.subscribe(&self.store, move |_, _, event, _| {
            if *event == StoreEvent::Link {
                let _ = look.try_send(());
            }
        });
        let comes_back = cx.observe_window_activation(window, move |_, _, _| {
            let _ = tell.try_send(());
        });
        self._subscriptions.extend([link, comes_back]);
        self.reload.watching = Some(cx.spawn(async move |this, cx| {
            loop {
                let daemon = |this: &Self, cx: &App| this.store.read(cx).daemon_build().to_owned();
                let Ok(daemon) = this.read_with(cx, daemon) else {
                    return;
                };
                let look = builds.clone();
                let look = cx.background_spawn(async move { look.is_newer(&daemon) });
                let newer = look.await;
                let _ = this.update(cx, |this, cx| {
                    if std::mem::replace(&mut this.reload.newer, newer) != newer {
                        cx.notify();
                    }
                });
                cx.background_executor().timer(PAUSE).await;
                let told = async {
                    let _ = told.recv().await;
                };
                future::or(builds.changed(), told).await;
            }
        }));
    }

    pub(super) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.reload.at, Step::Rest | Step::Failed(_)) {
            self.reload.at = Step::Saving;
            self.pane.update(cx, |pane, cx| pane.save_all(window, cx));
            cx.notify();
        }
    }

    /// The other window gets the drafts from the daemon.
    pub(super) fn all_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(builds) = self.reload.builds.clone() else {
            let why = "The system does not say which file this window was started from.";
            self.reload.at = Step::Failed(why.into());
            return cx.notify();
        };
        self.save_view_now(window, cx);
        let open = smol::unblock(move || open(builds.exe()));
        let patience = cx.background_executor().timer(PATIENCE);
        let late = async {
            patience.await;
            Ok(())
        };
        self.reload.at = Step::Opening(cx.spawn_in(window, async move |this, cx| {
            let opened = future::or(open, late).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.reload.at = match opened {
                    Ok(()) => Step::Rest,
                    Err(why) => Step::Failed(why),
                };
                cx.notify();
                if matches!(this.reload.at, Step::Rest) {
                    // What somebody typed since then is saved first.
                    this.quit(window, cx);
                }
            });
        }));
        cx.notify();
    }

    /// Over the last row of the sidebar while there is something to say.
    pub(super) fn reload_row(&self, cx: &Context<Self>) -> Option<Div> {
        let works = !matches!(self.reload.at, Step::Rest | Step::Failed(_));
        if !self.reload.newer && !works {
            return None;
        }
        let p = cx.palette();
        let control = match works {
            true => button("reload", "Reloading", Look::Off, cx),
            false => button("reload", "Reload", Look::Secondary, cx)
                .on_click(cx.listener(|s, _, window, cx| s.reload(window, cx)))
                .tooltip(|window, cx| {
                    let what = "Reload the window and the daemon, Ctrl+Shift+R. What runs goes on.";
                    Tooltip::new(keys::called(what)).build(window, cx)
                }),
        };
        let row = div()
            .debug_selector(|| "reload row".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(16.))
            .pr(px(12.))
            .py(px(6.))
            .mr(px(1.))
            .border_t_1()
            .border_color(p.line)
            .child(icon("bc/reload.svg", 16., p.text_2))
            .child(div().flex_1().min_w_0().cut().child("New build"))
            .child(control.debug_selector(|| "reload".into()));
        Some(row)
    }
}

/// Returns once the other window is there.
fn open(exe: &Path) -> Result<(), String> {
    let failed = |error: io::Error| format!("{}: {error}", exe.display());
    let mut window = Command::new(exe)
        .arg(ARGUMENT)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let said = match &mut window.stdout {
        Some(stdout) => stdout.read(&mut [0]).map_err(failed)?,
        None => 0,
    };
    if said > 0 {
        return Ok(());
    }
    let ended = window.wait().map_err(failed)?;
    Err(format!(
        "The new window ended ({ended}). To see why, start {} in a terminal.",
        exe.display()
    ))
}

/// Tells the window before this one that it can go, once there is something to see here.
pub fn say_when_there(store: &Entity<Store>, window: &mut Window, cx: &mut App) {
    let mut waits = true;
    let look = move |store: Entity<Store>, _: &mut Window, cx: &mut App| {
        let known = store.read(cx);
        let tells = known.is_known() || matches!(known.link(), Link::Down(_));
        if tells && std::mem::take(&mut waits) {
            // Behind a window that fills the screen no frame ever comes.
            let drawn = cx.background_executor().timer(FRAME);
            cx.background_spawn(async move {
                drawn.await;
                say();
            })
            .detach();
        }
    };
    window.observe(store, cx, look).detach();
}

fn say() {
    let mut stdout = io::stdout();
    let _ = stdout.write_all(b"\n").and_then(|()| stdout.flush());
    // Nobody reads the rest.
    if let Ok(nothing) = File::options().write(true).open("/dev/null") {
        unsafe { libc::dup2(nothing.as_raw_fd(), libc::STDOUT_FILENO) };
    }
}
