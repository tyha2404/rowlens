use std::fs;

use starter_app_config::{Settings, ThemeChoice, WindowState};

#[test]
fn damaged_settings_are_kept() {
    let dir = tempfile::tempdir().unwrap();

    // Missing file returns defaults with no error.
    let missing = dir.path().join("missing.toml");
    let (settings, err) = Settings::load(&missing);
    assert!(err.is_none());
    assert_eq!(settings, Settings::default());

    // Partial file fills defaults and ignores unknown keys.
    let partial = dir.path().join("partial.toml");
    fs::write(
        &partial,
        "[appearance]\ntheme = \"light\"\nunknown_key = true\n",
    )
    .unwrap();
    let (settings, err) = Settings::load(&partial);
    assert!(err.is_none());
    assert_eq!(settings.appearance.theme, ThemeChoice::Light);
    assert_eq!(settings.appearance.ui_font_size, 14.0);
    assert!(settings.update.check_on_start);

    // Out-of-range values are clamped.
    let clamped = dir.path().join("clamped.toml");
    fs::write(
        &clamped,
        "[appearance]\nui_font_size = 99.0\n\n[window]\nwidth = 100.0\nheight = 20000.0\n",
    )
    .unwrap();
    let (settings, err) = Settings::load(&clamped);
    assert!(err.is_none());
    assert_eq!(settings.appearance.ui_font_size, 24.0);
    let win = settings.window.unwrap();
    assert_eq!(win.width, 640.0);
    assert_eq!(win.height, 10_000.0);

    // Damaged TOML is kept as settings.toml.damaged and returns defaults with a warning.
    let damaged = dir.path().join("settings.toml");
    let bad_toml = "not valid = [toml\n";
    fs::write(&damaged, bad_toml).unwrap();
    let (settings, err) = Settings::load(&damaged);
    assert!(err.is_some(), "expected warning for damaged file");
    assert_eq!(settings, Settings::default());
    let kept = dir.path().join("settings.toml.damaged");
    assert!(kept.is_file(), "expected settings.toml.damaged to exist");
    assert_eq!(fs::read_to_string(&kept).unwrap(), bad_toml);
}

#[test]
fn one_bad_value_keeps_other_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let raw = "[appearance]\ntheme = \"purple\"\nui_font_size = 18.0\n\n[update]\ncheck_on_start = false\n";
    fs::write(&path, raw).unwrap();

    let (settings, err) = Settings::load(&path);
    assert!(err.is_some(), "expected warning for invalid theme");
    assert_eq!(settings.appearance.theme, ThemeChoice::Dark);
    assert_eq!(settings.appearance.ui_font_size, 18.0);
    assert!(!settings.update.check_on_start);

    // Original file was preserved.
    let kept = dir.path().join("settings.toml.damaged");
    assert!(kept.is_file(), "expected original file to be kept");
    assert_eq!(fs::read_to_string(&kept).unwrap(), raw);
}

#[test]
fn damaged_files_are_never_lost() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Non-UTF-8 file is also treated as damaged and kept.
    let path = dir.path().join("settings.toml");
    let bad_bytes = b"\xff\xfe\x00not utf8";
    fs::write(&path, bad_bytes).unwrap();
    let (settings, err) = Settings::load(&path);
    assert!(err.is_some());
    assert_eq!(settings, Settings::default());
    let first_damaged = dir.path().join("settings.toml.damaged");
    assert!(first_damaged.is_file());
    assert_eq!(fs::read(&first_damaged).unwrap(), bad_bytes);

    // 2. An existing .damaged file must not be overwritten.
    let second_bad = "still broken = [";
    fs::write(&path, second_bad).unwrap();
    let (_, err) = Settings::load(&path);
    assert!(err.is_some());
    assert_eq!(fs::read(&first_damaged).unwrap(), bad_bytes);
    let second_damaged = dir.path().join("settings.toml.damaged.1");
    assert!(second_damaged.is_file());
    assert_eq!(fs::read_to_string(&second_damaged).unwrap(), second_bad);

    // 3. If the damaged file cannot be backed up, it stays in place and save is blocked.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro_dir = dir.path().join("readonly");
        fs::create_dir(&ro_dir).unwrap();
        let ro_path = ro_dir.join("settings.toml");
        fs::write(&ro_path, "broken = [").unwrap();
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let (settings, err) = Settings::load(&ro_path);
        assert!(err.is_some());
        assert!(ro_path.is_file());
        assert!(!settings.can_save());

        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn settings_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");

    let mut original = Settings::default();
    original.appearance.theme = ThemeChoice::Light;
    original.appearance.ui_font_family = "Inter".into();
    original.appearance.ui_font_size = 16.0;
    original.window = Some(WindowState {
        width: 1024.0,
        height: 640.0,
        maximized: true,
    });
    original.save(&path).unwrap();

    let (reloaded, err) = Settings::load(&path);
    assert!(err.is_none());
    assert_eq!(reloaded, original);

    // A failed save keeps the previous file intact.
    let before = fs::read(&path).unwrap();
    let dir_target = dir.path().join("as_dir");
    fs::create_dir(&dir_target).unwrap();
    assert!(original.save(&dir_target).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);

    // Save must refuse when can_save() is false (unbacked damaged file).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro_dir = dir.path().join("ro");
        fs::create_dir(&ro_dir).unwrap();
        let ro_path = ro_dir.join("settings.toml");
        fs::write(&ro_path, "broken = [").unwrap();
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let (unbacked, _) = Settings::load(&ro_path);
        assert!(!unbacked.can_save());
        assert!(unbacked.save(&ro_path).is_err());
        assert_eq!(fs::read_to_string(&ro_path).unwrap(), "broken = [");

        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
}
