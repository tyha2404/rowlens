//! The app's black and gold colors (`assets/theme.json`).

use std::rc::Rc;

use gpui_kit::App;
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode, ThemeSet};

const FILE: &str = include_str!("../assets/theme.json");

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
    if Theme::global(cx)
        .dark_theme
        .name
        .starts_with(crate::app_info::APP_NAME)
    {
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
    use gpui_kit::TestAppContext;
    use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};

    use crate::contrast::contrast;

    #[gpui_kit::test]
    fn both_themes_are_readable(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            assert!(super::install(cx));
            assert!(!super::install(cx), "only once");
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                let t = cx.theme();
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
                    ("danger", t.danger_foreground, t.danger),
                    ("warning", t.warning_foreground, t.warning),
                    ("success", t.success_foreground, t.success),
                ] {
                    let ratio = contrast(text, ground);
                    assert!(ratio >= 4.5, "{mode:?} {name}: {ratio}");
                }
            }
        });
    }

    #[gpui_kit::test]
    fn startup_installs_our_dark_theme(cx: &mut TestAppContext) {
        use gpui_kit::{Hsla, rgb};

        cx.update(crate::init_ui);
        cx.read_global::<Theme, _>(|theme, _| {
            assert!(
                theme.dark_theme.name.starts_with(crate::app_info::APP_NAME),
                "expected installed dark theme, got {}",
                theme.dark_theme.name
            );
            assert_eq!(theme.colors.primary, Hsla::from(rgb(0xffd21f)));
        });
    }
}
