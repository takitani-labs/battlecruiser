//! Where new threads start when their project has no choice of its own.

use super::accounts::check;
use super::*;
use crate::store::StoreEvent;
use crate::theme::CONTROL;
use crate::widgets::Focusable as _;
use bc_proto::Call;
use gpui::Stateful;

const ALL: [(bool, &str, &str); 2] = [
    (
        false,
        "In the folder of the project",
        "All threads of a project share its files. Two that work at once can get in each other's way.",
    ),
    (
        true,
        "In a new worktree",
        "Each thread gets a folder and a branch of its own, so several agents can work on one project at once. A project without git, or without a commit yet, still uses its folder.",
    ),
];

pub(super) struct Starts {
    store: Entity<Store>,
    rows: [FocusHandle; 2],
    error: Option<String>,
    asking: Option<Task<()>>,
    _changed: Subscription,
}

impl Starts {
    pub(super) fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let changed = cx.subscribe(&store, |_, _, event, cx| {
            if *event == StoreEvent::Projects {
                cx.notify();
            }
        });
        Self {
            store,
            rows: [(); 2].map(|()| cx.focus_handle().tab_stop(true)),
            error: None,
            asking: None,
            _changed: changed,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        let at = usize::from(self.store.read(cx).in_worktrees());
        self.rows[at].focus(window, cx);
    }

    fn choose(&mut self, worktree: bool, cx: &mut Context<Self>) {
        let call = Call::StartInWorktree {
            project: None,
            worktree: Some(worktree),
        };
        let answer = self.store.update(cx, |store, _| store.call(call));
        self.error = None;
        self.asking = Some(cx.spawn(async move |this, cx| {
            let why = answer.await.err().map(|why| why.to_string());
            let _ = this.update(cx, |this, cx| {
                this.error = why;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn row(&self, at: usize, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.palette();
        let (worktree, name, text) = ALL[at];
        let on = self.store.read(cx).in_worktrees() == worktree;
        let fill = p.fill;
        div()
            .id(("start", at))
            .debug_selector(|| format!("start {name}"))
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(10.))
            .rounded(px(CONTROL))
            .focus_stop(cx)
            .track_focus(&self.rows[at])
            .hover(move |d| d.bg(fill))
            .child(check(usize::from(on), 1, cx).debug_selector(|| format!("{name} {on}")))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium().child(name))
                    .child(div().t12().text_color(p.text_2).child(text)),
            )
            .on_click(cx.listener(move |s, _, w, cx| {
                s.rows[at].focus(w, cx);
                s.choose(worktree, cx)
            }))
    }
}

impl Render for Starts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let own = self.store.read(cx).projects();
        let own = own.filter(|project| project.in_worktree.is_some()).count();
        let own = match own {
            0 => String::new(),
            1 => " 1 project has a choice of its own.".into(),
            n => format!(" {n} projects have a choice of their own."),
        };
        let about = format!(
            "Where a new thread starts. The button beside the model changes that for one thread, and a right-click on it for all new threads of the project.{own}"
        );
        div()
            .debug_selector(|| "starts".into())
            .key_context(context::FEATURES)
            .flex()
            .flex_col()
            .on_action(cx.listener(|s, _: &keys::Up, w, cx| s.rows[0].focus(w, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, w, cx| s.rows[1].focus(w, cx)))
            .child(div().text_color(p.text_2).pb(px(8.)).child(about))
            .children((0..ALL.len()).map(|at| self.row(at, cx)))
            .children(self.error.clone().map(|why| {
                div()
                    .pt(px(8.))
                    .px(px(10.))
                    .text_color(p.fault)
                    .debug_selector(|| why.clone())
                    .child(why)
            }))
    }
}
