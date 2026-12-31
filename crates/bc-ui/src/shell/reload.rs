//! Another window takes the place of this one, from the build that lies there now. Its daemon takes over from the one that
//! runs, with all agents and shells. This window stays until the other one shows the same, so a build that does not work
//! costs nobody theirs.

use super::*;
use crate::builds::Builds;
use crate::link::Down;
use crate::store::{Link, StoreEvent};
use crate::system;
use crate::widgets::button;
use gpui::StatefulInteractiveElement as _;
use gpui_component::tooltip::Tooltip;
use smol::future;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

/// A few of them.
const FRAME: Duration = Duration::from_millis(50);

/// Tells a window that another one waits for it.
pub const ARGUMENT: &str = "--after-reload";
/// What that one says when there is something to see. Any other line is why it can't go on.
const THERE: &str = "\n";
const OLD: &str =
    "The window that lies there is older than the daemon. The build may not be done yet.";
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
        if self.paused.is_some() || self.store.read(cx).is_remote() {
            return;
        }
        if matches!(self.reload.at, Step::Rest | Step::Failed(_)) {
            #[cfg(unix)]
            if let Some(fleet) = self.fleet.as_ref().and_then(|f| f.upgrade())
                && let Some(host) = fleet.read(cx).unsaved_elsewhere(cx)
            {
                self.reload.at =
                    Step::Failed(format!("Save the draft on {host} before reloading."));
                return cx.notify();
            }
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
        let row = super::sidebar::notice(cx)
            .debug_selector(|| "reload row".into())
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
    let mut said = String::new();
    if let Some(stdout) = window.stdout.take() {
        BufReader::new(stdout)
            .read_line(&mut said)
            .map_err(failed)?;
    }
    if said == THERE {
        return Ok(());
    }
    let ended = window.wait().map_err(failed)?;
    if !said.is_empty() {
        return Err(said.trim_end().into());
    }
    Err(format!(
        "The new window ended ({ended}). To see why, start {} in a terminal.",
        exe.display()
    ))
}

/// Whether the window before this one can go, or why it has to stay. `None` while nobody knows.
pub(super) fn is_there(store: &Store) -> Option<Result<(), String>> {
    match store.link() {
        Link::Down(Down::RemoteVersion { daemon }) => {
            Some(Err(super::dialog::remote_version(*daemon)))
        }
        _ if store.is_known() => Some(Ok(())),
        // It asks something, and the answer belongs to this one.
        Link::Down(Down::OtherVersion { .. }) => Some(Ok(())),
        Link::Down(Down::Unreachable { why, .. }) => Some(Err(why.clone())),
        Link::Down(Down::OldWindow) => Some(Err(OLD.into())),
        Link::Down(Down::Lost(_)) | Link::Connecting | Link::Online => None,
    }
}

/// Tells the window before this one that it can go, once there is something to see here. If this one is of no use it ends,
/// and the other one says why.
pub fn say_when_there(store: &Entity<Store>, window: &mut Window, cx: &mut App) {
    let mut waits = true;
    let look = move |store: Entity<Store>, _: &mut Window, cx: &mut App| {
        let Some(there) = is_there(store.read(cx)) else {
            return;
        };
        if std::mem::take(&mut waits) {
            if let Err(why) = there {
                say(&format!("{}\n", why.replace('\n', " ")));
                std::process::exit(1);
            }
            // Behind a window that fills the screen no frame ever comes.
            let drawn = cx.background_executor().timer(FRAME);
            cx.background_spawn(async move {
                drawn.await;
                say(THERE);
            })
            .detach();
        }
    };
    window.observe(store, cx, look).detach();
}

fn say(what: &str) {
    let mut stdout = io::stdout();
    let _ = stdout
        .write_all(what.as_bytes())
        .and_then(|()| stdout.flush());
    // Nobody reads the rest.
    system::print_nothing();
}
