use super::dialog::{Dialog, titled};
use super::*;
use crate::features;
use crate::previews::{FEW, Previews};
use crate::store::Conversation;
use crate::transcript::Transcript;
use crate::widgets::{button, unless_covered};
use bc_proto::{Release, Version};
use gpui::{ClipboardItem, SharedString};
use gpui_component::tooltip::Tooltip;
use std::fmt::Write as _;
use std::path::Path;

const REPO: &str = "https://github.com/takitani-labs/battlecruiser";
const ICON: &str = features::about(Feature::Releases).icon;

pub(super) struct Notice {
    pub view: Entity<Transcript>,
    version: Version,
    commands: SharedString,
    copied: bool,
}

fn clone_at(root: &Path) -> Option<&str> {
    if root.join(".git").exists() && !root.join(".cargo-ok").exists() {
        root.to_str()
    } else {
        None
    }
}

fn commands(folder: Option<&str>, version: Version, os: &str) -> String {
    let windows = os == "windows";
    let next = if windows { "\n" } else { " &&\n" };
    let folder = folder.and_then(|path| {
        if windows {
            // Even in double quotes, PowerShell interprets $ and `, and cmd expands %.
            (!path.contains(['$', '`', '%'])).then(|| format!("\"{path}\""))
        } else {
            shlex::try_quote(path)
                .ok()
                .map(|quoted| quoted.into_owned())
        }
    });
    let install = "cargo install --locked";
    match folder {
        Some(folder) if os == "linux" => format!("cd {folder}{next}./install.sh"),
        Some(folder) => {
            // In cmd, cd stays on the drive that it is on.
            let cd = if windows { "pushd" } else { "cd" };
            format!(
                "{cd} {folder}{next}git pull{next}{install} --path crates/bc-daemon{next}{install} --path crates/bc-ui"
            )
        }
        None => {
            let git = format!("{install} --git {REPO} --tag v{version}");
            format!("{git} bc-daemon{next}{git} bc-ui")
        }
    }
}

fn notes(releases: &[Release]) -> String {
    let mut text = String::new();
    for release in releases {
        let _ = writeln!(text, "# {}\n\n{}\n", release.version, release.notes);
    }
    text
}

impl Shell {
    pub(super) fn release_row(&self, cx: &Context<Self>) -> Option<Div> {
        let version = self.store.read(cx).releases().first()?.version;
        let control = button("whats-new", "What's new", Look::Secondary, cx)
            .debug_selector(|| "what's new".into())
            .on_click(cx.listener(|s, _, w, cx| s.show_releases(w, cx)))
            .tooltip(unless_covered(|window, cx| {
                Tooltip::new(format!("You have {}", Version::OURS)).build(window, cx)
            }));
        let label = format!("Version {version}");
        Some(
            super::sidebar::notice(cx)
                .debug_selector(|| label.clone())
                .child(icon(ICON, 16., cx.palette().text_2))
                .child(div().flex_1().min_w_0().cut().child(label))
                .child(features::menu(control, Feature::Releases)),
        )
    }

    fn show_releases(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.store.read(cx).releases();
        let Some(&Release { version, .. }) = list.first() else {
            return;
        };
        let markdown = notes(list);
        let document = cx.new(|_| Conversation::document());
        document.update(cx, |doc, cx| doc.set_document(markdown, cx));
        let view = cx.new(|cx| {
            let store = self.store.clone();
            let previews = cx.new(|cx| Previews::new(store.clone(), FEW, window, cx));
            let mut view = Transcript::new(store, previews, window, cx);
            view.read(document, None, cx);
            view
        });
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .and_then(clone_at);
        let notice = Notice {
            view,
            version,
            commands: commands(folder, version, std::env::consts::OS).into(),
            copied: false,
        };
        self.present(Dialog::Releases(notice), window, cx);
    }

    fn copy_commands(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Releases(notice)) = self.layer.as_mut().map(|l| &mut l.content) {
            cx.write_to_clipboard(ClipboardItem::new_string(notice.commands.to_string()));
            if !notice.copied {
                notice.copied = true;
                cx.notify();
            }
        }
    }

    pub(super) fn release_dialog(
        &self,
        notice: &Notice,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = cx.palette();
        let (before, after) = if self.store.read(cx).is_remote() {
            (
                "Copy these commands, close this window and run them in a terminal.",
                "Update both computers so they use the same protocol, then open Battlecruiser again.",
            )
        } else if cfg!(windows) {
            (
                "To update, copy this, close this window and run it in a terminal:",
                "Then open Battlecruiser again.",
            )
        } else {
            (
                "To update, run this in a terminal:",
                "When it is done, this window offers to load the new build.",
            )
        };
        let copy = if notice.copied {
            "Copied"
        } else {
            "Copy commands"
        };
        let buttons = div()
            .flex()
            .justify_end()
            .gap(px(8.))
            .mt(px(4.))
            .child(
                button("versions", "All versions on GitHub", Look::Ghost, cx)
                    .debug_selector(|| "all versions".into())
                    .on_click(|_, _, cx| cx.open_url(&format!("{REPO}/releases"))),
            )
            .child(
                button("copy-commands", copy, Look::Primary, cx)
                    .debug_selector(|| copy.into())
                    .on_click(cx.listener(|s, _, _, cx| s.copy_commands(cx))),
            );
        let instructions = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(12.))
            .pt(px(8.))
            .pb(px(4.))
            .border_t_1()
            .border_color(p.line)
            .t13()
            .child(before)
            .child(div()
                .debug_selector(|| "commands".into())
                .bg(p.well)
                .rounded(px(6.))
                .px(px(10.))
                .py(px(6.))
                .mono()
                .child(notice.commands.clone()))
            .child(after)
            .when(cfg!(target_os = "macos"), |d| {
                d.child("Without Xcode, add --features gpui_platform/runtime_shaders to the last command.")
            })
            .child(buttons);
        let title = format!("Battlecruiser {}", notice.version);
        titled(
            ICON,
            div().debug_selector(|| title.clone()).child(title),
            cx,
        )
        .flex()
        .flex_col()
        .h((window.viewport_size().height - px(32.)).min(px(600.)))
        .capture_action(cx.listener(|s, _: &keys::Back, w, cx| {
            cx.stop_propagation();
            s.dismiss(w, cx);
        }))
        .child(
            div()
                .debug_selector(|| "release notes".into())
                .min_h_0()
                .flex_1()
                .overflow_hidden()
                .child(notice.view.clone()),
        )
        .child(instructions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clone_can_be_a_worktree_but_not_a_cargo_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        assert_eq!(clone_at(path), None);
        std::fs::write(path.join(".git"), "").unwrap();
        assert_eq!(clone_at(path), path.to_str());
        std::fs::write(path.join(".cargo-ok"), "").unwrap();
        assert_eq!(clone_at(path), None);
    }

    #[test]
    fn a_clone_is_updated_the_way_its_system_is_installed() {
        let v = Version::OURS;
        let folder = "/home/me/battlecruiser";
        assert_eq!(
            commands(Some(folder), v, "linux"),
            "cd /home/me/battlecruiser &&\n./install.sh"
        );
        assert_eq!(
            commands(Some(folder), v, "macos"),
            "cd /home/me/battlecruiser &&\ngit pull &&\ncargo install --locked --path crates/bc-daemon &&\ncargo install --locked --path crates/bc-ui"
        );
        assert_eq!(
            commands(Some(r"C:\My Projects\bc"), v, "windows"),
            "pushd \"C:\\My Projects\\bc\"\ngit pull\ncargo install --locked --path crates/bc-daemon\ncargo install --locked --path crates/bc-ui"
        );
    }

    #[test]
    fn a_folder_is_quoted_for_the_shell_or_left_out() {
        let v = Version::OURS;
        let path = "/home/me/it's a $clone";
        for os in ["linux", "macos"] {
            let text = commands(Some(path), v, os);
            let (cd, _) = text.split_once(" &&\n").unwrap();
            assert_eq!(shlex::split(cd).unwrap(), ["cd", path]);
        }
        for path in [r"C:\$home\bc", r"C:\my`name\bc", r"C:\%user%\bc"] {
            assert_eq!(
                commands(Some(path), v, "windows"),
                commands(None, v, "windows")
            );
        }
    }

    #[test]
    fn without_a_clone_both_installs_name_the_published_tag() {
        let version = Version(Version::OURS.0, Version::OURS.1 + 1, 0);
        let line = format!(
            "cargo install --locked --git https://github.com/takitani-labs/battlecruiser --tag v{version}"
        );
        for os in ["linux", "macos"] {
            assert_eq!(
                commands(None, version, os),
                format!("{line} bc-daemon &&\n{line} bc-ui")
            );
        }
        assert_eq!(
            commands(None, version, "windows"),
            format!("{line} bc-daemon\n{line} bc-ui")
        );
    }
}
