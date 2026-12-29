//! Bundled fonts and asset source for Starter App.

use std::borrow::Cow;

use gpui_kit::{App, AssetSource, Result, SharedString};

/// Register the bundled app font with the text system.
pub fn load_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMonoNL-Regular.ttf"
        )),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMonoNL-Medium.ttf")),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMonoNL-SemiBold.ttf"
        )),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMonoNL-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMonoNL-Italic.ttf")),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        tracing::warn!("cannot load the bundled font: {e}");
    }
}

/// Asset source delegating to `gpui-kit`'s default component assets.
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}
