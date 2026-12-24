use gpui::{App, AssetSource, Result, SharedString};
use std::borrow::Cow;

/// Our icons, then those of gpui-component.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let icon: &[u8] = match path {
            "bc/chev-down.svg" => include_bytes!("../assets/icons/chev-down.svg"),
            "bc/chev-right.svg" => include_bytes!("../assets/icons/chev-right.svg"),
            "bc/cross.svg" => include_bytes!("../assets/icons/cross.svg"),
            "bc/plus.svg" => include_bytes!("../assets/icons/plus.svg"),
            "bc/repo.svg" => include_bytes!("../assets/icons/repo.svg"),
            "bc/flag-chequer.svg" => include_bytes!("../assets/icons/flag-chequer.svg"),
            "bc/flag-diagonal.svg" => include_bytes!("../assets/icons/flag-diagonal.svg"),
            "bc/flag-sinister.svg" => include_bytes!("../assets/icons/flag-sinister.svg"),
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
        Cow::Borrowed(include_bytes!("../assets/fonts/B612-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/B612-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/B612-Italic.ttf")),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMonoNL-Regular.ttf"
        )),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMonoNL-Bold.ttf")),
    ])
}
