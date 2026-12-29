//! Application settings (`settings.toml`). Every field has a default, so an
//! old or partial file keeps working and unknown keys are ignored.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("could not write {path}: {source}")]
    Write { path: PathBuf, source: io::Error },
    #[error("could not serialize {path}: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("refusing to overwrite unbacked damaged settings at {0}")]
    UnbackedDamage(PathBuf),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    System,
    Light,
    #[default]
    Dark,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];
}

impl std::fmt::Display for ThemeChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ThemeChoice::System => "System",
            ThemeChoice::Light => "Light",
            ThemeChoice::Dark => "Dark",
        })
    }
}

pub const SYSTEM_UI_FONT: &str = "system";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiFont {
    Bundled,
    System,
    Named(String),
}

impl UiFont {
    pub fn resolve(setting: &str, installed: &[String]) -> Self {
        match setting {
            "" => UiFont::Bundled,
            SYSTEM_UI_FONT => UiFont::System,
            name if installed.iter().any(|f| f == name) => UiFont::Named(name.to_owned()),
            _ => UiFont::Bundled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: ThemeChoice,
    pub ui_font_family: String,
    pub ui_font_size: f32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            ui_font_family: String::new(),
            ui_font_size: 14.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    pub check_on_start: bool,
    pub skipped_version: String,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check_on_start: true,
            skipped_version: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    pub update: UpdateSettings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowState>,
    #[serde(skip)]
    unbacked_damage: bool,
}

impl Settings {
    pub fn default_path() -> PathBuf {
        crate::config_dir().join("settings.toml")
    }

    /// Load settings; missing files return defaults. A damaged file is moved to
    /// a free `<file>.damaged` path without overwriting earlier backups. If
    /// only individual values are invalid, valid fields are preserved.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (Self::default(), None),
            Err(e) => {
                let settings = Self {
                    unbacked_damage: true,
                    ..Self::default()
                };
                return (settings, Some(format!("{}: {e}", path.display())));
            }
        };

        let Ok(text) = std::str::from_utf8(&bytes) else {
            return Self::fallback_damaged(path, "file is not valid UTF-8".into());
        };

        if let Ok(settings) = toml::from_str::<Self>(text) {
            return (settings.sanitized(), None);
        }

        let table = match toml::from_str::<toml::Table>(text) {
            Ok(table) => table,
            Err(e) => return Self::fallback_damaged(path, e.to_string()),
        };

        let (mut settings, errors) = Self::from_table_lenient(&table);
        let reason = if errors.is_empty() {
            "invalid settings values".to_owned()
        } else {
            errors.join("; ")
        };
        let (kept, message) = backup_damaged(path, &reason);
        if !kept {
            settings.unbacked_damage = true;
        }
        tracing::warn!("ignoring invalid settings in {message}");
        (settings.sanitized(), Some(message))
    }

    fn fallback_damaged(path: &Path, reason: String) -> (Self, Option<String>) {
        let (kept, message) = backup_damaged(path, &reason);
        tracing::warn!("ignoring {message}");
        let settings = Self {
            unbacked_damage: !kept,
            ..Self::default()
        };
        (settings, Some(message))
    }

    fn from_table_lenient(table: &toml::Table) -> (Self, Vec<String>) {
        let mut settings = Self::default();
        let mut errors = Vec::new();

        if let Some(app_tbl) = section_table(table, "appearance", &mut errors) {
            settings.appearance.theme =
                decode_field(app_tbl, "theme", settings.appearance.theme, &mut errors);
            settings.appearance.ui_font_family = decode_field(
                app_tbl,
                "ui_font_family",
                settings.appearance.ui_font_family,
                &mut errors,
            );
            settings.appearance.ui_font_size = decode_field(
                app_tbl,
                "ui_font_size",
                settings.appearance.ui_font_size,
                &mut errors,
            );
        }

        if let Some(upd_tbl) = section_table(table, "update", &mut errors) {
            settings.update.check_on_start = decode_field(
                upd_tbl,
                "check_on_start",
                settings.update.check_on_start,
                &mut errors,
            );
            settings.update.skipped_version = decode_field(
                upd_tbl,
                "skipped_version",
                settings.update.skipped_version,
                &mut errors,
            );
        }

        if let Some(win_val) = table.get("window") {
            match win_val.clone().try_into::<WindowState>() {
                Ok(w) => settings.window = Some(w),
                Err(e) => errors.push(format!("window: {e}")),
            }
        }

        (settings, errors)
    }

    /// Clamp values to safe ranges.
    pub fn sanitized(mut self) -> Self {
        let a = &mut self.appearance;
        a.ui_font_size = clamp_or(a.ui_font_size, 10.0, 24.0, 14.0);
        a.ui_font_family = a.ui_font_family.trim().to_owned();
        if let Some(w) = &mut self.window {
            w.width = clamp_or(w.width, 640.0, 10_000.0, 1280.0);
            w.height = clamp_or(w.height, 400.0, 10_000.0, 800.0);
        }
        self.update.skipped_version = self.update.skipped_version.trim().to_owned();
        self
    }

    /// Whether overwriting the settings file is safe (false if a damaged file
    /// could not be backed up).
    pub fn can_save(&self) -> bool {
        !self.unbacked_damage
    }

    /// Write atomically (temp file + rename), refusing if an unbacked damaged
    /// file is present.
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        if !self.can_save() {
            return Err(StoreError::UnbackedDamage(path.to_owned()));
        }
        let write_err = |source| StoreError::Write {
            path: path.to_owned(),
            source,
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(write_err)?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| StoreError::Parse {
            path: path.to_owned(),
            message: e.to_string(),
        })?;
        let tmp = path.with_extension("toml.tmp");
        if let Err(e) = fs::write(&tmp, text) {
            let _ = fs::remove_file(&tmp);
            return Err(write_err(e));
        }
        if let Err(e) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(write_err(e));
        }
        Ok(())
    }
}

fn section_table<'a>(
    root: &'a toml::Table,
    key: &str,
    errors: &mut Vec<String>,
) -> Option<&'a toml::Table> {
    let val = root.get(key)?;
    match val.as_table() {
        Some(tbl) => Some(tbl),
        None => {
            errors.push(format!("{key}: expected a table"));
            None
        }
    }
}

fn decode_field<T: DeserializeOwned>(
    table: &toml::Table,
    key: &str,
    default: T,
    errors: &mut Vec<String>,
) -> T {
    let Some(val) = table.get(key) else {
        return default;
    };
    match val.clone().try_into::<T>() {
        Ok(parsed) => parsed,
        Err(e) => {
            errors.push(format!("{key}: {e}"));
            default
        }
    }
}

fn backup_damaged(path: &Path, reason: &str) -> (bool, String) {
    let damaged = next_damaged_path(path);
    match fs::rename(path, &damaged) {
        Ok(()) => (
            true,
            format!(
                "{}: {reason} (kept as {})",
                path.display(),
                damaged.display()
            ),
        ),
        Err(_) => (false, format!("{}: {reason}", path.display())),
    }
}

fn next_damaged_path(path: &Path) -> PathBuf {
    let mut base = path.as_os_str().to_owned();
    base.push(".damaged");
    let first = PathBuf::from(&base);
    if !first.exists() {
        return first;
    }
    let mut n = 1u32;
    loop {
        let mut candidate = base.clone();
        candidate.push(format!(".{n}"));
        let p = PathBuf::from(candidate);
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

fn clamp_or(value: f32, min: f32, max: f32, default: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default
    }
}

#[cfg(test)]
mod tests {
    use super::{SYSTEM_UI_FONT, UiFont};

    #[test]
    fn the_ui_font_is_resolved() {
        let installed = vec!["Inter".to_owned(), "IBM Plex Sans".to_owned()];

        assert_eq!(UiFont::resolve("", &installed), UiFont::Bundled);
        assert_eq!(UiFont::resolve(SYSTEM_UI_FONT, &installed), UiFont::System);
        assert_eq!(
            UiFont::resolve("Inter", &installed),
            UiFont::Named("Inter".to_owned())
        );
        // EC8: missing font falls back to Bundled while caller keeps the stored name.
        assert_eq!(UiFont::resolve("Missing Font", &installed), UiFont::Bundled);
    }
}
