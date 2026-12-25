use super::{Draw, Key, Kind, now};
use crate::format::{count, running, took};
use crate::marks::{Mark, mark};
use crate::theme::{CONTROL, Type as _};
use crate::widgets::icon;
use bc_proto::{Status, ToolKind};
use gpui::{
    Div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};

impl Draw<'_, '_> {
    /// Its turn is over.
    fn left_running(&self) -> bool {
        let Key::Call(id) = self.row.key else {
            return false;
        };
        let open = self.view.conversation().map(|open| open.read(self.cx));
        let turns = open.and_then(|open| Some(&open.transcript()?.page.turns));
        let turn = turns.and_then(|turns| turns.iter().rfind(|t| t.id.0 < id.0));
        turn.is_some_and(|turn| turn.end.is_some())
    }

    pub(super) fn call(&self) -> Div {
        let p = self.p;
        let key = self.row.key;
        let open = self.view.model.open.contains(&key);
        let mut right = div()
            .flex()
            .flex_none()
            .gap(px(12.))
            .t12()
            .figures()
            .text_color(p.text_3);
        let mut sign = None;
        let mut failures = 0;
        let (label, detail, path, agent) = match &self.row.kind {
            Kind::Fold {
                label,
                detail,
                failed,
            } => {
                failures = *failed;
                (
                    label.clone(),
                    detail.clone(),
                    "icons/gallery-vertical-end.svg",
                    false,
                )
            }
            Kind::Call {
                tool,
                status,
                at,
                ended,
                ..
            } => {
                let path = match tool.kind {
                    ToolKind::Command => "icons/square-terminal.svg",
                    ToolKind::Read => "icons/file.svg",
                    ToolKind::Edit => "bc/compose.svg",
                    ToolKind::Search => "icons/search.svg",
                    ToolKind::Fetch => "icons/globe.svg",
                    ToolKind::Agent => "bc/branches.svg",
                    ToolKind::Question => "bc/question.svg",
                    ToolKind::Other => "icons/settings-2.svg",
                };
                let failed = *status == Status::Failed;
                let running_call = *status == Status::Running;
                sign = match status {
                    Status::Failed => Some(Mark::Failed),
                    Status::Running if self.left_running() => Some(Mark::Background),
                    Status::Running if tool.kind == ToolKind::Question => Some(Mark::Question),
                    Status::Running => Some(Mark::Working),
                    _ => None,
                };
                right = right
                    .debug_selector(move || format!("sign {sign:?}"))
                    .children(sign.map(|sign| mark(sign, self.cx)));
                if !tool.note.is_empty() {
                    right = right.child(
                        div()
                            .max_w(px(150.))
                            .cut()
                            .when(failed, |d| d.text_color(p.fault))
                            .child(short(&tool.note)),
                    );
                }
                if let Some(diff) = tool.changed {
                    right = right
                        .child(div().text_color(p.add).child(format!("+{}", diff.added)))
                        .child(div().text_color(p.del).child(format!("-{}", diff.removed)));
                }
                if running_call {
                    right = right.child(running(now().saturating_sub(*at)));
                } else if let Some(end) = ended
                    && end.saturating_sub(*at) >= 1000
                {
                    right = right.child(took(end.saturating_sub(*at)));
                }
                (
                    short(&tool.label),
                    short(&tool.detail),
                    path,
                    tool.kind == ToolKind::Agent,
                )
            }
            _ => return div(),
        };
        let chevron = if open {
            "icons/chevron-down.svg"
        } else {
            "icons/chevron-right.svg"
        };
        let failed = sign == Some(Mark::Failed);
        let ink = if failed { p.fault } else { p.text_2 };
        let hover = if agent { p.fill } else { p.panel };
        let group = matches!(key, Key::Group(_));
        let counted = failures > 0 && !group;
        let failures = || {
            (failures > 0).then(|| {
                div()
                    .debug_selector(|| "failed".into())
                    .flex_none()
                    .text_color(p.fault)
                    .child(format!("{} failed", count(failures as u64)))
            })
        };
        div().when(agent, |d| d.py(px(4.))).child(
            div()
                .id("toggle")
                .w_full()
                .h(px(if agent { 48. } else { 24. }))
                .px(px(8.))
                .gap(px(8.))
                .t13()
                .text_color(p.text_2)
                .flex()
                .items_center()
                .rounded(px(CONTROL))
                .when(agent, |d| d.bg(p.panel))
                .hover(move |s| s.bg(hover))
                .on_click(
                    self.cx
                        .listener(move |this, _, _, cx| this.activate(key, cx)),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(agent, |d| {
                            d.size(px(32.)).bg(p.fill_hover).rounded(px(CONTROL))
                        })
                        .child(icon(path, if agent { 18. } else { 16. }, ink)),
                )
                .child(
                    div()
                        .cut()
                        .medium()
                        .when(failed, |d| d.text_color(p.text))
                        .when(agent, |d| d.t14().bold().text_color(p.text))
                        .child(label),
                )
                .when(group, |d| d.children(failures()))
                .child(
                    div()
                        .debug_selector(|| "counted".into())
                        .cut()
                        .map(|d| match counted {
                            true => d.flex_none(),
                            false => d.flex_1(),
                        })
                        .when(!agent && matches!(self.row.kind, Kind::Call { .. }), |d| {
                            d.mono()
                        })
                        .text_color(p.text_3)
                        .when(agent, |d| d.t12().text_color(p.text_2))
                        .child(detail),
                )
                .when(!group, |d| d.children(failures()))
                .child(right.ml_auto().items_center())
                .child(icon(chevron, 16., p.text_3)),
        )
    }
}

fn short(s: &str) -> SharedString {
    let end = s.floor_char_boundary(1024);
    let first = s[..end].lines().next().unwrap_or_default();
    if first.len() < s.len() {
        format!("{first}...").into()
    } else {
        first.into()
    }
}
