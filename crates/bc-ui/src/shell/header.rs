use super::*;
use crate::format::short_path;
use crate::theme::BAR;
use crate::widgets::{NO_BRANCH, avatar};

/// The most that the name of a project takes from the title.
const PROJECT: f32 = 180.;
/// With less than this a path or a branch says nothing.
const PATH: f32 = 80.;

impl Shell {
    /// Over the open thread, and over the panel too.
    pub(super) fn header(&self, cx: &Context<Self>) -> Option<Div> {
        let Some(Showing::Thread(id)) = self.pane.read(cx).showing() else {
            return None;
        };
        let p = cx.palette();
        let store = self.store.read(cx);
        let thread = store.thread(id);
        let project = thread.and_then(|t| store.project(t.project));
        let worktree = thread.and_then(|t| t.worktree.as_ref());
        let folder = worktree.map(|w| &w.folder).or(project.map(|p| &p.path));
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
                            .text_color(p.text_2)
                            .child(project.name.clone()),
                    )
                    .child(icon("icons/chevron-right.svg", 14., p.text_3))
            })
            .children(thread.map(|t| {
                div()
                    .debug_selector(|| "title".into())
                    .cut()
                    .t14()
                    .bold()
                    .child(t.title.clone())
            }))
            .children(worktree.map(|worktree| {
                let branch = worktree.branch.as_deref().unwrap_or(NO_BRANCH);
                div()
                    .debug_selector(|| "branch".into())
                    // What the title leaves. A title that shrinks with it loses a word for a fraction of a pixel.
                    .flex_grow_1()
                    .flex_basis(px(0.))
                    .min_w(px(PATH))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .t12()
                    .text_color(p.text_2)
                    .child(icon("bc/worktree.svg", 14., p.text_2))
                    .child(div().cut().child(branch.to_owned()))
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
            .children(folder.map(|folder| {
                div()
                    .debug_selector(|| "path".into())
                    .h_full()
                    .flex_1()
                    .min_w(px(PATH))
                    .flex()
                    .items_center()
                    .justify_end()
                    .t12()
                    .text_color(p.text_3)
                    .child(div().cut().child(short_path(folder)))
            }));
        let buttons: Vec<_> = self.tab_buttons(cx).collect();
        let header = div()
            .h(px(BAR))
            .px(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .border_b_1()
            .border_color(p.line)
            .child(names)
            .when(!buttons.is_empty(), |d| {
                // The last one stands over the button that closes the panel.
                let buttons = div().flex_none().flex().gap(px(4.)).children(buttons);
                d.pr(px(8.)).child(buttons)
            });
        Some(header)
    }
}
