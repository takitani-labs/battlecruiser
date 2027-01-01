use gpui::{App, AssetSource, Result, SharedString};
use std::borrow::Cow;

/// Our icons, then those of gpui-component.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let icon: &[u8] = match path {
            "bc/icon.png" => include_bytes!("../assets/logo/icon.png"),
            "bc/icon-small.png" => include_bytes!("../assets/logo/icon-small.png"),
            "bc/cross.svg" => include_bytes!("../assets/icons/cross.svg"),
            "bc/background.svg" => include_bytes!("../assets/icons/background.svg"),
            "bc/repo.svg" => include_bytes!("../assets/icons/repo.svg"),
            "bc/compose.svg" => include_bytes!("../assets/icons/compose.svg"),
            "bc/browser-tabs.svg" => include_bytes!("../assets/icons/browser-tabs.svg"),
            "bc/inbox.svg" => include_bytes!("../assets/icons/inbox.svg"),
            "bc/snooze.svg" => include_bytes!("../assets/icons/snooze.svg"),
            "bc/yamato.svg" => include_bytes!("../assets/icons/yamato.svg"),
            "bc/trash.svg" => include_bytes!("../assets/icons/trash.svg"),
            "bc/continue.svg" => include_bytes!("../assets/icons/continue.svg"),
            "bc/folder-plus.svg" => include_bytes!("../assets/icons/folder-plus.svg"),
            "bc/picture.svg" => include_bytes!("../assets/icons/picture.svg"),
            "bc/agent-chat.svg" => include_bytes!("../assets/icons/agent-chat.svg"),
            "bc/agent-terminal.svg" => include_bytes!("../assets/icons/agent-terminal.svg"),
            "bc/prompts.svg" => include_bytes!("../assets/icons/prompts.svg"),
            "bc/phone.svg" => include_bytes!("../assets/icons/phone.svg"),
            "bc/microphone.svg" => include_bytes!("../assets/icons/microphone.svg"),
            "bc/translate.svg" => include_bytes!("../assets/icons/translate.svg"),
            "bc/keyboard.svg" => include_bytes!("../assets/icons/keyboard.svg"),
            "bc/question.svg" => include_bytes!("../assets/icons/question.svg"),
            "bc/approval.svg" => include_bytes!("../assets/icons/approval.svg"),
            "bc/stop.svg" => include_bytes!("../assets/icons/stop.svg"),
            "bc/branches.svg" => include_bytes!("../assets/icons/branches.svg"),
            "bc/workspace.svg" => include_bytes!("../assets/icons/workspace.svg"),
            "bc/changes.svg" => include_bytes!("../assets/icons/changes.svg"),
            "bc/reload.svg" => include_bytes!("../assets/icons/reload.svg"),
            "bc/worktree.svg" => include_bytes!("../assets/icons/worktree.svg"),
            "bc/unlocked.svg" => include_bytes!("../assets/icons/unlocked.svg"),
            "bc/agents/claude.svg" => include_bytes!("../assets/icons/agents/claude.svg"),
            "bc/agents/codex.svg" => include_bytes!("../assets/icons/agents/codex.svg"),
            "bc/agents/kimi.svg" => include_bytes!("../assets/icons/agents/kimi.svg"),
            "bc/agents/grok.svg" => include_bytes!("../assets/icons/agents/grok.svg"),
            "bc/agents/antigravity.svg" => include_bytes!("../assets/icons/agents/antigravity.svg"),
            "bc/agents/gemini.svg" => include_bytes!("../assets/icons/agents/gemini.svg"),
            "bc/agents/opencode.svg" => include_bytes!("../assets/icons/agents/opencode.svg"),
            "bc/agents/muse.svg" => include_bytes!("../assets/icons/agents/muse.svg"),
            _ => return gpui_component_assets::Assets.load(path),
        };
        Ok(Some(Cow::Borrowed(icon)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_component_assets::Assets.list(path)
    }
}

/// Before the first window: without a font it knows, GPUI panics.
pub fn add_fonts(cx: &App) -> Result<()> {
    cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Italic.ttf")),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMonoNL-Regular.ttf"
        )),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMonoNL-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMonoNL-Italic.ttf")),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_is_there() {
        for path in ["bc/icon.png", "bc/icon-small.png"] {
            let bytes = Assets.load(path).unwrap().expect(path);
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "{path}");
        }
    }

    #[test]
    fn the_marks_of_the_agents_are_there() {
        for agent in "claude codex kimi grok antigravity gemini opencode muse".split(' ') {
            let path = format!("bc/agents/{agent}.svg");
            assert!(Assets.load(&path).unwrap().is_some(), "{agent}");
        }
    }

    #[test]
    fn every_feature_icon_is_there() {
        for &feature in bc_proto::Feature::ALL {
            let path = crate::features::about(feature).icon;
            assert!(Assets.load(path).unwrap().is_some(), "{feature:?}: {path}");
        }
        for path in ["bc/snooze.svg", "bc/trash.svg"] {
            assert!(Assets.load(path).unwrap().is_some(), "{path}");
        }
    }
}
