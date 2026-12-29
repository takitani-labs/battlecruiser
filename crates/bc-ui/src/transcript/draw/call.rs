use super::text::shell;
use super::{Draw, Key, Kind, now};
use crate::format::{age, call_time, count};
use crate::marks::{Mark, mark};
use crate::theme::{CONTROL, Palette, Type as _, tall};
use crate::widgets::icon;
use bc_proto::{Status, Tool, ToolKind};
use gpui::{
    Div, Hsla, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};

fn symbol(kind: ToolKind, p: &Palette) -> (&'static str, Hsla) {
    match kind {
        ToolKind::Command => ("icons/square-terminal.svg", p.title),
        ToolKind::Read => ("icons/file.svg", p.link),
        ToolKind::Edit => ("bc/compose.svg", p.strong),
        ToolKind::Search => ("icons/search.svg", p.point),
        ToolKind::Fetch => ("icons/globe.svg", p.point),
        ToolKind::Agent => ("bc/branches.svg", p.text_2),
        ToolKind::Question => ("bc/question.svg", p.ask),
        ToolKind::Other => ("icons/settings-2.svg", p.text_2),
    }
}

impl Draw<'_, '_> {
    pub(super) fn call(&self) -> Div {
        let p = self.p;
        let key = self.row.key;
        let open = self.view.model.open.contains(&key);
        let mut right = div()
            .flex()
            .flex_none()
            .gap(px(12.))
            .read12()
            .figures()
            .text_color(p.text_3);
        let mut sign = None;
        let mut failures = 0;
        let mut tokens = Box::default();
        let (label, detail, path, ink) = match &self.row.kind {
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
                    p.text_3,
                )
            }
            Kind::Call {
                tool,
                looks,
                status,
                at,
                ended,
                ..
            } => {
                let (path, ink) = symbol(tool.kind, p);
                let failed = *status == Status::Failed;
                let running_call = *status == Status::Running;
                let left = running_call && self.view.left_running(key, self.cx);
                sign = match status {
                    Status::Failed => Some(Mark::Failed),
                    Status::Running if left => Some(Mark::Background),
                    Status::Running if tool.kind == ToolKind::Question => Some(Mark::Question),
                    Status::Running => Some(Mark::Working),
                    _ => None,
                };
                right = right
                    .debug_selector(move || format!("sign {sign:?}"))
                    .children(sign.map(|sign| mark(sign, self.cx)))
                    .children(pictures(looks.len(), p));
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
                if left && *at != 0 {
                    let minutes = Some(now().saturating_sub(*at)).filter(|ms| *ms >= 60_000);
                    right = right.children(minutes.map(age));
                } else {
                    right = right.children(call_time(*at, *ended, now(), running_call));
                }
                let [label, detail] = line(tool);
                if tool.kind == ToolKind::Command {
                    tokens = shell(&detail);
                }
                (label, detail, path, if failed { p.fault } else { ink })
            }
            _ => return div(),
        };
        let chevron = if open {
            "icons/chevron-down.svg"
        } else {
            "icons/chevron-right.svg"
        };
        let peeks = matches!(&self.row.kind, Kind::Call { looks, .. } if !looks.is_empty());
        let failed = sign == Some(Mark::Failed);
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
        div().child(
            div()
                .id("toggle")
                .relative()
                .w_full()
                .h(px(tall(24.)))
                .px(px(8.))
                .gap(px(8.))
                .read13()
                .text_color(p.text_2)
                .flex()
                .items_center()
                .rounded(px(CONTROL))
                .hover(|s| s.bg(p.panel))
                .on_click(
                    self.cx
                        .listener(move |this, _, _, cx| this.activate(key, cx)),
                )
                .child(icon(path, 16., ink))
                .child(
                    div()
                        .cut()
                        .medium()
                        .when(failed, |d| d.text_color(p.text))
                        .child(self.marked(label.clone(), 0, &[])),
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
                        .when(matches!(self.row.kind, Kind::Call { .. }), |d| d.code())
                        .text_color(p.text_3)
                        .child(self.marked(detail, label.len() + 1, &tokens)),
                )
                .when(!group, |d| d.children(failures()))
                .child(right.ml_auto().items_center())
                .child(icon(chevron, 16., p.text_3))
                .children(peeks.then(|| self.view.frame.block(key))),
        )
    }
}

/// That there is something to look at.
fn pictures(n: usize, p: &Palette) -> Option<Div> {
    let sign = div()
        .debug_selector(|| "has pictures".into())
        .flex()
        .gap(px(4.));
    let sign = sign.child(icon("bc/picture.svg", 16., p.text_2));
    let many = (n > 1).then(|| count(n as u64));
    (n > 0).then(|| sign.children(many))
}

/// What a call does, and with what.
pub(crate) fn line(tool: &Tool) -> [SharedString; 2] {
    [short(&tool.label), short(&tool.detail)]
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

#[test]
fn call_icons_follow_the_kind_of_work() {
    use gpui_component::theme::ThemeMode;
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let p = Palette::new(mode);
        use ToolKind::*;
        let inks =
            [Command, Read, Edit, Search, Fetch, Question, Agent, Other].map(|k| symbol(k, &p).1);
        assert_eq!(
            inks,
            [
                p.title, p.link, p.strong, p.point, p.point, p.ask, p.text_2, p.text_2
            ]
        );
    }
}
