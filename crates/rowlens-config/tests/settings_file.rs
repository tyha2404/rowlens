//! `settings.toml` on disk: what one run of the app saves, the next one reads.

use std::fs;

use rowlens_config::{GridDensity, SYSTEM_UI_FONT, Settings, ThemeChoice};

/// A file of version 1.6, before the grid density and the UI font.
const OLD_FILE: &str = r#"
[appearance]
theme = "dark"
ui_font_size = 15.0
editor_font_size = 12.0
editor_font_family = "Menlo"

[query]
open_table_limit = 250
"#;

fn old_file_keeps_its_settings(settings: &Settings) {
    assert_eq!(settings.appearance.theme, ThemeChoice::Dark);
    assert_eq!(settings.appearance.ui_font_size, 15.0);
    assert_eq!(settings.appearance.editor_font_family, "Menlo");
    assert_eq!(settings.query.open_table_limit, 250);
}

#[test]
fn density_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    fs::write(&path, OLD_FILE).unwrap();

    let (mut settings, error) = Settings::load(&path);
    assert_eq!(error, None);
    assert_eq!(settings.appearance.grid_density, GridDensity::Comfortable);
    old_file_keeps_its_settings(&settings);

    settings.appearance.grid_density = GridDensity::Compact;
    settings.save(&path).unwrap();
    let (settings, error) = Settings::load(&path);
    assert_eq!(error, None);
    assert_eq!(settings.appearance.grid_density, GridDensity::Compact);
    old_file_keeps_its_settings(&settings);
}

#[test]
fn ui_font_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    fs::write(&path, OLD_FILE).unwrap();

    let (mut settings, error) = Settings::load(&path);
    assert_eq!(error, None);
    assert_eq!(settings.appearance.ui_font_family, "", "same as the editor");
    old_file_keeps_its_settings(&settings);

    // A name typed into the file by hand may have spaces around it.
    for (saved, read) in [(SYSTEM_UI_FONT, SYSTEM_UI_FONT), (" Arial ", "Arial")] {
        settings.appearance.ui_font_family = saved.into();
        settings.save(&path).unwrap();
        let (again, error) = Settings::load(&path);
        assert_eq!(error, None);
        assert_eq!(again.appearance.ui_font_family, read);
        old_file_keeps_its_settings(&again);
    }
}

#[test]
fn a_new_install_is_dark_and_a_saved_theme_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let (settings, error) = Settings::load(&path);
    assert_eq!(error, None);
    assert_eq!(settings.appearance.theme, ThemeChoice::Dark);

    fs::write(&path, "[appearance]\ntheme = \"system\"\n").unwrap();
    let (settings, error) = Settings::load(&path);
    assert_eq!(error, None);
    assert_eq!(settings.appearance.theme, ThemeChoice::System);
}
