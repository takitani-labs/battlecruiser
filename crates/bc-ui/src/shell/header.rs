use super::*;
use crate::format::short_path;
use crate::place::{self, Apart};
use crate::theme::BAR;
use crate::widgets::{Look, avatar, button};
use gpui::{SharedString, StyledText};
use gpui_component::tooltip::Tooltip;

/// The most that the name of a project takes from the title.
const PROJECT: f32 = 180.;
/// With less than this a path or a branch says nothing.
const PATH: f32 = 80.;

/// One line without its middle when there is no room: branches differ at their ends.
fn ends(name: StyledText) -> Div {
    let line = div().min_w_0().overflow_hidden().whitespace_nowrap();
    line.text_ellipsis_middle().child(name)
}

fn whole(name: SharedString) -> Tooltip {
    Tooltip::element(move |_, _| {
        let name = name.clone();
        div().debug_selector(|| format!("whole {name}")).child(name)
    })
}

impl Shell {
    /// Over the open thread, and over the panel too.
    pub(super) fn header(&self, window: &Window, cx: &Context<Self>) -> Option<Div> {
        let Some(Showing::Thread(id)) = self.pane.read(cx).showing() else {
            return None;
        };
        let p = cx.palette();
        let store = self.store.read(cx);
        let thread = store.thread(id);
        let project = thread.and_then(|t| store.project(t.project));
        let worktree = thread.and_then(|t| t.worktree.as_ref());
        let apart = thread.and_then(Apart::of);
        let path = thread.and_then(|t| {
            if t.config.teleport.is_some() {
                Some("/work".to_owned())
            } else {
                place::folder(t, project).map(short_path)
            }
        });
        // A branch is still there when its worktree is removed.
        let branch = match apart {
            Some(apart) => Some(apart.branch),
            None => worktree.map(|own| own.branch.as_deref()),
        };
        let title = div()
            .min_w_0()
            .max_w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .when_some(project, |d, project| {
                d.child(avatar(&project.name, store.tint(project.id), 24., cx))
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(PROJECT))
                            .cut()
                            .t13()
                            .medium()
                            .text_color(p.project(store.tint(project.id)).0)
                            .child(project.name.clone()),
                    )
                    .child(icon("icons/chevron-right.svg", 14., p.text_3))
            })
            .children(thread.map(|t| {
                div()
                    .id("header-title")
                    .debug_selector(|| "title".into())
                    .cut()
                    .t14()
                    .bold()
                    .child(t.title.clone())
                    .on_click(move |event, window, cx| {
                        if event.click_count() == 2 {
                            window.dispatch_action(Box::new(keys::RenameThread(Some(id))), cx);
                        }
                    })
            }))
            .children(branch.map(|branch| {
                let name = SharedString::from(branch.unwrap_or("No branch").to_owned());
                div()
                    .id("branch")
                    .debug_selector(|| "branch".into())
                    // What the title leaves. A title that shrinks with it loses a word for a fraction of a pixel.
                    .flex_grow_1()
                    .flex_basis(px(0.))
                    .min_w(px(PATH))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .t12()
                    .text_color(p.point)
                    .child(icon("bc/worktree.svg", 14., p.point))
                    .child(ends(StyledText::new(name.clone())))
                    .tooltip(move |window, cx| whole(name.clone()).build(window, cx))
            }));
        // It has a second line, out of sight, for the path when there is no room for it.
        let names = div()
            .flex_1()
            .min_w_0()
            .h(px(24.))
            .overflow_hidden()
            .flex()
            .flex_wrap()
            .gap_x(px(12.))
            .child(title.h_full())
            .children(path.map(|path| {
                div()
                    .debug_selector(|| "path".into())
                    .h_full()
                    .flex_1()
                    .min_w(px(PATH))
                    .flex()
                    .items_center()
                    .justify_end()
                    .t12()
                    .text_color(p.name)
                    .child(div().cut().child(path))
            }));
        let agent = self
            .pane
            .read(cx)
            .agent_button(self.pane.downgrade(), false, cx);
        let buttons: Vec<_> = agent
            .into_iter()
            .chain(self.tab_buttons(cx).map(|b| b.px(px(5.))))
            .collect();
        let header = div()
            .h(px(BAR))
            .pl(px(16.))
            .pr(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(p.line)
            .child(names)
            .when(!narrow(window), |d| {
                d.children(self.pane.read(cx).machine_badge(cx))
            })
            .when(apart.is_none() && worktree.is_some(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "worktree removed".into())
                        .flex_none()
                        .t12()
                        .text_color(p.text_3)
                        .child("Worktree removed"),
                )
            })
            .when(thread.is_some_and(|t| t.closed.is_some()), |d| {
                d.child(div().flex_none().t12().text_color(p.text_3).child("Closed"))
                    .child(
                        button("reopen", "Reopen", Look::Secondary, cx)
                            .debug_selector(|| "reopen".into())
                            .on_click(
                                cx.listener(move |s, _, window, cx| s.reopen(id, window, cx)),
                            ),
                    )
            })
            .when(
                thread.is_some_and(|t| t.closed.is_none() && t.snoozed.is_some()),
                |d| {
                    d.child(
                        div()
                            .flex_none()
                            .t12()
                            .text_color(p.text_3)
                            .child("Snoozed"),
                    )
                    .child(
                        button("unsnooze", "Unsnooze", Look::Secondary, cx)
                            .debug_selector(|| "unsnooze".into())
                            .on_click(
                                cx.listener(move |s, _, window, cx| s.unsnooze(id, window, cx)),
                            ),
                    )
                },
            )
            .when(!buttons.is_empty(), |d| {
                // The last one stands over the button that closes the panel.
                let buttons = div().flex_none().flex().gap(px(2.)).children(buttons);
                d.pr(px(8.)).child(buttons)
            });
        Some(header)
    }
}
