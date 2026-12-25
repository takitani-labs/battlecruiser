use super::*;
use crate::format::{branch, short_path};
use crate::theme::BAR;
use crate::widgets::avatar;
use bc_proto::{Project, Worktree};

/// The most that the name of a project takes from the title.
const PROJECT: f32 = 180.;
/// With less than this a path or a branch says nothing.
const PATH: f32 = 80.;

/// The folder that a thread works in, while it is there.
fn place(worktree: Option<&Worktree>, project: Option<&Project>) -> Option<String> {
    match worktree {
        Some(worktree) if worktree.removed => None,
        Some(worktree) => Some(short_path(&worktree.folder)),
        None => project.map(|project| short_path(&project.path)),
    }
}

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
        let path = place(worktree, project);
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
                    .child(div().cut().child(branch(worktree).to_owned()))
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
                    .text_color(p.text_3)
                    .child(div().cut().child(path))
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
            .when(worktree.is_some_and(|w| w.removed), |d| {
                d.child(
                    div()
                        .debug_selector(|| "worktree removed".into())
                        .flex_none()
                        .t12()
                        .text_color(p.text_3)
                        .child("Worktree removed"),
                )
            })
            .when(!buttons.is_empty(), |d| {
                // The last one stands over the button that closes the panel.
                let buttons = div().flex_none().flex().gap(px(4.)).children(buttons);
                d.pr(px(8.)).child(buttons)
            });
        Some(header)
    }
}

#[test]
fn a_folder_that_is_gone_is_not_shown() {
    let project = super::tests::project(1, "studio");
    let worktree = |removed| Worktree {
        branch: None,
        base: None,
        folder: "/work/studio--worktrees/x".into(),
        removed,
    };
    let place = |worktree: Option<Worktree>| place(worktree.as_ref(), Some(&project));
    assert_eq!(place(None).unwrap(), "/work/studio");
    assert_eq!(
        place(Some(worktree(false))).unwrap(),
        "/work/studio--worktrees/x"
    );
    assert_eq!(place(Some(worktree(true))), None);
}
