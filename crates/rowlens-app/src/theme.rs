//! The app's black and gold colors (`assets/theme.json`), shared with its
//! sister apps Màu Phim and Redmine Logtime. See DESIGN.md.

use std::rc::Rc;

use gpui_kit::App;
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode, ThemeSet};

const FILE: &str = include_str!("../assets/theme.json");

/// The light and the dark theme.
fn themes() -> (Rc<ThemeConfig>, Rc<ThemeConfig>) {
    let set: ThemeSet = serde_json::from_str(FILE).expect("assets/theme.json is valid");
    let of = |mode: ThemeMode| {
        let theme = set.themes.iter().find(|t| t.mode == mode);
        Rc::new(theme.expect("a theme for each mode").clone())
    };
    (of(ThemeMode::Light), of(ThemeMode::Dark))
}

/// Replace the component library's themes with ours. True when they were not
/// in place yet, so the current mode has to be loaded again.
pub fn install(cx: &mut App) -> bool {
    if Theme::global(cx).dark_theme.name.starts_with("Rowlens") {
        return false;
    }
    let (light, dark) = themes();
    Theme::update(cx, |theme| {
        theme.light_theme = light;
        theme.dark_theme = dark;
    });
    true
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
    use gpui_kit::{Hsla, TestAppContext, rgb};

    use crate::contrast::contrast;

    #[gpui_kit::test]
    fn both_modes_are_black_and_gold_and_readable(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            assert!(super::install(cx));
            assert!(!super::install(cx), "only once");
            let gold = Hsla::from(rgb(0xffd21f));
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                let t = cx.theme();
                let button = if mode.is_dark() {
                    t.primary
                } else {
                    t.primary_foreground
                };
                assert_eq!(button, gold, "{mode:?}");
                for (name, text, ground) in [
                    ("text", t.foreground, t.background),
                    ("muted text", t.muted_foreground, t.background),
                    ("muted text on muted", t.muted_foreground, t.muted),
                    ("primary button", t.primary_foreground, t.primary),
                    ("primary as text", t.primary, t.background),
                    ("link", t.link, t.background),
                    ("popover", t.popover_foreground, t.popover),
                    ("side bar", t.sidebar_foreground, t.sidebar),
                    ("table head", t.table_head_foreground, t.table_head),
                    ("tab", t.tab_foreground, t.tab_bar),
                    ("selected text", t.foreground, t.selection),
                    (
                        "selected row",
                        t.foreground,
                        t.background.blend(t.table_active),
                    ),
                ] {
                    let ratio = contrast(text, ground);
                    assert!(ratio >= 4.5, "{mode:?} {name}: {ratio}");
                }
            }
        });
    }
}
