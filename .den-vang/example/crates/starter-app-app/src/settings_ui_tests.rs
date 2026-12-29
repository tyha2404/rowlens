use std::fs;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{AppContext as _, TestAppContext};
use starter_app_config::{Settings, ThemeChoice};

use crate::test_support::{AppBench, isolate_config_dir, serial};
use crate::workspace::Workspace;

#[gpui_kit::test]
async fn settings_apply_on_save(cx: &mut TestAppContext) {
    let _guard = serial();
    isolate_config_dir();
    let path = Settings::default_path();
    let _ = fs::remove_file(&path);

    // 1. Open Settings via Mod+, -> change theme to Light and font size to 18 -> Save.
    {
        let bench = AppBench::open(cx, Workspace::new);
        let mod_comma = if cfg!(target_os = "macos") {
            "cmd-,"
        } else {
            "ctrl-,"
        };
        bench.press(cx, mod_comma);
        assert!(bench.has(cx, "settings-save"));

        bench.click(cx, "settings-theme-light");
        bench.click(cx, "settings-font-inc");
        bench.click(cx, "settings-font-inc");
        bench.click(cx, "settings-save");

        let is_light = cx
            .update_window(bench.window.into(), |_, _, cx| !cx.theme().mode.is_dark())
            .unwrap();
        assert!(is_light, "expected theme to switch to Light immediately");

        let (reloaded, err) = Settings::load(&path);
        assert!(err.is_none());
        assert_eq!(reloaded.appearance.theme, ThemeChoice::Light);
        assert_eq!(reloaded.appearance.ui_font_size, 16.0);
    }

    // 2. Write failure shows an error message and keeps form usable.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let bench = AppBench::open(cx, Workspace::new);
        bench.click(cx, "toolbar-settings");
        let dir = path.parent().unwrap().to_owned();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        bench.click(cx, "settings-save");
        let has_err = bench.has(cx, "settings-save-error");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            has_err,
            "expected save error banner when directory is read-only"
        );
    }

    // 3. Partially damaged file: opening twice in a row without clicking Save
    // preserves the valid parts.
    fs::write(
        &path,
        "[appearance]\ntheme = \"purple\"\nui_font_size = 20.0\n\n[update]\ncheck_on_start = false\n",
    )
    .unwrap();
    let _bench1 = AppBench::open(cx, Workspace::new);
    let _bench2 = AppBench::open(cx, Workspace::new);
    let (after_two_opens, err2) = Settings::load(&path);
    assert!(err2.is_none());
    assert_eq!(after_two_opens.appearance.theme, ThemeChoice::Dark);
    assert_eq!(after_two_opens.appearance.ui_font_size, 20.0);
    assert!(!after_two_opens.update.check_on_start);
}

#[gpui_kit::test]
async fn damaged_settings_notice_hides_raw_toml_and_path(cx: &mut TestAppContext) {
    let _guard = serial();
    isolate_config_dir();
    let path = Settings::default_path();
    fs::write(&path, "broken_raw_token = [\n").unwrap();

    let bench = AppBench::open(cx, Workspace::new);
    let notice = cx.read_entity(&bench.view, |w, _| w.last_notice().map(str::to_owned));
    let text = notice.expect("expected user notice for damaged settings");
    assert!(
        !text.contains("settings.toml"),
        "notice leaked path: {text}"
    );
    assert!(
        !text.contains("broken_raw_token"),
        "notice leaked TOML: {text}"
    );
    let _ = fs::remove_file(path.with_extension("toml.damaged"));
}
