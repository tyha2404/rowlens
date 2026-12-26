//! The Settings form in a test window, driven by clicks and keys.

use std::sync::MutexGuard;
use std::time::{Duration, Instant};

use gpui_kit::component::{ActiveTheme as _, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle, px, size};
use rowlens_config::{GridDensity, Settings};

use super::{AppSettings, SettingsPanel, Status, settings};

struct Bench {
    window: WindowHandle<Root>,
    panel: Entity<SettingsPanel>,
    /// Every test here writes the one `settings.toml` of the test run.
    _serial: MutexGuard<'static, ()>,
}

fn open(cx: &mut TestAppContext) -> Bench {
    let serial = crate::test_support::serial();
    crate::test_support::isolate_config_dir();
    remove_settings_file();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let (window, panel) = cx.update(|cx| {
        cx.set_global(AppSettings(Settings::default()));
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                origin: Default::default(),
                size: size(px(700.), px(800.)),
            })),
            ..Default::default()
        };
        let (window, panel) = gpui_kit::open_window(options, cx, |window, cx| {
            super::apply_appearance(window, cx);
            cx.new(|cx| SettingsPanel::new(window, cx))
        })
        .expect("window");
        (window.downcast::<Root>().expect("root"), panel)
    });
    let bench = Bench {
        window,
        panel,
        _serial: serial,
    };
    bench.frame(cx);
    bench
}

fn remove_settings_file() {
    let path = Settings::default_path();
    if path.is_dir() {
        std::fs::remove_dir_all(&path).unwrap();
    } else {
        std::fs::remove_file(&path).ok();
    }
}

impl Bench {
    fn frame(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        cx.update_window(self.window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update_window(self.window.into(), |_, window, cx| window.click(id, cx))
            .unwrap();
        self.frame(cx);
    }

    /// Pick the entry of a dropdown that `text` finds.
    fn choose(&self, cx: &mut TestAppContext, select: &'static str, text: &str) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.within(select).click("input", cx)
        })
        .unwrap();
        self.frame(cx);
        cx.update_window(self.window.into(), |_, window, cx| window.input(text, cx))
            .unwrap();
        self.frame(cx);
        cx.update_window(self.window.into(), |_, window, cx| {
            window.press("enter", cx)
        })
        .unwrap();
        self.frame(cx);
    }

    /// Press Save and wait for the answer in the status line.
    fn save(&self, cx: &mut TestAppContext) -> Result<String, String> {
        self.click(cx, "save-settings");
        let start = Instant::now();
        loop {
            let status = cx.read_entity(&self.panel, |p, _| match &p.status {
                Status::Ok(t) => Some(Ok(t.to_string())),
                Status::Error(t) => Some(Err(t.to_string())),
                _ => None,
            });
            if let Some(status) = status {
                return status;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "no answer");
            std::thread::sleep(Duration::from_millis(10));
            self.frame(cx);
        }
    }
}

/// UX-05: a failed save is never shown as "Saved".
#[gpui_kit::test]
fn a_failed_save_is_reported(cx: &mut TestAppContext) {
    let b = open(cx);
    // A folder in the way of the file: it cannot be replaced.
    std::fs::create_dir_all(Settings::default_path().join("in the way")).unwrap();
    let error = b.save(cx).expect_err("the file was not written");
    assert!(error.contains("could not be saved"), "{error}");
    assert!(!error.contains("os error"), "no raw error: {error}");

    // Pressing Save again once the cause is gone works.
    remove_settings_file();
    assert_eq!(b.save(cx).as_deref(), Ok("Saved"));
    assert!(Settings::default_path().is_file());
}

/// The settings in `settings.toml`, as the next start reads them.
fn on_disk() -> Settings {
    let (settings, error) = Settings::load(&Settings::default_path());
    assert_eq!(error, None);
    settings
}

#[gpui_kit::test]
fn compact_is_chosen_in_settings(cx: &mut TestAppContext) {
    let b = open(cx);
    b.choose(cx, "grid-density", "Compact");
    let in_effect = |cx: &mut TestAppContext| cx.update(|cx| settings(cx).appearance.grid_density);
    assert_eq!(in_effect(cx), GridDensity::Comfortable, "not before Save");
    assert_eq!(b.save(cx).as_deref(), Ok("Saved"));
    assert_eq!(in_effect(cx), GridDensity::Compact);
    assert_eq!(on_disk().appearance.grid_density, GridDensity::Compact);

    b.choose(cx, "grid-density", "Comfortable");
    b.save(cx).unwrap();
    assert_eq!(on_disk().appearance.grid_density, GridDensity::Comfortable);
}

#[gpui_kit::test]
fn the_ui_font_is_chosen_apart(cx: &mut TestAppContext) {
    let b = open(cx);
    // The test window has no fonts of its own.
    cx.update(|cx| {
        cx.set_global(super::InstalledFonts(vec![
            "Arial".into(),
            "Courier New".into(),
        ]))
    });
    cx.update_window(b.window.into(), |_, window, cx| {
        b.panel.update(cx, |p, cx| p.show(window, cx))
    })
    .unwrap();
    b.frame(cx);

    let fonts = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let theme = cx.theme();
            (
                theme.font_family.to_string(),
                theme.mono_font_family.to_string(),
            )
        })
    };
    let (ui, editor) = fonts(cx);
    assert_eq!(ui, editor, "one font until another is chosen");

    b.choose(cx, "ui-font", "System");
    assert_eq!(fonts(cx).0, editor, "not before Save");
    assert_eq!(b.save(cx).as_deref(), Ok("Saved"));
    assert_eq!(fonts(cx), (".SystemUIFont".into(), editor.clone()));
    assert_eq!(on_disk().appearance.ui_font_family, "system");

    b.choose(cx, "ui-font", "Arial");
    b.save(cx).unwrap();
    assert_eq!(fonts(cx), ("Arial".into(), editor.clone()));

    // Another editor font leaves the UI font alone.
    b.click(cx, "editor-font");
    cx.update_window(b.window.into(), |_, window, cx| {
        window.input("Courier New", cx)
    })
    .unwrap();
    b.frame(cx);
    b.save(cx).unwrap();
    assert_eq!(fonts(cx), ("Arial".into(), "Courier New".into()));

    b.choose(cx, "ui-font", "Same as editor");
    b.save(cx).unwrap();
    assert_eq!(fonts(cx), ("Courier New".into(), "Courier New".into()));
    assert_eq!(on_disk().appearance.ui_font_family, "");
}

/// A font that was removed is not forgotten when something else is saved.
#[gpui_kit::test]
fn a_missing_ui_font_is_kept(cx: &mut TestAppContext) {
    let b = open(cx);
    cx.update(|cx| {
        let mut saved = Settings::default();
        saved.appearance.ui_font_family = "Gone Sans".into();
        cx.set_global(AppSettings(saved));
        cx.set_global(super::InstalledFonts(vec!["Arial".into()]));
    });
    cx.update_window(b.window.into(), |_, window, cx| {
        super::apply_appearance(window, cx);
        b.panel.update(cx, |p, cx| p.show(window, cx));
    })
    .unwrap();
    b.frame(cx);
    b.choose(cx, "grid-density", "Compact");
    b.save(cx).unwrap();
    assert_eq!(on_disk().appearance.ui_font_family, "Gone Sans");
    cx.update(|cx| {
        let theme = cx.theme();
        assert_eq!(
            theme.font_family, theme.mono_font_family,
            "a font that exists"
        );
    });
}
